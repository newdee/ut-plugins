//! iCalendar (RFC 5545), as calendars publish it (Google, Outlook, iCloud, Fastmail): the events
//! of a file, and their times between two moments, repeating ones expanded.
//!
//! Read: lines unfolded; `VEVENT`s with `UID`, `SUMMARY`, `LOCATION`, `DESCRIPTION`, `DTSTART`,
//! `DTEND` or `DURATION`, `RRULE`, `RDATE`, `EXDATE`, `RECURRENCE-ID`, `STATUS`, `ORGANIZER` and
//! `ATTENDEE`; time zones by IANA name, by the Windows names Outlook writes, else by the file's own
//! `VTIMEZONE` (its standard offset, summer time not followed). A time with no zone is the
//! person's local time; a date is a whole day.

use std::collections::{HashMap, HashSet};
use std::str::FromStr as _;

use chrono::{
    DateTime, Duration, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone as _, Utc,
};

/// The most times of one repeating event given for one question.
const TIMES_MOST: u16 = 1000;

/// A time zone, as far as it could be known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Utc,
    Local,
    Named(chrono_tz::Tz),
    /// A `VTIMEZONE` that names no zone known: its standard offset.
    Fixed(FixedOffset),
}

/// A moment as written: a date (a whole day) or a time in a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Day(NaiveDate),
    At(NaiveDateTime, Zone),
}

impl When {
    /// Milliseconds since 1970; a date is its local midnight.
    pub fn millis(self) -> i64 {
        match self {
            Self::Day(day) => local_millis(day.and_hms_opt(0, 0, 0).unwrap_or_default()),
            Self::At(time, zone) => match zone {
                Zone::Utc => Utc.from_utc_datetime(&time).timestamp_millis(),
                Zone::Local => local_millis(time),
                Zone::Named(tz) => tz.from_local_datetime(&time).earliest().map_or_else(
                    || Utc.from_utc_datetime(&time).timestamp_millis(),
                    |t| t.timestamp_millis(),
                ),
                Zone::Fixed(offset) => offset
                    .from_local_datetime(&time)
                    .earliest()
                    .map_or(0, |t| t.timestamp_millis()),
            },
        }
    }
}

fn local_millis(time: NaiveDateTime) -> i64 {
    Local.from_local_datetime(&time).earliest().map_or_else(
        || Utc.from_utc_datetime(&time).timestamp_millis(),
        |t| t.timestamp_millis(),
    )
}

/// Someone invited, and their answer as written (`ACCEPTED`, `DECLINED`, `TENTATIVE`,
/// `NEEDS-ACTION`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attendee {
    pub name: String,
    pub address: String,
    pub answer: String,
}

/// An event as the file has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub uid: String,
    pub title: String,
    pub place: String,
    pub text: String,
    pub start: When,
    /// The length: from `DTEND` or `DURATION`; none for an event of no length.
    pub length: Duration,
    pub rule: Option<String>,
    pub extra: Vec<When>,
    pub except: Vec<When>,
    /// The time of the repeat it stands in for, if it changes one.
    pub replaces: Option<When>,
    pub cancelled: bool,
    pub organizer: String,
    pub attendees: Vec<Attendee>,
}

/// One time an event happens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Happening {
    pub event: usize,
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
}

/// A calendar file, read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Calendar {
    pub events: Vec<Event>,
    /// What could not be read (an event with no start, a time), for UnifyTerm's log.
    pub problems: Vec<String>,
}

/// A property line: its name, parameters and value.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

impl Line {
    fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// The file's lines, unfolded (a line beginning with a space or tab goes on the one before).
fn unfolded(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = raw.strip_prefix([' ', '\t'])
            && let Some(last) = lines.last_mut()
        {
            last.push_str(rest);
        } else if !raw.is_empty() {
            lines.push(raw.to_owned());
        }
    }
    lines
}

