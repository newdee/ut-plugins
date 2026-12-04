//! A chart's points kept over time (UnifyTerm 0.16's `chart` view): each series keeps what is newer
//! than its span, and gives what falls in the time a chart asks for.

use std::collections::{HashMap, VecDeque};

/// The theme's colors a series may take, in UnifyTerm's own order.
pub const COLORS: [&str; 6] = ["blue", "green", "magenta", "cyan", "yellow", "red"];

/// A series' points, oldest first, kept for `span` milliseconds back from the newest.
#[derive(Debug, Clone, PartialEq)]
pub struct History {
    points: VecDeque<[f64; 2]>,
    span: i64,
}

impl History {
    /// An empty series that keeps `span` milliseconds.
    #[must_use]
    pub fn new(span: i64) -> Self {
        Self {
            points: VecDeque::new(),
            span,
        }
    }

    /// Adds a point at `time` (milliseconds); a point older than the newest is not taken (time
    /// goes one way). What is older than the span is let go.
    pub fn push(&mut self, time: i64, value: f64) {
        if self.last_time().is_some_and(|last| time <= last) || !value.is_finite() {
            return;
        }
        #[allow(clippy::cast_precision_loss)]
        self.points.push_back([time as f64, value]);
        #[allow(clippy::cast_precision_loss)]
        let oldest = (time - self.span) as f64;
        while self.points.front().is_some_and(|point| point[0] < oldest) {
            self.points.pop_front();
        }
    }

    /// The points from `from` to `to` (milliseconds, both kept; either absent: no bound).
    #[must_use]
    pub fn between(&self, from: Option<i64>, to: Option<i64>) -> Vec<[f64; 2]> {
        #[allow(clippy::cast_precision_loss)]
        let (from, to) = (
            from.map_or(f64::NEG_INFINITY, |from| from as f64),
            to.map_or(f64::INFINITY, |to| to as f64),
        );
        self.points
            .iter()
            .filter(|point| point[0] >= from && point[0] <= to)
            .copied()
            .collect()
    }

    /// The values of the last `span` milliseconds back from `now`, oldest first, the newest `most`
    /// of them at most: a table cell's line (UnifyTerm 0.26's `trend` column). Back from now, not
    /// from the newest point: a series that stopped an hour ago has no last minute.
    #[must_use]
    pub fn recent(&self, now: i64, span: i64, most: usize) -> Vec<f64> {
        let mut values: Vec<f64> = self
            .between(Some(now - span), None)
            .into_iter()
            .map(|[_, value]| value)
            .collect();
        let over = values.len().saturating_sub(most);
        values.drain(..over);
        values
    }

    /// The newest point's time.
    #[must_use]
    pub fn last_time(&self) -> Option<i64> {
        self.last_time_until(None)
    }

    /// The newest point's time, of those at `to` or before (absent: of all).
    #[must_use]
    pub fn last_time_until(&self, to: Option<i64>) -> Option<i64> {
        #[allow(clippy::cast_precision_loss)]
        let to = to.map_or(f64::INFINITY, |to| to as f64);
        #[allow(clippy::cast_possible_truncation)]
        self.points
            .iter()
            .rev()
            .find(|point| point[0] <= to)
            .map(|point| point[0] as i64)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.points.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }
}

/// What each chart has been given, series by series: a chart's read (`series/list`) gives a series'
/// points up to its newest, and then `chart/points` gives only what is newer than that (UnifyTerm
/// adds what it is told to what it has: a point told twice is drawn twice). By series, not by
/// view: several series take a point at the same moment, and one told first does not stand for the
/// others.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Told {
    /// By view read: each series' newest point's time it has.
    views: Vec<(String, HashMap<String, i64>)>,
}

