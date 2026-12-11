//! What a read of a key holds, and what the window says of it: the periods (Google's days), the
//! changes against the period before, and which filter keeps what.

use std::collections::HashMap;

use chrono::{Days, NaiveDate};

use crate::google::{Numbers, Row, Site, Sitemap};

/// A change of clicks past this share is rising or falling.
pub const CHANGE_MARK: f64 = 0.2;
/// The positions "near the top": a push would put them on page one.
pub const NEAR_TOP: (f64, f64) = (8.0, 20.0);

/// Today where Search Console counts its days (Pacific Time).
pub fn google_today() -> NaiveDate {
    chrono::Utc::now()
        .with_timezone(&chrono_tz::America::Los_Angeles)
        .date_naive()
}

/// A run of days, both ends in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub start: NaiveDate,
    pub end: NaiveDate,
}

impl Period {
    /// The `days` ending `today`, and as many before them.
    pub fn of(today: NaiveDate, days: u64) -> (Self, Self) {
        let days = days.max(1);
        let start = today.checked_sub_days(Days::new(days - 1)).unwrap_or(today);
        let before_end = start.pred_opt().unwrap_or(start);
        let before_start = before_end
            .checked_sub_days(Days::new(days - 1))
            .unwrap_or(before_end);
        (
            Self { start, end: today },
            Self {
                start: before_start,
                end: before_end,
            },
        )
    }

    pub fn text(self) -> String {
        format!("{} – {}", self.start, self.end)
    }
}

/// Something ranked (a search, a page, a country): its numbers now and in the period before.
#[derive(Debug, Clone, PartialEq)]
pub struct Ranked {
    pub key: String,
    pub now: Numbers,
    pub before: Option<Numbers>,
}

/// `now` (in the order Google gave, most clicks first) with the numbers of `before` beside.
pub fn ranked(now: &[Row], before: &[Row]) -> Vec<Ranked> {
    let before: HashMap<&str, Numbers> = before
        .iter()
        .filter_map(|row| Some((row.keys.first()?.as_str(), row.numbers)))
        .collect();
    now.iter()
        .filter_map(|row| {
            let key = row.keys.first()?;
            Some(Ranked {
                key: key.clone(),
                now: row.numbers,
                before: before.get(key.as_str()).copied(),
            })
        })
        .collect()
}

/// How the clicks went: a share of the period before's (none when it had none).
pub fn change(now: f64, before: f64) -> Option<f64> {
    (before > 0.0).then(|| (now - before) / before)
}

/// Which way something went, as the filters ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Rising,
    Falling,
    Flat,
    New,
}

impl Ranked {
    pub fn way(&self) -> Way {
        let Some(before) = self.before else {
            return Way::New;
        };
        match change(self.now.clicks, before.clicks) {
            Some(change) if change > CHANGE_MARK => Way::Rising,
            Some(change) if change < -CHANGE_MARK => Way::Falling,
            None if self.now.clicks > 0.0 => Way::Rising,
            _ => Way::Flat,
        }
    }

    pub fn near_top(&self) -> bool {
        (NEAR_TOP.0..=NEAR_TOP.1).contains(&self.now.position)
    }

    /// Whether the filter at `at` keeps it: all, rising, falling, new, near the top.
    pub fn kept_by(&self, at: usize) -> bool {
        match at {
            0 => true,
            1 => self.way() == Way::Rising,
            2 => self.way() == Way::Falling,
            3 => self.way() == Way::New,
            _ => self.near_top(),
        }
    }
}

/// What a read of one property found.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Property {
    pub site: Site,
    pub now: Numbers,
    pub before: Numbers,
    /// Each day of both periods, the days before first.
    pub days: Vec<(NaiveDate, Numbers)>,
    pub queries: Vec<Ranked>,
    pub pages: Vec<Ranked>,
    pub countries: Vec<Ranked>,
    pub devices: Vec<Ranked>,
    pub sitemaps: Vec<Sitemap>,
    /// Why some of it could not be read (Google's words), the rest kept.
    pub error: Option<String>,
}

impl Property {
    pub fn change(&self) -> Option<f64> {
        change(self.now.clicks, self.before.clicks)
    }

    pub fn falling(&self) -> bool {
        self.change().is_some_and(|change| change < -CHANGE_MARK)
    }

    pub fn sitemap_errors(&self) -> u64 {
        self.sitemaps.iter().map(|one| one.errors).sum()
    }
}

/// What a read of one key found.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KeyRead {
    /// When it was read, milliseconds since 1970.
    pub at: i64,
    pub now: Option<Period>,
    pub before: Option<Period>,
    pub properties: Vec<Property>,
    /// How many properties Google lists for the key: more than are read when cut.
    pub listed: usize,
    /// Why the key could not be read at all.
    pub error: Option<String>,
}