/// `NAME;P=V;Q="a:b":value`, read.
fn line(raw: &str) -> Option<Line> {
    let mut quoted = false;
    let mut split = None;
    for (index, c) in raw.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => {
                split = Some(index);
                break;
            }
            _ => {}
        }
    }
    let split = split?;
    let (head, value) = (&raw[..split], &raw[split + 1..]);
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in head.chars() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => parts.push(std::mem::take(&mut current)),
            other => current.push(other),
        }
    }
    parts.push(current);
    let mut parts = parts.into_iter();
    let name = parts.next()?.trim().to_ascii_uppercase();
    let params = parts
        .filter_map(|part| {
            let (key, value) = part.split_once('=')?;
            Some((key.trim().to_ascii_uppercase(), value.to_owned()))
        })
        .collect();
    Some(Line {
        name,
        params,
        value: value.to_owned(),
    })
}

/// A TEXT value's escapes undone.
fn unescaped(value: &str) -> String {
    let mut text = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => text.push('\n'),
                Some(other) => text.push(other),
                None => {}
            }
        } else {
            text.push(c);
        }
    }
    text
}

/// The Windows names Outlook and Exchange write, for the zones most used.
const WINDOWS: [(&str, &str); 40] = [
    ("China Standard Time", "Asia/Shanghai"),
    ("Taipei Standard Time", "Asia/Taipei"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("India Standard Time", "Asia/Kolkata"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("SE Asia Standard Time", "Asia/Bangkok"),
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("E. Australia Standard Time", "Australia/Brisbane"),
    ("W. Australia Standard Time", "Australia/Perth"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
    ("GMT Standard Time", "Europe/London"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Romance Standard Time", "Europe/Paris"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("E. Europe Standard Time", "Europe/Chisinau"),
    ("FLE Standard Time", "Europe/Kiev"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("Israel Standard Time", "Asia/Jerusalem"),
    ("South Africa Standard Time", "Africa/Johannesburg"),
    ("Egypt Standard Time", "Africa/Cairo"),
    ("Eastern Standard Time", "America/New_York"),
    ("Central Standard Time", "America/Chicago"),
    ("Mountain Standard Time", "America/Denver"),
    ("US Mountain Standard Time", "America/Phoenix"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("Atlantic Standard Time", "America/Halifax"),
    ("Canada Central Standard Time", "America/Regina"),
    ("Central America Standard Time", "America/Guatemala"),
    ("SA Pacific Standard Time", "America/Bogota"),
    ("E. South America Standard Time", "America/Sao_Paulo"),
    ("Argentina Standard Time", "America/Buenos_Aires"),
    ("UTC", "UTC"),
];

/// The zone a `TZID` names: an IANA name (also at the end of a path, as Mozilla writes it), a
/// Windows name, or the file's own `VTIMEZONE`.
fn zone_named(tzid: &str, own: &HashMap<String, FixedOffset>) -> Option<Zone> {
    let tzid = tzid.trim().trim_matches('"');
    if let Ok(tz) = chrono_tz::Tz::from_str(tzid) {
        return Some(Zone::Named(tz));
    }
    let parts: Vec<&str> = tzid.split('/').filter(|part| !part.is_empty()).collect();
    for take in [3, 2, 1] {
        if parts.len() >= take
            && let Ok(tz) = chrono_tz::Tz::from_str(&parts[parts.len() - take..].join("/"))
        {
            return Some(Zone::Named(tz));
        }
    }
    if let Some((_, iana)) = WINDOWS
        .iter()
        .find(|(windows, _)| windows.eq_ignore_ascii_case(tzid))
        && let Ok(tz) = chrono_tz::Tz::from_str(iana)
    {
        return Some(Zone::Named(tz));
    }
    own.get(tzid).copied().map(Zone::Fixed)
}

/// A date or date-time value with its `TZID` or `VALUE=DATE`.
fn when(value: &str, tzid: Option<&str>, own: &HashMap<String, FixedOffset>) -> Option<When> {
    let value = value.trim();
    if value.len() == 8 {
        return NaiveDate::parse_from_str(value, "%Y%m%d")
            .ok()
            .map(When::Day);
    }
    let (text, utc) = match value.strip_suffix(['Z', 'z']) {
        Some(text) => (text, true),
        None => (value, false),
    };
    let time = NaiveDateTime::parse_from_str(text, "%Y%m%dT%H%M%S").ok()?;
    let zone = if utc {
        Zone::Utc
    } else {
        match tzid {
            Some(tzid) => zone_named(tzid, own).unwrap_or(Zone::Local),
            None => Zone::Local,
        }
    };
    Some(When::At(time, zone))
}

/// An RFC 5545 duration (`PT1H30M`, `P1D`, `-PT15M`).
fn duration(value: &str) -> Option<Duration> {
    let value = value.trim();
    let (negative, value) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value.strip_prefix('+').unwrap_or(value)),
    };
    let value = value.strip_prefix('P')?;
    let mut total = Duration::zero();
    let mut number = String::new();
    let mut in_time = false;
    for c in value.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' => number.push(c),
            unit => {
                let n: i64 = number.parse().ok()?;
                number.clear();
                total += match (unit, in_time) {
                    ('W', _) => Duration::weeks(n),
                    ('D', _) => Duration::days(n),
                    ('H', true) => Duration::hours(n),
                    ('M', true) => Duration::minutes(n),
                    ('S', true) => Duration::seconds(n),
                    _ => return None,
                };
            }
        }
    }
    Some(if negative { -total } else { total })
}

/// The address in `mailto:a@b.c`.
fn address(value: &str) -> String {
    let value = value.trim();
    value
        .strip_prefix("mailto:")
        .or_else(|| value.strip_prefix("MAILTO:"))
        .unwrap_or(value)
        .to_owned()
}

/// Reads a calendar file.
pub fn parse(text: &str) -> Calendar {
    let lines: Vec<Line> = unfolded(text).iter().filter_map(|raw| line(raw)).collect();
    // The file's own zones first: an event may name one defined after it.
    let mut own: HashMap<String, FixedOffset> = HashMap::new();
    let mut tzid: Option<String> = None;
    let mut in_standard = false;
    for line in &lines {
        match (line.name.as_str(), line.value.to_ascii_uppercase().as_str()) {
            ("BEGIN", "VTIMEZONE") => tzid = None,
            ("TZID", _) => tzid = Some(line.value.trim().to_owned()),
            ("BEGIN", "STANDARD") => in_standard = true,
            ("END", "STANDARD") => in_standard = false,
            ("TZOFFSETTO", _) if in_standard => {
                if let (Some(tzid), Some(offset)) = (&tzid, offset(&line.value)) {
                    own.entry(tzid.clone()).or_insert(offset);
                }
            }
            _ => {}
        }
    }
    let mut calendar = Calendar::default();
    let mut depth_in_event: Option<usize> = None;
    let mut depth = 0_usize;
    let mut fields: Vec<&Line> = Vec::new();
    for line in &lines {
        match line.name.as_str() {
            "BEGIN" => {
                depth += 1;
                if line.value.trim().eq_ignore_ascii_case("VEVENT") && depth_in_event.is_none() {
                    depth_in_event = Some(depth);
                    fields.clear();
                }
            }
            "END" => {
                if depth_in_event == Some(depth) {
                    depth_in_event = None;
                    match event(&fields, &own) {
                        Ok(found) => calendar.events.push(found),
                        Err(problem) => calendar.problems.push(problem),
                    }
                }
                depth = depth.saturating_sub(1);
            }
            // A VALARM inside the event is deeper: its lines are not the event's.
            _ if depth_in_event == Some(depth) => fields.push(line),
            _ => {}
        }
    }
    calendar
}

/// `+0800`, `-0530`.
fn offset(value: &str) -> Option<FixedOffset> {
    let value = value.trim();
    let sign = match value.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let digits = &value[1..];
    if digits.len() < 4 {
        return None;
    }
    let hours: i32 = digits[..2].parse().ok()?;
    let minutes: i32 = digits[2..4].parse().ok()?;
    FixedOffset::east_opt(sign * (hours * 3600 + minutes * 60))
}

fn event(fields: &[&Line], own: &HashMap<String, FixedOffset>) -> Result<Event, String> {
    let get = |name: &str| fields.iter().find(|line| line.name == name).copied();
    let text = |name: &str| {
        get(name)
            .map(|line| unescaped(&line.value))
            .unwrap_or_default()
    };
    let uid = text("UID");
    let start_line = get("DTSTART").ok_or_else(|| format!("an event with no start ({uid})"))?;
    let start = when(&start_line.value, start_line.param("TZID"), own)
        .ok_or_else(|| format!("an unreadable start {:?} ({uid})", start_line.value))?;
    let end = get("DTEND").and_then(|line| when(&line.value, line.param("TZID"), own));
    let length = match (end, get("DURATION").and_then(|line| duration(&line.value))) {
        (Some(end), _) => Duration::milliseconds(end.millis() - start.millis()),
        (None, Some(length)) => length,
        // RFC 5545: a date with no end lasts the day; a time with no end, no time.
        (None, None) if matches!(start, When::Day(_)) => Duration::days(1),
        (None, None) => Duration::zero(),
    };
    let many = |name: &str| -> Vec<When> {
        fields
            .iter()
            .filter(|line| line.name == name)
            .flat_map(|line| {
                line.value
                    .split(',')
                    .filter_map(|value| when(value, line.param("TZID"), own))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let organizer = get("ORGANIZER")
        .map(|line| {
            line.param("CN").map_or_else(
                || address(&line.value),
                |name| name.trim_matches('"').to_owned(),
            )
        })
        .unwrap_or_default();
    let attendees = fields
        .iter()
        .filter(|line| line.name == "ATTENDEE")
        .map(|line| Attendee {
            name: line.param("CN").map_or_else(
                || address(&line.value),
                |name| name.trim_matches('"').to_owned(),
            ),
            address: address(&line.value),
            answer: line
                .param("PARTSTAT")
                .unwrap_or("NEEDS-ACTION")
                .to_ascii_uppercase(),
        })
        .collect();
    Ok(Event {
        uid,
        title: text("SUMMARY"),
        place: text("LOCATION"),
        text: text("DESCRIPTION"),
        start,
        length: length.max(Duration::zero()),
        rule: get("RRULE").map(|line| line.value.trim().to_owned()),
        extra: many("RDATE"),
        except: many("EXDATE"),
        replaces: get("RECURRENCE-ID").and_then(|line| when(&line.value, line.param("TZID"), own)),
        cancelled: text("STATUS").trim().eq_ignore_ascii_case("CANCELLED"),
        organizer,
        attendees,
    })
}

/// The zone rrule expands in, for a start.
fn rrule_start(start: When) -> Option<DateTime<rrule::Tz>> {
    match start {
        When::Day(day) => rrule::Tz::LOCAL
            .from_local_datetime(&day.and_hms_opt(0, 0, 0)?)
            .earliest(),
        When::At(time, Zone::Utc) => Some(rrule::Tz::UTC.from_utc_datetime(&time)),
        When::At(time, Zone::Local) => rrule::Tz::LOCAL.from_local_datetime(&time).earliest(),
        When::At(time, Zone::Named(tz)) => rrule::Tz::Tz(tz).from_local_datetime(&time).earliest(),
        // A zone known only by its offset: expanded in UTC, from the same moment.
        When::At(time, Zone::Fixed(offset)) => {
            let moment = offset.from_local_datetime(&time).earliest()?;
            Some(rrule::Tz::UTC.from_utc_datetime(&moment.naive_utc()))
        }
    }
}

impl Calendar {
    /// Every time an event happens that overlaps `from..to` (milliseconds), earliest first; and
    /// the problems met expanding repeats.
    pub fn between(&self, from: i64, to: i64) -> (Vec<Happening>, Vec<String>) {
        let mut problems = Vec::new();
        // The repeats changed or cancelled by an event of their own, by UID.
        let mut replaced: HashMap<&str, HashSet<i64>> = HashMap::new();
        for event in &self.events {
            if let Some(original) = event.replaces {
                replaced
                    .entry(event.uid.as_str())
                    .or_default()
                    .insert(original.millis());
            }
        }
        let mut found = Vec::new();
        for (index, event) in self.events.iter().enumerate() {
            if event.cancelled {
                continue;
            }
            let length = event.length.num_milliseconds();
            let all_day = matches!(event.start, When::Day(_));
            let mut starts: Vec<i64> = vec![event.start.millis()];
            if event.replaces.is_none()
                && let Some(rule) = &event.rule
            {
                match expand(event, rule, from - length, to) {
                    Ok(times) => starts = times,
                    Err(problem) => {
                        problems.push(format!("{} ({}): {problem}", event.title, event.uid));
                    }
                }
            }
            starts.extend(event.extra.iter().map(|when| when.millis()));
            let except: HashSet<i64> = event.except.iter().map(|when| when.millis()).collect();
            let skipped = replaced.get(event.uid.as_str());
            starts.sort_unstable();
            starts.dedup();
            for start in starts {
                let end = start + length;
                let overlaps = start < to && (end > from || (length == 0 && start >= from));
                let own_change = event.replaces.is_some();
                if !overlaps
                    || except.contains(&start)
                    || (!own_change && skipped.is_some_and(|times| times.contains(&start)))
                {
                    continue;
                }
                found.push(Happening {
                    event: index,
                    start,
                    end,
                    all_day,
                });
            }
        }
        found.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.event.cmp(&b.event)));
        (found, problems)
    }
}

/// The starts of a repeating event from `from` to `to`.
fn expand(event: &Event, rule: &str, from: i64, to: i64) -> Result<Vec<i64>, String> {
    let start = rrule_start(event.start).ok_or("an unreadable start")?;
    let parsed: rrule::RRule<rrule::Unvalidated> =
        rule.parse().map_err(|error| format!("{error}"))?;
    let set = parsed.build(start).map_err(|error| format!("{error}"))?;
    let edge = |millis: i64| {
        rrule::Tz::UTC
            .timestamp_millis_opt(millis)
            .single()
            .ok_or_else(|| "a time out of range".to_owned())
    };
    // `after` and `before` leave out their own moments: one millisecond wider each side.
    let got = set
        .after(edge(from - 1)?)
        .before(edge(to + 1)?)
        .all(TIMES_MOST);
    Ok(got.dates.iter().map(DateTime::timestamp_millis).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(text: &str) -> i64 {
        DateTime::parse_from_rfc3339(text)
            .expect("a time")
            .timestamp_millis()
    }

    const FILE: &str = "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Work\r\n\
BEGIN:VTIMEZONE\r\nTZID:Odd Zone\r\nBEGIN:STANDARD\r\nTZOFFSETTO:+0530\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
BEGIN:VEVENT\r\nUID:weekly\r\nSUMMARY:Standup\\, daily\r\nDTSTART;TZID=Asia/Shanghai:20261130T093000\r\n\
DTEND;TZID=Asia/Shanghai:20261130T094500\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR\r\nEXDATE;TZID=Asia/Shanghai:20261204T093000\r\n\
LOCATION:Room 4\r\nDESCRIPTION:Line one\\nLine two that is folded \r\n over a line\r\n\
ORGANIZER;CN=\"Zhang, San\":mailto:zs@example.com\r\n\
ATTENDEE;CN=Me;PARTSTAT=TENTATIVE:mailto:me@example.com\r\n\
BEGIN:VALARM\r\nSUMMARY:not the title\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:weekly\r\nRECURRENCE-ID;TZID=Asia/Shanghai:20261202T093000\r\nSUMMARY:Standup moved\r\n\
DTSTART;TZID=Asia/Shanghai:20261202T110000\r\nDURATION:PT15M\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:day\r\nSUMMARY:Offsite\r\nDTSTART;VALUE=DATE:20261203\r\nDTEND;VALUE=DATE:20261205\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:gone\r\nSUMMARY:Cancelled\r\nSTATUS:CANCELLED\r\nDTSTART:20261201T010000Z\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:win\r\nSUMMARY:Outlook\r\nDTSTART;TZID=China Standard Time:20261201T140000\r\nDTEND;TZID=China Standard Time:20261201T150000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:own\r\nSUMMARY:Own zone\r\nDTSTART;TZID=Odd Zone:20261201T100000\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:broken\r\nSUMMARY:No start\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn a_file_is_read_with_its_escapes_folds_and_zones() {
        let calendar = parse(FILE);
        assert_eq!(calendar.events.len(), 6);
        assert_eq!(calendar.problems, ["an event with no start (broken)"]);
        let standup = &calendar.events[0];
        assert_eq!(standup.title, "Standup, daily", "not the alarm's summary");
        assert_eq!(
            standup.text,
            "Line one\nLine two that is folded over a line"
        );
        assert_eq!(standup.organizer, "Zhang, San");
        assert_eq!(standup.attendees[0].answer, "TENTATIVE");
        assert_eq!(standup.length, Duration::minutes(15));
        let outlook = &calendar.events[4];
        assert_eq!(
            outlook.start.millis(),
            utc("2026-12-01T06:00:00Z"),
            "a Windows name"
        );
        assert_eq!(
            calendar.events[5].start.millis(),
            utc("2026-12-01T04:30:00Z"),
            "the file's own zone"
        );
    }

    #[test]
    fn a_week_holds_the_repeats_the_changes_and_whole_days() {
        let calendar = parse(FILE);
        let (found, problems) = calendar.between(
            utc("2026-11-30T00:00:00+08:00"),
            utc("2026-12-07T00:00:00+08:00"),
        );
        assert!(problems.is_empty(), "{problems:?}");
        let shown: Vec<(&str, i64)> = found
            .iter()
            .map(|h| (calendar.events[h.event].title.as_str(), h.start))
            .collect();
        assert_eq!(
            shown,
            [
                ("Standup, daily", utc("2026-11-30T09:30:00+08:00")),
                ("Own zone", utc("2026-12-01T10:00:00+05:30")),
                ("Outlook", utc("2026-12-01T14:00:00+08:00")),
                ("Standup moved", utc("2026-12-02T11:00:00+08:00")),
                (
                    "Offsite",
                    When::Day(NaiveDate::from_ymd_opt(2026, 12, 3).expect("a day")).millis()
                ),
            ],
            "Wednesday's repeat moved, Friday's left out, the cancelled not shown"
        );
        let offsite = found.last().expect("offsite");
        assert!(offsite.all_day);
        assert_eq!(
            offsite.end - offsite.start,
            Duration::days(2).num_milliseconds()
        );
    }

    #[test]
    fn an_event_that_began_before_shows_while_it_lasts() {
        let calendar = parse(FILE);
        let thursday = utc("2026-12-04T12:00:00+08:00");
        let (found, _) = calendar.between(thursday, thursday + 3_600_000);
        assert_eq!(found.len(), 1, "the offsite, begun the day before");
    }

    #[test]
    fn a_bad_rule_says_so_and_shows_the_first_time() {
        let text = "BEGIN:VEVENT\nUID:x\nSUMMARY:S\nDTSTART:20261201T010000Z\nRRULE:FREQ=SOMETIMES\nEND:VEVENT\n";
        let calendar = parse(text);
        let (found, problems) =
            calendar.between(utc("2026-11-30T00:00:00Z"), utc("2026-12-07T00:00:00Z"));
        assert_eq!(found.len(), 1);
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn durations_and_offsets_read() {
        assert_eq!(duration("PT1H30M"), Some(Duration::minutes(90)));
        assert_eq!(duration("P1DT2H"), Some(Duration::hours(26)));
        assert_eq!(duration("P2W"), Some(Duration::weeks(2)));
        assert_eq!(duration("-PT15M"), Some(-Duration::minutes(15)));
        assert_eq!(duration("1H"), None);
        assert_eq!(
            offset("-0330"),
            FixedOffset::east_opt(-(3 * 3600 + 30 * 60))
        );
        assert_eq!(offset("0800"), None);
        assert_eq!(unescaped(r"a\;b\\c\Nd"), "a;b\\c\nd");
    }

    #[test]
    fn odd_files_read_as_far_as_they_go() {
        let empty = parse("BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n");
        assert!(empty.events.is_empty() && empty.problems.is_empty());
        assert_eq!(parse("").events.len(), 0);
        let backwards = parse(
            "BEGIN:VEVENT\nUID:b\nDTSTART:20261201T100000Z\nDTEND:20261201T090000Z\nEND:VEVENT\n",
        );
        assert_eq!(
            backwards.events[0].length,
            Duration::zero(),
            "an end before the start: no length"
        );
        let unreadable = parse(
            "BEGIN:VEVENT\nUID:u\nDTSTART:tomorrow\nEND:VEVENT\nBEGIN:VEVENT\nUID:open\nDTSTART:20261201T100000Z\n",
        );
        assert_eq!(
            unreadable.events.len(),
            0,
            "an event never ended is not one"
        );
        assert_eq!(unreadable.problems.len(), 1);
        let lossy = String::from_utf8_lossy(
            b"BEGIN:VEVENT\nUID:x\nSUMMARY:caf\xe9\nDTSTART:20261201T100000Z\nEND:VEVENT\n",
        )
        .into_owned();
        assert_eq!(parse(&lossy).events[0].title, "caf\u{fffd}");
    }

    #[test]
    fn five_thousand_repeating_events_give_a_week_quickly() {
        let mut text = String::from("BEGIN:VCALENDAR\r\n");
        for i in 0..5000 {
            let month = i % 12 + 1;
            text.push_str("BEGIN:VEVENT\r\nUID:e");
            text.push_str(&i.to_string());
            text.push_str("\r\nSUMMARY:E\r\nDTSTART;TZID=Asia/Shanghai:2020");
            text.push_str(if month < 10 { "0" } else { "" });
            text.push_str(&month.to_string());
            text.push_str(
                "01T090000\r\nDURATION:PT30M\r\nRRULE:FREQ=WEEKLY;BYDAY=MO\r\nEND:VEVENT\r\n",
            );
        }
        text.push_str("END:VCALENDAR\r\n");
        let began = std::time::Instant::now();
        let calendar = parse(&text);
        let parsed = began.elapsed();
        let began = std::time::Instant::now();
        let (found, problems) = calendar.between(
            utc("2026-11-30T00:00:00+08:00"),
            utc("2026-12-07T00:00:00+08:00"),
        );
        let expanded = began.elapsed();
        assert_eq!(problems, [] as [std::string::String; 0]);
        assert_eq!(found.len(), 5000, "each once that Monday");
        eprintln!("parsed in {parsed:?}, a week in {expanded:?}");
        // UnifyTerm runs the release build and waits 10 seconds: that is held to 2. A test build
        // is many times slower (3.4 s here, 6.5 s on CI's runners), so it is held only to 60.
        let most = if cfg!(debug_assertions) { 60 } else { 2 };
        assert!(
            expanded < std::time::Duration::from_secs(most),
            "a week in {expanded:?}"
        );
    }
}