impl Told {
    /// `view` was read, its answer holding `series` (each id with the time of its newest point
    /// given): a series it had not had, it now has up to that time. A series it had keeps what it
    /// was told: a second read (of one item, while the side column shows them all) gives it no
    /// point it lacks.
    pub fn read<'a>(
        &mut self,
        view: &str,
        series: impl IntoIterator<Item = (&'a str, Option<i64>)>,
    ) {
        let at = self
            .views
            .iter()
            .position(|(read, _)| read == view)
            .unwrap_or_else(|| {
                self.views.push((view.to_owned(), HashMap::new()));
                self.views.len() - 1
            });
        let had = &mut self.views[at].1;
        for (id, newest) in series {
            had.entry(id.to_owned())
                .or_insert(newest.unwrap_or(i64::MIN));
        }
    }

    /// `view` was read whole again: what it had is let go, and it has what this answer gives, up to
    /// each series' newest point given. For a chart read again each time what it shows changes (a
    /// table's chart following the row at the cursor, UnifyTerm 0.23): no point given in the
    /// answer is told again, and the rows it showed before are told no more.
    pub fn read_anew<'a>(
        &mut self,
        view: &str,
        series: impl IntoIterator<Item = (&'a str, Option<i64>)>,
    ) {
        self.views.retain(|(read, _)| read != view);
        self.read(view, series);
    }