/// A change as a tag's words and color: `+12%` green, `-30%` red; `new` when there was none.
pub fn change_tag(change: Option<f64>, new: &str) -> (String, Option<&'static str>) {
    match change {
        None => (new.to_owned(), Some("blue")),
        Some(change) => {
            #[allow(clippy::cast_possible_truncation)]
            let percent = (change * 100.0).round() as i64;
            let color = match percent {
                0 => None,
                1.. => Some("green"),
                _ => Some("red"),
            };
            let sign = if percent > 0 { "+" } else { "" };
            (format!("{sign}{percent}%"), color)
        }
    }
}

/// A position's change as a tag: lower is better, so going down is green.
pub fn position_tag(now: f64, before: Option<f64>) -> Option<(String, Option<&'static str>)> {
    let before = before.filter(|before| *before > 0.0)?;
    let moved = ((now - before) * 10.0).round() / 10.0;
    let color = if moved < 0.0 {
        Some("green")
    } else if moved > 0.0 {
        Some("red")
    } else {
        None
    };
    let sign = if moved > 0.0 { "+" } else { "" };
    Some((format!("{sign}{moved:.1}"), color))
}

/// A number rounded to one decimal, as positions are shown.
pub fn tenths(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    fn numbers(clicks: f64, position: f64) -> Numbers {
        Numbers {
            clicks,
            impressions: clicks * 10.0,
            ctr: 0.1,
            position,
        }
    }

    #[test]
    fn a_period_and_the_one_before_are_as_long_and_touch() {
        let (now, before) = Period::of(date("2026-12-11"), 28);
        assert_eq!(
            (now.start, now.end),
            (date("2026-11-14"), date("2026-12-11"))
        );
        assert_eq!(
            (before.start, before.end),
            (date("2026-10-17"), date("2026-11-13"))
        );
        let (now, before) = Period::of(date("2026-03-01"), 1);
        assert_eq!(
            (now.start, before.start, before.end),
            (date("2026-03-01"), date("2026-02-28"), date("2026-02-28"))
        );
    }

    #[test]
    fn rising_falling_new_and_near_the_top() {
        let one = |now: f64, before: Option<f64>, position: f64| Ranked {
            key: "made up".to_owned(),
            now: numbers(now, position),
            before: before.map(|clicks| numbers(clicks, position)),
        };
        assert_eq!(one(13.0, Some(10.0), 3.0).way(), Way::Rising);
        assert_eq!(one(12.0, Some(10.0), 3.0).way(), Way::Flat);
        assert_eq!(one(7.0, Some(10.0), 3.0).way(), Way::Falling);
        assert_eq!(one(3.0, Some(0.0), 3.0).way(), Way::Rising);
        assert_eq!(one(0.0, Some(0.0), 3.0).way(), Way::Flat);
        assert_eq!(one(3.0, None, 3.0).way(), Way::New);
        assert!(one(1.0, None, 8.0).near_top());
        assert!(one(1.0, None, 20.0).near_top());
        assert!(!one(1.0, None, 7.9).near_top());
        assert!(!one(1.0, None, 20.1).near_top());
    }

    #[test]
    fn changes_are_tagged_as_people_read_them() {
        assert_eq!(
            change_tag(Some(0.124), "new"),
            ("+12%".to_owned(), Some("green"))
        );
        assert_eq!(
            change_tag(Some(-0.3), "new"),
            ("-30%".to_owned(), Some("red"))
        );
        assert_eq!(change_tag(Some(0.001), "new"), ("0%".to_owned(), None));
        assert_eq!(change_tag(None, "new"), ("new".to_owned(), Some("blue")));
        assert_eq!(
            position_tag(5.0, Some(7.26)),
            Some(("-2.3".to_owned(), Some("green")))
        );
        assert_eq!(
            position_tag(9.0, Some(7.0)),
            Some(("+2.0".to_owned(), Some("red")))
        );
        assert_eq!(position_tag(9.0, None), None);
    }

    #[test]
    fn ranked_keeps_google_s_order_and_finds_the_period_before() {
        let row = |key: &str, clicks: f64| Row {
            keys: vec![key.to_owned()],
            numbers: numbers(clicks, 4.0),
        };
        let all = ranked(
            &[row("b", 9.0), row("a", 5.0)],
            &[row("a", 2.0), row("c", 1.0)],
        );
        let keys: Vec<(&str, bool)> = all
            .iter()
            .map(|one| (one.key.as_str(), one.before.is_some()))
            .collect();
        assert_eq!(keys, [("b", false), ("a", true)]);
    }
}
