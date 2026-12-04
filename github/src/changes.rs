//! Pull requests' changes (UnifyTerm 0.25): `gh pr diff` takes longer than the rest of a thread
//! (3.8 to 9.0 s in 5 reads here, `gh pr view` 2.7 to 4.1), so a thread does not wait for it. The changes are read in the
//! background, kept by the pull request and its head commit, and each thread waiting for them is
//! told changed (`view/changed` with its item: UnifyTerm reads it again, its cursor kept).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ut_plugin_kit::rpc::Peer;

use crate::gh::{Gh, Target};

/// The reads kept: the pull requests opened last.
const KEPT_MOST: usize = 16;
/// How long a read may take: no one waits on it.
const READ_WITHIN: Duration = Duration::from_secs(30);

/// A pull request's changes, as a thread shows them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Now {
    /// Being read; the thread is told when they are in.
    Reading,
    /// The diff gh printed.
    Read(String),
    /// Why they could not be read (said once: the next time they are read again).
    Failed(String),
}

/// The changes read and being read, shared with the reads in the background.
#[derive(Debug, Clone, Default)]
pub struct Changes {
    inner: Arc<Mutex<Inner>>,
}

/// A thread waiting for changes: its view and item.
type Waiter = (String, String);

#[derive(Debug, Default)]
struct Inner {
    /// Read, the newest last: the pull request (`owner/repo#n`), its head commit, what gh said.
    read: Vec<(String, String, Now)>,
    /// Being read: the pull request, its head commit, the threads (view, item) waiting.
    reading: Vec<(String, String, Vec<Waiter>)>,
}

impl Changes {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The changes of `target` at its `head` commit, as the thread `item` of `view` shows them
    /// now: read before, or being read (begun now if not yet), that thread told when they are in.
    pub fn of(
        &self,
        gh: &Gh,
        peer: &Peer,
        target: &Target,
        head: &str,
        view: &str,
        item: &str,
    ) -> Now {
        let pr = target.id();
        let waiter = (view.to_owned(), item.to_owned());
        if let Some(now) = self.asked(&pr, head, waiter) {
            return now;
        }
        let (changes, gh, peer, target, head) = (
            self.clone(),
            gh.clone(),
            peer.clone(),
            target.clone(),
            head.to_owned(),
        );
        std::thread::spawn(move || {
            let now = match gh.diff(&target, READ_WITHIN) {
                Ok(diff) => Now::Read(diff),
                Err(why) => Now::Failed(format!("{why:#}")),
            };
            for (view, item) in changes.read(&pr, &head, now) {
                peer.changed(&view, Some(&[item]));
            }
        });
        Now::Reading
    }

    /// What is known of `pr` at `head`, for `waiter`: read before (a failure said once: let go),
    /// being read (`waiter` told when it is in, once), or nothing yet (`None`: `waiter` is the first
    /// to wait, and the read is to begin).
    fn asked(&self, pr: &str, head: &str, waiter: Waiter) -> Option<Now> {
        let mut inner = self.inner();
        if let Some(at) = inner
            .read
            .iter()
            .position(|(read, at, _)| read == pr && at == head)
        {
            // A failure is said once; a diff stays, the newest last.
            let (read, at, now) = inner.read.remove(at);
            if !matches!(now, Now::Failed(_)) {
                inner.read.push((read, at, now.clone()));
            }
            return Some(now);
        }
        if let Some((_, _, waiting)) = inner
            .reading
            .iter_mut()
            .find(|(reading, at, _)| reading == pr && at == head)
        {
            if !waiting.contains(&waiter) {
                waiting.push(waiter);
            }
            return Some(Now::Reading);
        }
        inner
            .reading
            .push((pr.to_owned(), head.to_owned(), vec![waiter]));
        None
    }

