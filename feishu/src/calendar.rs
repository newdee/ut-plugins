//! The person's Feishu calendar as an agenda view (UnifyTerm 0.11 and later): the events of their
//! primary calendar, read with `lark-cli calendar +agenda`. It only reads (scope
//! `calendar:calendar.event:read`).
//!
//! `+agenda` gives the API's event instances without the cancelled ones, without `status` and
//! `attendees`, with `start_time.datetime`/`end_time.datetime` (RFC 3339) for a timed event and
//! `date` (`YYYY-MM-DD`) for an all-day one, whose end date it makes the last day of the event.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use chrono::{DateTime, Datelike as _, Local, NaiveDate, TimeDelta, TimeZone as _};
use serde_json::{Value, json};

use crate::ASKED_WITHIN;
use crate::lark::{Lark, text_of};
use crate::words::Words;
use ut_plugin_kit::rpc::Peer;

/// The view's id.
pub const VIEW: &str = "calendar";
/// The longest time asked of lark-cli at once, in days: lark-cli splits more than 40 into
/// several calls, which would not end within UnifyTerm's wait.
pub const DAYS_MOST: i64 = 31;

/// An event, as UnifyTerm's agenda draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub title: String,
    /// Milliseconds since 1970; `end` is the moment after it (the next midnight for whole days).
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub place: String,
    /// The person's answer, in the protocol's words.
    pub status: &'static str,
    pub organizer: String,
    pub text: String,
}

impl Event {
    /// The event as `events/list` gives it.
    pub fn to_json(&self, words: &Words) -> Value {
        let mut text = Vec::new();
        if !self.organizer.is_empty() {
            text.push(format!("{}: {}", words.organizer, self.organizer));
        }
        if !self.text.is_empty() {
            text.push(self.text.clone());
        }
        json!({"id": self.id, "title": self.title, "start": self.start, "end": self.end,
               "allDay": self.all_day, "where": self.place, "status": self.status,
               "text": text.join("\n\n")})
    }
}

/// The events lark-cli gave, earliest first; a row with no id or no time it can read is left out.
pub fn events(data: &Value, words: &Words) -> Vec<Event> {
    let rows = data.as_array().map_or(&[][..], Vec::as_slice);
    let mut events: Vec<Event> = rows.iter().filter_map(|row| event(row, words)).collect();
    events.sort_by(|a, b| (a.start, &a.id).cmp(&(b.start, &b.id)));
    events
}

fn event(row: &Value, words: &Words) -> Option<Event> {
    let id = text_of(row, "event_id")?;
    let (start, start_day) = moment(row.get("start_time")?)?;
    let (end, end_day) = moment(row.get("end_time")?)?;
    let all_day = start_day && end_day;
    // An all-day event ends after its last day (lark-cli gives the last day itself).
    let end = if all_day {
        end + TimeDelta::days(1).num_milliseconds()
    } else {
        end
    };
    let organizer = row
        .pointer("/event_organizer/display_name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let place = row
        .get("location")
        .and_then(|location| text_of(location, "name").or_else(|| text_of(location, "address")))
        .unwrap_or_default();
    Some(Event {
        id,
        title: text_of(row, "summary").unwrap_or_else(|| words.untitled.to_owned()),
        start,
        end: end.max(start),
        all_day,
        place,
        status: answer(row.get("self_rsvp_status").and_then(Value::as_str)),
        organizer,
        text: text_of(row, "description").unwrap_or_default(),
    })
}

/// A `start_time` or `end_time`: its moment in milliseconds, and whether it is a day (all-day).
fn moment(time: &Value) -> Option<(i64, bool)> {
    if let Some(datetime) = text_of(time, "datetime") {
        return Some((
            DateTime::parse_from_rfc3339(&datetime)
                .ok()?
                .timestamp_millis(),
            false,
        ));
    }
    // As the API gives it, should lark-cli leave it: seconds.
    if let Some(seconds) = text_of(time, "timestamp") {
        return Some((seconds.parse::<i64>().ok()?.checked_mul(1000)?, false));
    }
    let date = NaiveDate::parse_from_str(&text_of(time, "date")?, "%Y-%m-%d").ok()?;
    let midnight = Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .earliest()?;
    Some((midnight.timestamp_millis(), true))
}

/// The person's answer (`self_rsvp_status`) in the protocol's words. None: their own event.
fn answer(rsvp: Option<&str>) -> &'static str {
    match rsvp {
        Some("needs_action") => "invited",
        Some("tentative") => "tentative",
        Some("decline" | "removed") => "declined",
        _ => "accepted",
    }
}

