//! A search (a connection, a target, a query, a range and a most), and the searches the window
//! keeps: the last [`LAST_MOST`] and those the person keeps, in the plugin's folder.

use serde::{Deserialize, Serialize};

/// Where the searches are kept.
pub const SEARCHES_FILE: &str = "searches.json";
/// The searches kept that the person did not keep.
pub const LAST_MOST: usize = 20;
/// The ranges a search may cover, in minutes, as the form offers them.
pub const RANGES: [u64; 5] = [15, 60, 6 * 60, 24 * 60, 7 * 24 * 60];
/// The range a search covers when not said: an hour.
pub const RANGE_DEFAULT: u64 = 60;
/// Hits a search shows when not said, and the least and most.
pub const MOST_DEFAULT: usize = 500;
pub const MOST_LEAST: usize = 50;
pub const MOST_MOST: usize = 5000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Search {
    pub connection: String,
    pub target: String,
    pub query: String,
    pub minutes: u64,
    pub most: usize,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            connection: String::new(),
            target: String::new(),
            query: String::new(),
            minutes: RANGE_DEFAULT,
            most: MOST_DEFAULT,
        }
    }
}

/// A search made, as the searches view lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    /// When, in milliseconds.
    pub at: i64,
    pub search: Search,
    /// The hits it found, and how many there were in all when the server said.
    pub hits: usize,
    pub total: Option<u64>,
    #[serde(default)]
    pub kept: bool,
}

/// The searches kept, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Searches {
    pub records: Vec<Record>,
}

impl Searches {
    /// Puts `record` first. The same search made before and not kept is dropped; past
    /// [`LAST_MOST`] not kept, the oldest go.
    pub fn add(&mut self, record: Record) {
        self.records
            .retain(|one| one.kept || one.search != record.search);
        self.records.insert(0, record);
        self.trim();
    }

    /// Past [`LAST_MOST`] not kept, the oldest go.
    fn trim(&mut self) {
        let mut unkept = 0;
        self.records.retain(|one| {
            if one.kept {
                return true;
            }
            unkept += 1;
            unkept <= LAST_MOST
        });
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Record> {
        self.records.iter().find(|one| one.id == id)
    }

    /// Keeps it, or lets it go; whether it is kept now.
    pub fn toggle(&mut self, id: &str) -> Option<bool> {
        let record = self.records.iter_mut().find(|one| one.id == id)?;
        record.kept = !record.kept;
        Some(record.kept)
    }

    pub fn forget(&mut self, id: &str) -> bool {
        let before = self.records.len();
        self.records.retain(|one| one.id != id);
        self.records.len() < before
    }

    /// As read from the file, within the bounds `add` keeps (a file edited by hand): each
    /// search's most within [`MOST_LEAST`] and [`MOST_MOST`] (the live view and `r` run it
    /// again), and [`LAST_MOST`] not kept.
    #[must_use]
    pub fn bounded(mut self) -> Self {
        for record in &mut self.records {
            record.search.most = record.search.most.clamp(MOST_LEAST, MOST_MOST);
        }
        self.trim();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(n: usize, query: &str) -> Record {
        Record {
            id: n.to_string(),
            at: i64::try_from(n).unwrap_or_default(),
            search: Search {
                query: query.into(),
                ..Search::default()
            },
            hits: 0,
            total: None,
            kept: false,
        }
    }

    #[test]
    fn a_kept_search_s_most_is_bounded_when_read() {
        let mut searches = Searches::default();
        for (n, most) in [(0, 0), (1, 1_000_000), (2, 700)] {
            let mut one = record(n, "q");
            one.search.most = most;
            searches.records.push(one);
        }
        let most: Vec<usize> = searches
            .bounded()
            .records
            .iter()
            .map(|one| one.search.most)
            .collect();
        assert_eq!(most, [MOST_LEAST, MOST_MOST, 700]);
    }

    #[test]
    fn a_file_with_too_many_searches_is_bounded_when_read() {
        let mut searches = Searches::default();
        for n in 0..40 {
            let mut one = record(n, &format!("q{n}"));
            one.kept = n % 10 == 9;
            searches.records.push(one);
        }
        let read = searches.bounded();
        let kept = read.records.iter().filter(|one| one.kept).count();
        assert_eq!((kept, read.records.len()), (4, 4 + LAST_MOST));
        assert_eq!(read.records[0].id, "0", "newest first, as written");
        assert!(read.get("39").is_some(), "a kept one stays");
        assert!(read.get("38").is_none(), "the oldest not kept go");
    }

    #[test]
    fn the_last_twenty_stay_and_kept_ones_are_never_dropped() {
        let mut searches = Searches::default();
        searches.add(record(0, "kept one"));
        assert_eq!(searches.toggle("0"), Some(true));
        for n in 1..=30 {
            searches.add(record(n, &format!("q{n}")));
        }
        assert_eq!(searches.records.len(), LAST_MOST + 1);
        assert_eq!(searches.records[0].id, "30");
        assert!(searches.get("0").is_some_and(|one| one.kept), "kept");
        assert!(searches.get("10").is_none(), "the oldest went");
        searches.add(record(31, "q30"));
        assert_eq!(
            searches
                .records
                .iter()
                .filter(|one| one.search.query == "q30")
                .count(),
            1,
            "the same search again is one"
        );
        searches.add(record(32, "kept one"));
        assert_eq!(
            searches
                .records
                .iter()
                .filter(|one| one.search.query == "kept one")
                .count(),
            2,
            "a kept search stays beside the same made again"
        );
        assert!(searches.forget("32") && !searches.forget("32"));
        assert_eq!(searches.toggle("0"), Some(false));
        assert_eq!(searches.toggle("missing"), None);
    }
}
