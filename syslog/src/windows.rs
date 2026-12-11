//! Windows' event logs, read through the Event Log API (`wevtapi.dll`) in this process: the
//! channels and when each was last written, the records of a channel newest first, each with its
//! message as Event Viewer shows it. No maintained crate wraps the API safely, so its calls are
//! made here, and nothing else is: each handle is closed by [`Handle`]'s drop, each buffer sized
//! by the API's own answer. Reading the XML is `winxml.rs`'s.
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::time::Instant;

use anyhow::{Result, bail};
use ut_logwin::{Hit, Level};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS, GetLastError,
};
use windows_sys::Win32::System::EventLog::{
    EVT_HANDLE, EVT_VARIANT, EvtClose, EvtFormatMessage, EvtFormatMessageXml, EvtGetLogInfo,
    EvtLogFileSize, EvtLogFull, EvtLogLastWriteTime, EvtLogNumberOfLogRecords, EvtNext,
    EvtNextChannelPath, EvtOpenChannelEnum, EvtOpenChannelPath, EvtOpenLog,
    EvtOpenPublisherMetadata, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender,
    EvtRenderEventXml,
};

use crate::model::{Ask, LINES_MOST, Read, SOURCES_MOST, Source, System, TROUBLES_MOST};
use crate::winxml;

/// The channels always listed, written lately or not.
const MAIN: [&str; 4] = ["System", "Application", "Security", "Setup"];
/// Records asked of `EvtNext` at once, and how long it may take (milliseconds).
const BATCH: usize = 64;
const NEXT_WITHIN: u32 = 1000;
/// Records looked at for a text, a channel, at most.
const SCANNED_MOST: usize = 20_000;
/// Milliseconds from 1601 (a FILETIME's start) to 1970.
const FILETIME_TO_UNIX_MS: i64 = 11_644_473_600_000;
/// `EVT_VARIANT`'s type when it holds nothing.
const VARIANT_NULL: u32 = 0;

/// A handle the API gave, closed when dropped.
struct Handle(EVT_HANDLE);