/// Whether the time from `from` to `to` (milliseconds) may be asked of lark-cli.
fn check(from: i64, to: i64) -> Result<()> {
    if to <= from {
        bail!("the time asked for ends before it starts");
    }
    if to.saturating_sub(from) > TimeDelta::days(DAYS_MOST).num_milliseconds() {
        bail!("more than {DAYS_MOST} days asked for at once");
    }
    Ok(())
}

/// The events between `from` and `to` (milliseconds), read from Feishu now, waiting at most
/// `within`.
pub fn read(
    lark: &Lark,
    from: i64,
    to: i64,
    words: &Words,
    within: Duration,
) -> Result<Vec<Event>> {
    check(from, to)?;
    // lark-cli takes seconds; the last second is the one the time ends in.
    let start = from.div_euclid(1000).to_string();
    let end = (to - 1).div_euclid(1000).to_string();
    let data = lark.run(
        &[
            "calendar", "+agenda", "--as", "user", "--start", &start, "--end", &end,
        ],
        None,
        within,
    )?;
    Ok(events(&data, words))
}

/// The longest a read in the background may take (none waits for it but the view).
const READ_WITHIN: Duration = Duration::from_secs(30);
/// The most times kept (weeks looked at); the least lately read go first.
const KEPT_MOST: usize = 16;

/// Each time UnifyTerm asked for (from, to), and what is known of it.
type Times = HashMap<(i64, i64), Kept>;

/// What is known of one time UnifyTerm asked for.
#[derive(Debug, Default)]
struct Kept {
    events: Option<Vec<Event>>,
    /// When it was last read (or failed to be); none: to be read again.
    read_at: Option<Instant>,
    /// A read of it is under way.
    reading: bool,
    /// Why the last read failed, when no events are known: what is answered until a read
    /// succeeds (a failure is not read again before `fresh` has passed, so never in a loop).
    failed: Option<String>,
}

/// The times UnifyTerm asked for (weeks) and their events. lark-cli took 2.7 to 6.7 seconds for
/// `+agenda`, near the 8 UnifyTerm's 10-second wait leaves, so a time is read in the background:
/// `events/list` answers with what is kept and reads it again when it is older than `fresh`; a
/// time not kept yet is waited for up to [`ASKED_WITHIN`], and one that comes later is told with
/// `view/changed`, after which UnifyTerm asks again.
#[derive(Debug)]
pub struct Weeks {
    lark: std::result::Result<Lark, String>,
    out: Peer,
    words: &'static Words,
    fresh: Duration,
    /// The window's run tells UnifyTerm a time it read later; the web page's tells nothing.
    tells: bool,
    kept: Arc<(Mutex<Times>, Condvar)>,
}

impl Weeks {
    pub fn new(
        lark: std::result::Result<Lark, String>,
        out: Peer,
        words: &'static Words,
        fresh: Duration,
        tells: bool,
    ) -> Self {
        Self {
            lark,
            out,
            words,
            fresh,
            tells,
            kept: Arc::default(),
        }
    }

    /// `events/list` `{view, from, to}`: the view's events.
    pub fn list(&self, params: &Value) -> Result<Value> {
        let (Some(from), Some(to)) = (
            params.get("from").and_then(Value::as_i64),
            params.get("to").and_then(Value::as_i64),
        ) else {
            bail!("no from or to");
        };
        let events = self.events(from, to, ASKED_WITHIN)?;
        let events: Vec<Value> = events
            .iter()
            .map(|event| event.to_json(self.words))
            .collect();
        Ok(json!({"events": events}))
    }