    /// For each view read, the series of `series` (each id with its newest point's time) it has
    /// read that have points newer than it has, each with the time to tell from; from now on it
    /// has them. A series no longer given is let go. A series new since a view's read is not told:
    /// the plugin says the view changed, and it is read again.
    pub fn take(&mut self, series: &[(&str, Option<i64>)]) -> Vec<(String, Vec<(String, i64)>)> {
        let mut told = Vec::new();
        for (view, had) in &mut self.views {
            had.retain(|id, _| series.iter().any(|(given, _)| given == id));
            let mut newer = Vec::new();
            for (id, newest) in series {
                // A series it has not read is not told: UnifyTerm draws only those a read gave.
                let (Some(newest), Some(until)) = (*newest, had.get_mut(*id)) else {
                    continue;
                };
                if *until < newest {
                    newer.push(((*id).to_owned(), until.saturating_add(1)));
                    *until = newest;
                }
            }
            if !newer.is_empty() {
                told.push((view.clone(), newer));
            }
        }
        told
    }
}
/// A color for `key` that stays the same in every chart and every run (FNV-1a of the key).
#[must_use]
pub fn color_for(key: &str) -> &'static str {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    #[allow(clippy::cast_possible_truncation)]
    COLORS[(hash % COLORS.len() as u64) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_history_keeps_its_span_in_order_and_gives_a_time_s_points() {
        let mut history = History::new(10_000);
        history.push(1_000, 1.0);
        history.push(5_000, 2.0);
        history.push(4_000, 9.0);
        history.push(6_000, f64::NAN);
        assert_eq!(history.len(), 2, "back in time, or no number: not taken");
        history.push(12_000, 3.0);
        assert_eq!(
            history.between(None, None),
            [[5_000.0, 2.0], [12_000.0, 3.0]],
            "older than the span let go"
        );
        assert_eq!(history.between(Some(6_000), None), [[12_000.0, 3.0]]);
        assert_eq!(
            history.between(None, Some(5_000)),
            [[5_000.0, 2.0]],
            "both ends kept"
        );
        assert_eq!(history.last_time(), Some(12_000));
        assert!(History::new(1).is_empty());
    }

    #[test]
    fn a_trend_is_the_last_span_back_from_now_the_newest_most() {
        let mut history = History::new(1_000_000);
        assert_eq!(
            history.recent(0, 60_000, 120),
            Vec::<f64>::new(),
            "none yet"
        );
        for (time, value) in [(1_000, 1.0), (30_000, 2.0), (61_000, 3.0), (90_000, 4.0)] {
            history.push(time, value);
        }
        assert_eq!(
            history.recent(90_000, 60_000, 120),
            [2.0, 3.0, 4.0],
            "60 s back: kept"
        );
        assert_eq!(
            history.recent(90_000, 60_000, 2),
            [3.0, 4.0],
            "the newest two"
        );
        assert_eq!(
            history.recent(120_000, 60_000, 120),
            [3.0, 4.0],
            "back from now"
        );
        assert_eq!(
            history.recent(151_000, 60_000, 120),
            Vec::<f64>::new(),
            "none for a minute: none"
        );
    }
    #[test]
    fn a_chart_is_told_each_series_points_once_after_its_read() {
        let mut told = Told::default();
        assert_eq!(
            told.take(&[("a", Some(5))]),
            [],
            "no chart read: nothing told"
        );
        told.read("cpu", [("a", Some(5)), ("b", None)]);
        assert_eq!(
            told.take(&[("a", Some(5)), ("b", None)]),
            [],
            "a has up to 5 from its read; b has none"
        );
        // Two series at the same moment: each told, not one for both.
        assert_eq!(
            told.take(&[("a", Some(9)), ("b", Some(9))]),
            [(
                "cpu".to_owned(),
                vec![("a".to_owned(), 6), ("b".to_owned(), i64::MIN + 1)]
            )]
        );
        assert_eq!(
            told.take(&[("a", Some(9)), ("b", Some(9))]),
            [],
            "each point once"
        );
        told.read("cpu", [("a", Some(20)), ("c", Some(20))]);
        assert_eq!(
            told.take(&[("a", Some(21)), ("c", Some(21))]),
            [(
                "cpu".to_owned(),
                vec![("a".to_owned(), 10), ("c".to_owned(), 21)]
            )],
            "read again: a keeps what it lacked; c, new to it, has up to its read; b let go"
        );
        told.read("memory", []);
        assert_eq!(
            told.take(&[("c", Some(22)), ("d", Some(22))]),
            [("cpu".to_owned(), vec![("c".to_owned(), 22)])],
            "a series a view has not read (d; c in memory) is not told"
        );
    }
    #[test]
    fn a_chart_read_anew_has_only_what_its_answer_gave() {
        let mut told = Told::default();
        told.read("rows", [("machine", Some(5)), ("a", Some(5))]);
        // The cursor moved to b: the answer gave the machine up to 9, and b (no point yet).
        told.read_anew("rows", [("machine", Some(9)), ("b", None)]);
        let taken = told.take(&[("machine", Some(9)), ("a", Some(9)), ("b", Some(9))]);
        assert_eq!(
            taken,
            [("rows".to_owned(), vec![("b".to_owned(), i64::MIN + 1)])],
            "the machine's points given are not told again; a is no longer shown; b's all are"
        );
        // Another view read the old way keeps what it had.
        told.read("chart", [("a", Some(1))]);
        told.read_anew("rows", [("b", Some(9))]);
        assert_eq!(
            told.take(&[("a", Some(3)), ("b", Some(9))]),
            [("chart".to_owned(), vec![("a".to_owned(), 2)])]
        );
    }

    #[test]
    fn a_key_keeps_its_color() {
        assert_eq!(color_for("shop-api-1"), color_for("shop-api-1"));
        assert!(COLORS.contains(&color_for("x")));
        let spread: std::collections::HashSet<&str> =
            (0..50).map(|i| color_for(&format!("c{i}"))).collect();
        assert!(
            spread.len() >= 4,
            "the keys spread over the colors: {spread:?}"
        );
    }

    #[test]
    fn the_newest_until_a_time() {
        let mut history = History::new(100_000);
        for time in [1_000, 2_000, 3_000] {
            history.push(time, 1.0);
        }
        assert_eq!(history.last_time_until(Some(2_500)), Some(2_000));
        assert_eq!(
            history.last_time_until(Some(2_000)),
            Some(2_000),
            "at it kept"
        );
        assert_eq!(history.last_time_until(Some(500)), None);
        assert_eq!(history.last_time_until(None), Some(3_000));
    }
}