impl Handle {
    /// The handle, or the error the API set.
    fn of(handle: EVT_HANDLE) -> std::result::Result<Self, u32> {
        if handle == 0 {
            // SAFETY: reads this thread's last error, set by the call that just failed.
            Err(unsafe { GetLastError() })
        } else {
            Ok(Self(handle))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from the API, and is closed once, here.
        unsafe {
            EvtClose(self.0);
        }
    }
}

/// Bytes as megabytes, to a tenth (a log file is far below where `f64` loses precision).
#[allow(clippy::cast_precision_loss)]
fn megabytes(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.0
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The text of a UTF-16 buffer, up to its first nul.
fn text_of(buffer: &[u16]) -> String {
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// Every channel's name; the error code when they cannot be listed.
fn channels() -> std::result::Result<Vec<String>, u32> {
    // SAFETY: a local session (0) and no flags, as the API asks.
    let names = Handle::of(unsafe { EvtOpenChannelEnum(0, 0) })?;
    let mut found = Vec::new();
    let mut buffer = vec![0u16; 512];
    loop {
        let mut used = 0u32;
        // SAFETY: the buffer is `buffer.len()` UTF-16 units long, as told.
        let read = unsafe {
            EvtNextChannelPath(
                names.0,
                u32::try_from(buffer.len()).unwrap_or(u32::MAX),
                buffer.as_mut_ptr(),
                &raw mut used,
            )
        };
        if read != 0 {
            found.push(text_of(&buffer));
            continue;
        }
        // SAFETY: the call above failed and set it.
        match unsafe { GetLastError() } {
            ERROR_NO_MORE_ITEMS => return Ok(found),
            ERROR_INSUFFICIENT_BUFFER => buffer = vec![0u16; used as usize + 1],
            code => return Err(code),
        }
    }
}

/// What the API says of a channel: when it was last written (milliseconds), its records, its
/// file's size, whether it is full.
#[derive(Debug, Clone, Copy, Default)]
struct Info {
    written: Option<i64>,
    records: Option<u64>,
    size: Option<u64>,
    full: Option<bool>,
}

fn info(channel: &str) -> Option<Info> {
    let path = wide(channel);
    // SAFETY: a nul-ended name, and the flag that says it is a channel's.
    let log = Handle::of(unsafe { EvtOpenLog(0, path.as_ptr(), EvtOpenChannelPath) }).ok()?;
    let property = |id| {
        let mut value = EVT_VARIANT::default();
        let mut used = 0u32;
        // SAFETY: one EVT_VARIANT is room enough for these properties (none is a string or an
        // array), and its size is told.
        let read = unsafe {
            EvtGetLogInfo(
                log.0,
                id,
                u32::try_from(std::mem::size_of::<EVT_VARIANT>()).unwrap_or(0),
                &raw mut value,
                &raw mut used,
            )
        };
        (read != 0 && value.Type != VARIANT_NULL).then_some(value)
    };
    // SAFETY (each): the API set the union's member these properties are documented with.
    Some(Info {
        written: property(EvtLogLastWriteTime).map(|value| {
            let ticks = i64::try_from(unsafe { value.Anonymous.FileTimeVal }).unwrap_or(0);
            ticks / 10_000 - FILETIME_TO_UNIX_MS
        }),
        records: property(EvtLogNumberOfLogRecords)
            .map(|value| unsafe { value.Anonymous.UInt64Val }),
        size: property(EvtLogFileSize).map(|value| unsafe { value.Anonymous.UInt64Val }),
        full: property(EvtLogFull).map(|value| unsafe { value.Anonymous.BooleanVal } != 0),
    })
}

/// A record as XML, with its message when its provider's texts are on this machine.
struct Renderer {
    publishers: HashMap<String, Option<Handle>>,
}

impl Renderer {
    fn new() -> Self {
        Self {
            publishers: HashMap::new(),
        }
    }

    /// The record's own XML (no message).
    fn plain(event: EVT_HANDLE) -> Option<String> {
        let mut used = 0u32;
        let mut count = 0u32;
        // SAFETY: asks the size first: no buffer, size 0.
        unsafe {
            EvtRender(
                0,
                event,
                EvtRenderEventXml,
                0,
                std::ptr::null_mut(),
                &raw mut used,
                &raw mut count,
            );
        }
        let mut buffer = vec![0u16; (used as usize).div_ceil(2) + 1];
        // SAFETY: the buffer holds `used` bytes at least, as the API asked.
        let read = unsafe {
            EvtRender(
                0,
                event,
                EvtRenderEventXml,
                u32::try_from(buffer.len() * 2).unwrap_or(u32::MAX),
                buffer.as_mut_ptr().cast(),
                &raw mut used,
                &raw mut count,
            )
        };
        (read != 0).then(|| text_of(&buffer))
    }

    fn publisher(&mut self, name: &str) -> Option<EVT_HANDLE> {
        self.publishers
            .entry(name.to_owned())
            .or_insert_with(|| {
                let id = wide(name);
                // SAFETY: a nul-ended provider name; no log file, this machine's locale.
                Handle::of(unsafe {
                    EvtOpenPublisherMetadata(0, id.as_ptr(), std::ptr::null(), 0, 0)
                })
                .ok()
            })
            .as_ref()
            .map(|handle| handle.0)
    }

    /// The record's XML with its message (`RenderingInfo`), else its own.
    fn xml(&mut self, event: EVT_HANDLE) -> Option<String> {
        let plain = Self::plain(event)?;
        let provider = plain
            .split_once("Provider Name='")
            .and_then(|(_, rest)| rest.split_once('\''))
            .map(|(name, _)| name.to_owned());
        let Some(publisher) = provider.and_then(|name| self.publisher(&name)) else {
            return Some(plain);
        };
        let mut used = 0u32;
        // SAFETY: asks the size first: no buffer, size 0.
        unsafe {
            EvtFormatMessage(
                publisher,
                event,
                0,
                0,
                std::ptr::null(),
                EvtFormatMessageXml,
                0,
                std::ptr::null_mut(),
                &raw mut used,
            );
        }
        if used == 0 {
            return Some(plain);
        }
        let mut buffer = vec![0u16; used as usize + 1];
        // SAFETY: the buffer holds `used` UTF-16 units at least, as the API asked.
        let read = unsafe {
            EvtFormatMessage(
                publisher,
                event,
                0,
                0,
                std::ptr::null(),
                EvtFormatMessageXml,
                u32::try_from(buffer.len()).unwrap_or(u32::MAX),
                buffer.as_mut_ptr(),
                &raw mut used,
            )
        };
        Some(if read != 0 { text_of(&buffer) } else { plain })
    }
}

/// Why a channel cannot be read, in the API's error.
#[derive(Debug)]
enum Unread {
    Denied,
    Other(u32),
}

/// The XPath of records from `from` to `to` (milliseconds; none: no bound) of `least` at least.
fn xpath(from: Option<i64>, to: Option<i64>, least: Option<Level>) -> String {
    let stamp = |millis: i64| {
        chrono::DateTime::from_timestamp_millis(millis)
            .map(|at| at.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
            .unwrap_or_default()
    };
    let mut parts = Vec::new();
    match (from, to) {
        (Some(from), Some(to)) => parts.push(format!(
            "TimeCreated[@SystemTime>='{}' and @SystemTime<='{}']",
            stamp(from),
            stamp(to + 1)
        )),
        (Some(from), None) => parts.push(format!("TimeCreated[@SystemTime>='{}']", stamp(from))),
        _ => {}
    }
    match least {
        Some(Level::Error) => parts.push("(Level=1 or Level=2)".to_owned()),
        Some(Level::Warn) => parts.push("(Level=1 or Level=2 or Level=3)".to_owned()),
        Some(Level::Info) => {
            parts.push("(Level=0 or Level=1 or Level=2 or Level=3 or Level=4)".to_owned());
        }
        Some(Level::Debug | Level::Trace) | None => {}
    }
    if parts.is_empty() {
        "*".to_owned()
    } else {
        format!("*[System[{}]]", parts.join(" and "))
    }
}

/// `channel`'s records `query` finds, newest first: at most `most` that `keep` keeps, of at most
/// `scanned` looked at, by `until`.
fn records(
    channel: &str,
    query: &str,
    most: usize,
    scanned: usize,
    keep: &dyn Fn(&Hit) -> bool,
    until: Instant,
) -> std::result::Result<Vec<Hit>, Unread> {
    let path = wide(channel);
    let query = wide(query);
    // SAFETY: nul-ended texts; a channel's path, newest first.
    let results = Handle::of(unsafe {
        EvtQuery(
            0,
            path.as_ptr(),
            query.as_ptr(),
            EvtQueryChannelPath | EvtQueryReverseDirection,
        )
    })
    .map_err(|code| {
        if code == ERROR_ACCESS_DENIED {
            Unread::Denied
        } else {
            Unread::Other(code)
        }
    })?;
    let mut renderer = Renderer::new();
    let mut found = Vec::new();
    let mut looked = 0;
    let mut events = [0isize; BATCH];
    while found.len() < most && looked < scanned && Instant::now() < until {
        let mut returned = 0u32;
        // SAFETY: room for `BATCH` handles, as told.
        let read = unsafe {
            EvtNext(
                results.0,
                u32::try_from(BATCH).unwrap_or(1),
                events.as_mut_ptr(),
                NEXT_WITHIN,
                0,
                &raw mut returned,
            )
        };
        if read == 0 {
            // SAFETY: the call above failed and set it.
            match unsafe { GetLastError() } {
                ERROR_NO_MORE_ITEMS => break,
                ERROR_ACCESS_DENIED => return Err(Unread::Denied),
                code => return Err(Unread::Other(code)),
            }
        }
        // Each handle is closed as it is read, kept or not.
        let handles: Vec<Handle> = events[..returned as usize]
            .iter()
            .map(|event| Handle(*event))
            .collect();
        for event in &handles {
            looked += 1;
            if found.len() >= most {
                continue;
            }
            if let Some(hit) = renderer
                .xml(event.0)
                .as_deref()
                .and_then(winxml::hit_of)
                .filter(|hit| keep(hit))
            {
                found.push(hit);
            }
        }
    }
    Ok(found)
}

pub struct EventLogs {
    /// What a channel's row says when only an administrator may read it.
    pub denied: &'static str,
    /// What it says when it cannot be read otherwise (`{code}`).
    pub unreadable: &'static str,
    /// The words of a channel's details: its records, its size, full.
    pub records_word: &'static str,
    pub size_word: &'static str,
    pub full_word: &'static str,
    pub yes: &'static str,
    pub no: &'static str,
    /// What the window says when the read ran out of time before every channel was read.
    pub timed_out: &'static str,
    /// What it says when the channels cannot be listed (`{code}`).
    pub unlisted: &'static str,
}

impl EventLogs {
    /// The channels written since `since`, and the main ones, with what the API says of each.
    fn written_since(&self, since: i64) -> Result<Vec<(String, Info)>> {
        let mut found: Vec<(String, Info)> = channels()
            .map_err(|code| {
                anyhow::anyhow!(
                    "{}",
                    ut_plugin_kit::text::fill(self.unlisted, &[("code", &code.to_string())])
                )
            })?
            .into_iter()
            .filter_map(|name| {
                let info = info(&name);
                let main = MAIN.contains(&name.as_str());
                // A channel's file is written when its service starts, records or not: one
                // without records was not written to.
                let written = info.is_some_and(|info| {
                    info.written.is_some_and(|at| at >= since) && info.records != Some(0)
                });
                (main || written).then(|| (name, info.unwrap_or_default()))
            })
            .collect();
        found.sort_by_key(|(name, _)| {
            (
                MAIN.iter()
                    .position(|main| main == name)
                    .unwrap_or(MAIN.len()),
                name.to_lowercase(),
            )
        });
        Ok(found)
    }

    /// Each channel's product (the part of its name before `/`), when the product has two
    /// channels or more here: one alone is not folded under a row of its own.
    fn products(names: &[&str]) -> Vec<Option<String>> {
        let product = |name: &str| name.split_once('/').map(|(product, _)| product.to_owned());
        let mut counts: HashMap<String, usize> = HashMap::new();
        for name in names {
            if let Some(product) = product(name) {
                *counts.entry(product).or_default() += 1;
            }
        }
        names
            .iter()
            .map(|name| {
                product(name).filter(|product| counts.get(product).copied().unwrap_or(0) >= 2)
            })
            .collect()
    }

    fn note(&self, unread: &Unread) -> String {
        match unread {
            Unread::Denied => self.denied.to_owned(),
            Unread::Other(code) => {
                ut_plugin_kit::text::fill(self.unreadable, &[("code", &code.to_string())])
            }
        }
    }
}

impl System for EventLogs {
    fn read(&self, since: i64, until: Instant) -> Result<Read> {
        let channels = self.written_since(since)?;
        let cut_sources = channels.len() > SOURCES_MOST;
        let query = xpath(Some(since), None, Some(Level::Warn));
        let mut troubles = Vec::new();
        let mut sources = Vec::new();
        let mut unread_channels = 0;
        let channels: Vec<(String, Info)> = channels.into_iter().take(SOURCES_MOST).collect();
        let names: Vec<&str> = channels.iter().map(|(name, _)| name.as_str()).collect();
        let products = Self::products(&names);
        for ((name, info), parent) in channels.into_iter().zip(products) {
            if Instant::now() >= until {
                unread_channels += 1;
            }
            let left = TROUBLES_MOST.saturating_sub(troubles.len());
            let note = match records(&name, &query, left, left, &|_| true, until) {
                Ok(found) => {
                    troubles.extend(found);
                    None
                }
                Err(unread) => Some(self.note(&unread)),
            };
            let mut fields = Vec::new();
            if let Some(records) = info.records {
                fields.push((self.records_word.to_owned(), records.to_string()));
            }
            if let Some(size) = info.size {
                fields.push((
                    self.size_word.to_owned(),
                    format!("{:.1} MB", megabytes(size)),
                ));
            }
            if let Some(full) = info.full {
                fields.push((
                    self.full_word.to_owned(),
                    (if full { self.yes } else { self.no }).to_owned(),
                ));
            }
            sources.push(Source {
                parent,
                id: name,
                kind: "channel",
                note,
                fields,
            });
        }
        troubles.sort_by_key(|hit| std::cmp::Reverse(hit.time));
        Ok(Read {
            cut: cut_sources || troubles.len() >= TROUBLES_MOST,
            sources,
            troubles,
            // Out of time: the channels left are listed, their errors not read.
            note: (unread_channels > 0).then(|| {
                ut_plugin_kit::text::fill(
                    self.timed_out,
                    &[("count", &unread_channels.to_string())],
                )
            }),
        })
    }

    fn lines(&self, ask: &Ask, until: Instant) -> Result<Vec<Hit>> {
        let most = ask.most.clamp(1, LINES_MOST);
        let names: Vec<String> = if ask.sources.is_empty() {
            self.written_since(ask.from)?
                .into_iter()
                .map(|(name, _)| name)
                .collect()
        } else {
            ask.sources.iter().map(|source| source.id.clone()).collect()
        };
        let query = xpath(Some(ask.from), Some(ask.to), ask.least);
        let scanned = if ask.text.is_empty() {
            most
        } else {
            SCANNED_MOST
        };
        let mut all = Vec::new();
        let mut unread = Vec::new();
        for name in &names {
            match records(name, &query, most, scanned, &|hit| ask.keeps(hit), until) {
                Ok(found) => all.extend(found),
                Err(why) => unread.push(format!("{name}: {}", self.note(&why))),
            }
        }
        if all.is_empty() && !unread.is_empty() && unread.len() == names.len() {
            bail!("{}", unread.join("; "));
        }
        Ok(crate::model::newest(all, most))
    }

    fn details(&self, source: &Source, _until: Instant) -> Vec<(String, String)> {
        source.fields.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_xpath_holds_the_time_and_level() {
        assert_eq!(xpath(None, None, None), "*");
        assert_eq!(
            xpath(Some(0), Some(999), Some(Level::Error)),
            "*[System[TimeCreated[@SystemTime>='1970-01-01T00:00:00.000Z' and @SystemTime<='1970-01-01T00:00:01.000Z'] and (Level=1 or Level=2)]]"
        );
    }

    #[test]
    fn a_product_with_two_channels_or_more_is_folded() {
        assert_eq!(
            EventLogs::products(&[
                "System",
                "Made-Up-Disk/Operational",
                "Made-Up-Disk/Admin",
                "Made-Up-Net/Operational",
            ]),
            [
                None,
                Some("Made-Up-Disk".to_owned()),
                Some("Made-Up-Disk".to_owned()),
                None
            ]
        );
    }

    #[test]
    fn a_read_out_of_time_says_so() {
        let logs = EventLogs {
            denied: "denied",
            unreadable: "unreadable {code}",
            records_word: "Records",
            size_word: "Size",
            full_word: "Full",
            yes: "yes",
            no: "no",
            timed_out: "{count} not read",
            unlisted: "unlisted {code}",
        };
        let since = chrono::Utc::now().timestamp_millis() - 60_000;
        let read = logs.read(since, Instant::now()).expect("listed");
        assert_eq!(read.troubles.len(), 0);
        assert_eq!(
            read.note,
            Some(format!("{} not read", read.sources.len())),
            "every channel listed, none read"
        );
        let read = logs
            .read(since, Instant::now() + std::time::Duration::from_secs(30))
            .expect("read");
        assert_eq!(read.note, None, "in time");
    }

    #[test]
    fn this_machine_s_channels_are_listed_and_read() {
        let names = channels().expect("the channels");
        assert!(
            names.iter().any(|name| name == "System"),
            "{} channels",
            names.len()
        );
        let system = info("System").expect("System's info");
        assert!(system.written.is_some() && system.records.is_some());
        let found = records(
            "System",
            &xpath(None, None, None),
            3,
            3,
            &|_| true,
            Instant::now() + std::time::Duration::from_secs(10),
        )
        .expect("System is readable by everyone");
        assert_ne!(found.len(), 0, "System has records");
        assert!(
            found.windows(2).all(|pair| pair[0].time >= pair[1].time),
            "newest first"
        );
        assert!(
            found
                .iter()
                .all(|hit| hit.source == "System" && !hit.message.is_empty())
        );
    }
}