    /// Keeps what was read of `pr` at `head`: the threads waiting for it.
    fn read(&self, pr: &str, head: &str, now: Now) -> Vec<Waiter> {
        let mut inner = self.inner();
        let waiting = inner
            .reading
            .iter()
            .position(|(reading, at, _)| reading == pr && at == head)
            .map(|at| inner.reading.remove(at).2)
            .unwrap_or_default();
        inner
            .read
            // Its older commits' too: its head has moved on, and they are not asked again.
            .retain(|(read, _, _)| read != pr);
        inner.read.push((pr.to_owned(), head.to_owned(), now));
        let over = inner.read.len().saturating_sub(KEPT_MOST);
        inner.read.drain(..over);
        waiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_is_kept_by_its_commit_a_failure_said_once_the_oldest_let_go() {
        let changes = Changes::default();
        changes.inner().reading.push((
            "o/r#1".into(),
            "a".into(),
            vec![("prs".into(), "o/r#1".into()), ("inbox".into(), "7".into())],
        ));
        assert_eq!(
            changes.read("o/r#1", "a", Now::Read("diff".into())),
            [
                ("prs".to_owned(), "o/r#1".to_owned()),
                ("inbox".to_owned(), "7".to_owned())
            ],
            "both threads told"
        );
        assert_eq!(changes.inner().reading.len(), 0);
        assert_eq!(
            changes.read("o/r#2", "b", Now::Failed("406".into())),
            Vec::new()
        );
        let kept = |changes: &Changes| {
            changes
                .inner()
                .read
                .iter()
                .map(|(pr, at, _)| format!("{pr}@{at}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(kept(&changes), ["o/r#1@a", "o/r#2@b"]);
        for n in 0..KEPT_MOST {
            changes.read(&format!("o/r#{}", n + 10), "c", Now::Read(String::new()));
        }
        assert_eq!(kept(&changes).len(), KEPT_MOST);
        assert_eq!(
            kept(&changes)[0],
            "o/r#10@c",
            "the oldest two (#1, #2) let go"
        );
    }

    #[test]
    fn each_thread_waits_once_and_a_failure_is_said_once() {
        let changes = Changes::default();
        let thread = |view: &str, item: &str| (view.to_owned(), item.to_owned());
        assert_eq!(
            changes.asked("o/r#1", "a", thread("inbox", "7")),
            None,
            "the first: begin"
        );
        assert_eq!(
            changes.asked("o/r#1", "a", thread("inbox", "7")),
            Some(Now::Reading)
        );
        assert_eq!(
            changes.asked("o/r#1", "a", thread("prs", "o/r#1")),
            Some(Now::Reading)
        );
        assert_eq!(
            changes.asked("o/r#1", "b", thread("prs", "o/r#1")),
            None,
            "another commit: begin"
        );
        assert_eq!(
            changes.read("o/r#1", "a", Now::Failed("406".into())),
            [thread("inbox", "7"), thread("prs", "o/r#1")],
            "each told once"
        );
        assert_eq!(
            changes.asked("o/r#1", "a", thread("inbox", "7")),
            Some(Now::Failed("406".into()))
        );
        assert_eq!(
            changes.asked("o/r#1", "a", thread("inbox", "7")),
            None,
            "said: asked again"
        );
        changes.read("o/r#1", "b", Now::Read("diff".into()));
        changes.read("o/r#2", "a", Now::Read("other".into()));
        changes.read("o/r#1", "c", Now::Read("newer".into()));
        assert_eq!(
            changes
                .inner()
                .read
                .iter()
                .map(|(pr, at, _)| format!("{pr}@{at}"))
                .collect::<Vec<_>>(),
            ["o/r#2@a", "o/r#1@c"],
            "a pull request's older commit let go"
        );
        changes.read("o/r#1", "b", Now::Read("diff".into()));
        for _ in 0..2 {
            assert_eq!(
                changes.asked("o/r#1", "b", thread("prs", "o/r#1")),
                Some(Now::Read("diff".into())),
                "kept"
            );
        }
    }
}