    /// The events from `from` to `to`: those kept, or those read within `wait`.
    fn events(&self, from: i64, to: i64, wait: Duration) -> Result<Vec<Event>> {
        check(from, to)?;
        self.lark.as_ref().map_err(|why| anyhow::anyhow!("{why}"))?;
        let until = Instant::now() + wait;
        let (kept, changed) = &*self.kept;
        let mut all = kept.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (from, to);
        let time = all.entry(key).or_default();
        let stale = time
            .read_at
            .is_none_or(|read_at| read_at.elapsed() >= self.fresh);
        if stale && !time.reading {
            time.reading = true;
            self.read_behind(key);
        }
        loop {
            let time = all.entry(key).or_default();
            if let Some(events) = &time.events {
                return Ok(events.clone());
            }
            if !time.reading
                && let Some(why) = &time.failed
            {
                bail!("{why}");
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                bail!("{}", self.words.calendar_slow);
            }
            all = changed
                .wait_timeout(all, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Reads `key` on a thread of its own; tells UnifyTerm when its events changed.
    fn read_behind(&self, key: (i64, i64)) {
        let Ok(lark) = self.lark.clone() else {
            return;
        };
        let (kept, out, words) = (Arc::clone(&self.kept), self.out.clone(), self.words);
        let tells = self.tells;
        std::thread::spawn(move || {
            let read = read(&lark, key.0, key.1, words, READ_WITHIN);
            let (all, changed) = &*kept;
            let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
            let time = all.entry(key).or_default();
            time.reading = false;
            time.read_at = Some(Instant::now());
            let news = match read {
                Ok(events) => {
                    let news = time.events.as_ref() != Some(&events);
                    time.events = Some(events);
                    time.failed = None;
                    news
                }
                // Events known: they stay. None: why is answered, to the one who waits and (if
                // it gave up waiting) to UnifyTerm when it asks again; once, not each read.
                Err(error) => {
                    eprintln!("feishu: calendar: {error:#}");
                    if time.events.is_some() {
                        false
                    } else {
                        let why = format!("{error:#}");
                        let news = time.failed.as_ref() != Some(&why);
                        time.failed = Some(why);
                        news
                    }
                }
            };
            forget_oldest(&mut all);
            drop(all);
            changed.notify_all();
            if news && tells {
                out.notify("view/changed", &json!({"view": VIEW}));
            }
        });
    }

    /// Reads the week UnifyTerm asks for first (this one, Monday to Monday), before it asks.
    pub fn read_this_week(&self) {
        // No lark-cli: nothing to read (and `events/list` says why).
        if self.lark.is_err() {
            return;
        }
        let today = Local::now().date_naive();
        let monday = today - TimeDelta::days(i64::from(today.weekday().num_days_from_monday()));
        let midnight = |day: NaiveDate| {
            day.and_hms_opt(0, 0, 0)
                .and_then(|time| Local.from_local_datetime(&time).earliest())
                .map(|time| time.timestamp_millis())
        };
        if let (Some(from), Some(to)) = (midnight(monday), midnight(monday + TimeDelta::days(7))) {
            let mut all = self.kept.0.lock().unwrap_or_else(PoisonError::into_inner);
            let time = all.entry((from, to)).or_default();
            if !time.reading {
                time.reading = true;
                self.read_behind((from, to));
            }
        }
    }

    /// Every kept time is read again when next asked for (the person asked for a refresh).
    pub fn all_stale(&self) {
        let mut all = self.kept.0.lock().unwrap_or_else(PoisonError::into_inner);
        for time in all.values_mut() {
            time.read_at = None;
        }
    }
}

/// Keeps at most [`KEPT_MOST`] times: the least lately read go (never one being read).
fn forget_oldest(all: &mut Times) {
    while all.len() > KEPT_MOST {
        let oldest = all
            .iter()
            .filter(|(_, time)| !time.reading)
            .min_by_key(|(_, time)| time.read_at)
            .map(|(key, _)| *key);
        match oldest {
            Some(key) => {
                all.remove(&key);
            }
            None => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(text: &str) -> i64 {
        let naive =
            chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").expect("a local time");
        Local
            .from_local_datetime(&naive)
            .earliest()
            .expect("it exists")
            .timestamp_millis()
    }

    #[test]
    fn a_timed_event_and_an_all_day_one_as_lark_cli_gives_them() {
        let data = json!([
            {"event_id": "e2_0", "summary": "Retro", "self_rsvp_status": "needs_action",
             "start_time": {"datetime": "2026-12-01T09:30:00+08:00", "timezone": "Asia/Shanghai"},
             "end_time": {"datetime": "2026-12-01T10:15:00+08:00", "timezone": "Asia/Shanghai"},
             "location": {"name": "Room 3", "address": "Floor 3"},
             "event_organizer": {"display_name": "Lin", "user_id": "ou_lin"},
             "description": "**Bring** notes"},
            {"event_id": "e1_0", "summary": "Offsite",
             "start_time": {"date": "2026-11-30", "timezone": "UTC"},
             "end_time": {"date": "2026-12-01", "timezone": "UTC"}}
        ]);
        let got = events(&data, &Words::EN);
        assert_eq!(got.len(), 2);
        let offsite = &got[0];
        assert_eq!(
            (offsite.id.as_str(), offsite.all_day, offsite.status),
            ("e1_0", true, "accepted")
        );
        assert_eq!(
            (offsite.start, offsite.end),
            (local("2026-11-30 00:00"), local("2026-12-02 00:00")),
            "both days, to the midnight after the last"
        );
        let retro = &got[1];
        assert_eq!(
            (retro.start, retro.end),
            (1_796_088_600_000, 1_796_091_300_000)
        );
        assert_eq!(
            (retro.place.as_str(), retro.status, retro.all_day),
            ("Room 3", "invited", false)
        );
        let shown = retro.to_json(&Words::EN);
        assert_eq!(shown["text"], "Organizer: Lin\n\n**Bring** notes");
        assert_eq!(shown["where"], "Room 3");
        assert_eq!(shown["allDay"], false);
    }

    #[test]
    fn odd_rows_are_left_out_or_given_what_they_lack() {
        let data = json!([
            {"summary": "no id", "start_time": {"datetime": "2026-12-01T09:00:00Z"}, "end_time": {"datetime": "2026-12-01T10:00:00Z"}},
            {"event_id": "no time"},
            {"event_id": "bad", "start_time": {"datetime": "tomorrow"}, "end_time": {"datetime": "2026-12-01T10:00:00Z"}},
            {"event_id": "seconds", "start_time": {"timestamp": "1796086800"}, "end_time": {"timestamp": "1796083200"},
             "location": {"address": "Main St 1"}, "self_rsvp_status": "removed", "summary": ""}
        ]);
        let got = events(&data, &Words::ZH);
        assert_eq!(got.len(), 1, "{got:?}");
        let only = &got[0];
        assert_eq!(only.title, "(无主题)");
        assert_eq!(only.start, 1_796_086_800_000);
        assert_eq!(only.end, only.start, "an end before the start: no time");
        assert_eq!(
            (only.place.as_str(), only.status),
            ("Main St 1", "declined")
        );
        assert_eq!(events(&json!({"not": "a list"}), &Words::EN), []);
    }

    #[test]
    fn a_time_backwards_too_long_or_out_of_range_is_not_asked() {
        let day = TimeDelta::days(1).num_milliseconds();
        assert!(check(0, day).is_ok());
        assert!(check(0, DAYS_MOST * day).is_ok());
        assert!(check(0, DAYS_MOST * day + 1).is_err(), "too long");
        assert!(check(day, day).is_err(), "no time");
        assert!(check(day, 0).is_err(), "backwards");
        assert!(check(i64::MIN, i64::MAX).is_err(), "no overflow lets it by");
        assert!(check(-day, 0).is_ok(), "before 1970 is a time too");
    }

    #[test]
    fn with_no_lark_cli_nothing_is_read_and_the_list_says_why() {
        let weeks = Weeks::new(
            Err("lark-cli is not on PATH".into()),
            Peer::default(),
            &Words::EN,
            Duration::from_secs(30),
            true,
        );
        weeks.read_this_week();
        assert!(
            weeks
                .kept
                .0
                .lock()
                .expect("not poisoned")
                .values()
                .all(|time| !time.reading),
            "no read marked as under way"
        );
        let day = TimeDelta::days(1).num_milliseconds();
        let why = weeks
            .list(&json!({"from": 0, "to": day}))
            .expect_err("no lark-cli");
        assert_eq!(format!("{why:#}"), "lark-cli is not on PATH");
    }

    #[test]
    fn at_most_16_times_are_kept_the_least_lately_read_go_never_one_being_read() {
        let now = Instant::now();
        let mut all = Times::new();
        for n in 0..20_i64 {
            let ago = Duration::from_secs(u64::try_from(n).expect("small"));
            all.insert(
                (n, n + 1),
                Kept {
                    read_at: now.checked_sub(ago),
                    ..Kept::default()
                },
            );
        }
        // The oldest read is under way again: it stays.
        all.get_mut(&(19, 20)).expect("there").reading = true;
        all.insert((99, 100), Kept::default());
        forget_oldest(&mut all);
        assert_eq!(all.len(), KEPT_MOST);
        let mut left: Vec<i64> = all.keys().map(|key| key.0).collect();
        left.sort_unstable();
        assert_eq!(
            left,
            [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 19],
            "never read (99) and the oldest (18 to 15) went"
        );
    }

    #[test]
    fn each_answer_in_the_protocol_s_words() {
        assert_eq!(answer(Some("accept")), "accepted");
        assert_eq!(answer(Some("tentative")), "tentative");
        assert_eq!(answer(Some("decline")), "declined");
        assert_eq!(answer(Some("needs_action")), "invited");
        assert_eq!(answer(None), "accepted", "their own event");
        assert_eq!(answer(Some("something new")), "accepted");
    }
}
