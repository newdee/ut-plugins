//! What the plugin knows of the person's chats, and the answers UnifyTerm is given from it.
//!
//! A chat is unread when its newest message is someone else's, Feishu does not say it was read,
//! and the person has not opened the chat in UnifyTerm since it came (Feishu has no call to mark
//! a chat read, so opening it here is kept here, in `seen`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ut_plugin_kit::kept::Kept as KeptFile;

use crate::lark::{Chat, Msg};
use crate::words::Words;

/// The most characters of a message shown in a list row or a notice.
const EXCERPT_MOST: usize = 140;

/// The filters of the chats view, by their place in [`Words::filters`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Unread,
    Groups,
    Direct,
}

impl Filter {
    const ALL: [Self; 4] = [Self::All, Self::Unread, Self::Groups, Self::Direct];

    /// The filter UnifyTerm names (one of the view's, in either language); none or unknown: all.
    pub fn named(name: Option<&str>) -> Self {
        let Some(name) = name else { return Self::All };
        [Words::ZH, Words::EN]
            .iter()
            .find_map(|words| words.filters.iter().position(|filter| *filter == name))
            .map_or(Self::All, |at| Self::ALL[at])
    }
}

/// What is kept between runs: up to where the person has read each chat here, and who the person
/// is (so the run for agents' tools knows without asking lark-cli). The window's run and the web
/// page's both write it, each change merged into the newest file (a chat read on either side is
/// read on both).
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq, Eq)]
pub struct Kept {
    #[serde(default)]
    pub seen: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub me: Option<String>,
}

impl Kept {
    pub fn load(path: &Path) -> Self {
        ut_plugin_kit::state::load(path)
    }
}
/// Something new that came: told at the window's foot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrival {
    pub chat: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Default)]
pub struct Inbox {
    /// The person's open_id, once lark-cli has said it.
    pub me: Option<String>,
    /// The chats, in the order Feishu gives them (most recently active first).
    pub chats: Vec<Chat>,
    /// Each chat's newest message.
    pub latest: HashMap<String, Msg>,
    /// What Feishu says of messages: read or not.
    pub read: HashMap<String, bool>,
    pub kept: Kept,
    /// Where `kept` is written, shared with the other runs; none: not written.
    pub kept_file: Option<KeptFile<Kept>>,
    /// The chats loaded at least once (their newest message known, or known to have none).
    pub loaded: HashSet<String>,
}

impl Inbox {
    pub fn mine(&self, msg: &Msg) -> bool {
        self.me.as_deref().is_some_and(|me| me == msg.author_id)
    }

    pub fn chat(&self, id: &str) -> Option<&Chat> {
        self.chats.iter().find(|chat| chat.id == id)
    }

    pub fn unread(&self, chat: &str) -> bool {
        let Some(latest) = self.latest.get(chat) else {
            return false;
        };
        !self.mine(latest)
            && self.read.get(&latest.id) != Some(&true)
            && self
                .kept
                .seen
                .get(chat)
                .is_none_or(|seen| *seen < latest.position)
    }

    pub fn unread_count(&self) -> u32 {
        let count = self
            .chats
            .iter()
            .filter(|chat| self.unread(&chat.id))
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// Takes in messages (any chats, any order): each chat's newest is kept. What is newer than a
    /// chat's newest known before, and someone else's, is an arrival; a chat seen for the first
    /// time brings none (its history is not news).
    pub fn absorb(&mut self, msgs: Vec<Msg>) -> Vec<Arrival> {
        let mut arrivals = Vec::new();
        let mut newest: HashMap<String, Msg> = HashMap::new();
        for msg in msgs {
            if self.chat(&msg.chat).is_none() {
                continue;
            }
            match newest.get(&msg.chat) {
                Some(have) if have.position >= msg.position => {}
                _ => {
                    newest.insert(msg.chat.clone(), msg);
                }
            }
        }
        for (chat, msg) in newest {
            let known = self.loaded.contains(&chat);
            let before = self.latest.get(&chat).map(|have| have.position);
            if before.is_some_and(|position| position >= msg.position) {
                continue;
            }
            if known && !self.mine(&msg) {
                arrivals.push(self.arrival(&msg));
            }
            self.loaded.insert(chat.clone());
            self.latest.insert(chat, msg);
        }
        arrivals.sort_by(|a, b| a.chat.cmp(&b.chat));
        arrivals
    }

    /// A chat whose newest message was looked for: known from now on, even with none.
    pub fn loaded(&mut self, chat: &str) {
        self.loaded.insert(chat.to_owned());
    }

    fn arrival(&self, msg: &Msg) -> Arrival {
        let chat = self.chat(&msg.chat);
        let title = chat.map_or_else(|| msg.author.clone(), |chat| chat.name.clone());
        let group = chat.is_some_and(|chat| chat.group);
        let body = if group {
            format!("{}: {}", msg.author, excerpt(&msg.text))
        } else {
            excerpt(&msg.text)
        };
        Arrival {
            chat: msg.chat.clone(),
            title,
            body,
        }
    }

    /// The person read `chat` up to `position` here; whether that changed anything.
    pub fn seen(&mut self, chat: &str, position: u64) -> bool {
        let before = self.kept.seen.get(chat).copied();
        if before.is_some_and(|seen| seen >= position) {
            return false;
        }
        self.kept.seen.insert(chat.to_owned(), position);
        self.save();
        true
    }

    /// lark-cli said who the person is: known, and kept for the run for agents' tools.
    pub fn learned_me(&mut self, me: String) {
        if self.kept.me.as_deref() != Some(me.as_str()) {
            self.kept.me = Some(me.clone());
            self.save();
        }
        self.me = Some(me);
    }

    /// Writes what is kept, merged into the newest file: each chat read up to the furthest
    /// either run read it; then holds the merged marks.
    fn save(&mut self) {
        let Some(file) = &self.kept_file else { return };
        let mine = self.kept.clone();
        match file.change(|newest| {
            for (chat, position) in &mine.seen {
                let seen = newest.seen.entry(chat.clone()).or_default();
                *seen = (*seen).max(*position);
            }
            if mine.me.is_some() {
                newest.me.clone_from(&mine.me);
            }
            newest.clone()
        }) {
            Ok(merged) => self.kept = merged,
            Err(error) => eprintln!("feishu: {error:#}"),
        }
    }

    /// The marks as the newest file has them: a chat another run read is read here too (the
    /// file has every run's marks, this one's included).
    pub fn reload_kept(&mut self) {
        if let Some(file) = &self.kept_file {
            self.kept = file.get();
        }
    }

    /// The newest messages of others Feishu has not said are read: the ones to ask about.
    pub fn unknown_read(&self) -> Vec<String> {
        self.latest
            .values()
            .filter(|msg| !self.mine(msg) && self.read.get(&msg.id) != Some(&true))
            .map(|msg| msg.id.clone())
            .collect()
    }

    /// The rows of the chats view: newest first, as filtered and searched.
    pub fn items(&self, filter: Filter, query: Option<&str>, words: &Words) -> Vec<Value> {
        let query = query
            .map(str::trim)
            .filter(|query| !query.is_empty())
            .map(str::to_lowercase);
        let mut rows: Vec<(usize, &Chat)> = self
            .chats
            .iter()
            .enumerate()
            .filter(|(_, chat)| match filter {
                Filter::All => true,
                Filter::Unread => self.unread(&chat.id),
                Filter::Groups => chat.group,
                Filter::Direct => !chat.group,
            })
            .filter(|(_, chat)| {
                query.as_ref().is_none_or(|query| {
                    chat.name.to_lowercase().contains(query)
                        || self
                            .latest
                            .get(&chat.id)
                            .is_some_and(|msg| msg.text.to_lowercase().contains(query))
                })
            })
            .collect();
        // Newest message first; Feishu's order where there is none, or for the same time.
        rows.sort_by_key(|(at, chat)| {
            (
                std::cmp::Reverse(self.latest.get(&chat.id).map_or(0, |msg| msg.time)),
                *at,
            )
        });
        rows.into_iter()
            .map(|(_, chat)| self.item(chat, words))
            .collect()
    }

    fn item(&self, chat: &Chat, words: &Words) -> Value {
        let latest = self.latest.get(&chat.id);
        let subtitle = latest.map_or_else(String::new, |msg| {
            let text = excerpt(&msg.text);
            if self.mine(msg) {
                format!("{}: {text}", words.me)
            } else if chat.group {
                format!("{}: {text}", msg.author)
            } else {
                text
            }
        });
        let mut tags = Vec::new();
        if chat.external {
            tags.push(json!({"text": words.external, "color": "yellow"}));
        }
        if chat.bot {
            tags.push(json!({"text": words.bot, "color": "cyan"}));
        }
        let waiting = latest.map(|msg| if self.mine(msg) { "them" } else { "you" });
        json!({
            "id": chat.id,
            "title": chat.name,
            "subtitle": subtitle,
            "time": latest.map_or(0, |msg| msg.time),
            "unread": self.unread(&chat.id),
            "tags": tags,
            "waiting": waiting,
        })
    }

    /// A chat's messages, oldest first, as UnifyTerm's `thread/get` gives them. `rich` (UnifyTerm
    /// 0.24): a rich-text message as Markdown, its images written `image`.
    pub fn thread(&self, chat: &str, msgs: &[Msg], rich: bool, image: &str) -> Value {
        let title = self.chat(chat).map_or(chat, |chat| chat.name.as_str());
        let mut people: Vec<&str> = Vec::new();
        let messages: Vec<Value> = msgs
            .iter()
            .map(|msg| {
                let mine = self.mine(msg);
                if !mine && !people.contains(&msg.author.as_str()) {
                    people.push(&msg.author);
                }
                let mut shown = json!({"id": msg.id, "author": msg.author, "mine": mine, "time": msg.time,
                                       "text": msg.text});
                if let (true, Some(markdown)) = (rich, &msg.markdown) {
                    shown["text"] = json!(crate::lark::post_markdown(markdown, image));
                    shown["format"] = json!("markdown");
                }
                shown
            })
            .collect();
        json!({"id": chat, "title": title, "people": people, "messages": messages})
    }
}

/// The first line of a text, at most [`EXCERPT_MOST`] characters.
pub fn excerpt(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let mut kept: String = line.chars().take(EXCERPT_MOST).collect();
    if kept.len() < line.len() {
        kept.push('…');
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, group: bool) -> Chat {
        Chat {
            id: id.into(),
            name: format!("name {id}"),
            group,
            external: false,
            bot: false,
        }
    }

    fn msg(chat: &str, position: u64, author: &str, time: i64) -> Msg {
        Msg {
            id: format!("om_{chat}_{position}"),
            chat: chat.into(),
            position,
            author: author.into(),
            author_id: format!("ou_{author}"),
            time,
            text: format!("text {position}"),
            markdown: None,
        }
    }

    fn inbox() -> Inbox {
        Inbox {
            me: Some("ou_me".into()),
            chats: vec![chat("oc_a", false), chat("oc_b", true), chat("oc_c", false)],
            ..Inbox::default()
        }
    }

    #[test]
    fn a_chat_seen_first_brings_no_news_and_what_comes_after_does() {
        let mut inbox = inbox();
        let first = inbox.absorb(vec![
            msg("oc_a", 1, "lin", 10),
            msg("oc_b", 5, "ops", 20),
            msg("oc_a", 2, "lin", 11),
        ]);
        assert!(first.is_empty(), "history is not news: {first:?}");
        assert_eq!(
            inbox.latest["oc_a"].position, 2,
            "the newest of the chat is kept, whatever the order"
        );
        let next = inbox.absorb(vec![
            msg("oc_b", 6, "ops", 30),
            msg("oc_a", 2, "lin", 11),
            msg("oc_a", 3, "me", 40),
        ]);
        assert_eq!(
            next.len(),
            1,
            "an old one again is not news, nor the person's own: {next:?}"
        );
        assert_eq!(
            (next[0].title.as_str(), next[0].body.as_str()),
            ("name oc_b", "ops: text 6"),
            "a group says who"
        );
        assert!(
            inbox.absorb(vec![msg("oc_x", 9, "lin", 50)]).is_empty(),
            "a chat not in the list is passed over"
        );
        assert!(!inbox.latest.contains_key("oc_x"));
    }

    #[test]
    fn a_chat_loaded_with_no_messages_still_brings_news_after() {
        let mut inbox = inbox();
        inbox.loaded("oc_c");
        let arrivals = inbox.absorb(vec![msg("oc_c", 1, "alex", 10)]);
        assert_eq!(
            arrivals.len(),
            1,
            "the first message of a chat known to be empty is news"
        );
        assert_eq!(arrivals[0].body, "text 1", "one to one: just the words");
    }

    #[test]
    fn unread_is_someone_else_s_newest_not_read_in_feishu_nor_opened_here() {
        let mut inbox = inbox();
        inbox.absorb(vec![
            msg("oc_a", 1, "lin", 10),
            msg("oc_b", 5, "me", 20),
            msg("oc_c", 7, "alex", 30),
        ]);
        assert_eq!(
            (
                inbox.unread("oc_a"),
                inbox.unread("oc_b"),
                inbox.unread("oc_c")
            ),
            (true, false, true)
        );
        assert_eq!(inbox.unread_count(), 2);
        let mut asked = inbox.unknown_read();
        asked.sort();
        assert_eq!(
            asked,
            ["om_oc_a_1", "om_oc_c_7"],
            "the person's own is not asked about"
        );
        inbox.read.insert("om_oc_a_1".into(), true);
        assert!(!inbox.unread("oc_a"), "read in Feishu");
        assert!(
            inbox.seen("oc_c", 7) && !inbox.seen("oc_c", 6),
            "seen moves forward only"
        );
        assert!(!inbox.unread("oc_c"), "opened here");
        inbox.absorb(vec![msg("oc_c", 8, "alex", 40)]);
        assert!(inbox.unread("oc_c"), "a newer message is unread again");
        assert_eq!(inbox.unread_count(), 1);
    }

    #[test]
    fn with_no_open_id_nothing_is_the_person_s_own() {
        let mut inbox = Inbox {
            me: None,
            ..inbox()
        };
        inbox.absorb(vec![msg("oc_a", 1, "me", 10)]);
        assert!(inbox.unread("oc_a"));
    }

    #[test]
    fn rows_are_newest_first_filtered_and_searched() {
        let mut inbox = inbox();
        inbox.absorb(vec![msg("oc_a", 1, "lin", 10), msg("oc_b", 5, "ops", 30)]);
        let ids = |rows: Vec<Value>| -> Vec<String> {
            rows.iter()
                .map(|row| row["id"].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        assert_eq!(
            ids(inbox.items(Filter::All, None, &Words::EN)),
            ["oc_b", "oc_a", "oc_c"],
            "no message: last"
        );
        assert_eq!(ids(inbox.items(Filter::Groups, None, &Words::EN)), ["oc_b"]);
        assert_eq!(
            ids(inbox.items(Filter::Direct, None, &Words::EN)),
            ["oc_a", "oc_c"]
        );
        assert_eq!(
            ids(inbox.items(Filter::Unread, None, &Words::EN)),
            ["oc_b", "oc_a"]
        );
        assert_eq!(
            ids(inbox.items(Filter::All, Some("TEXT 5"), &Words::EN)),
            ["oc_b"],
            "in the newest message"
        );
        assert_eq!(
            ids(inbox.items(Filter::All, Some("name oc_c"), &Words::EN)),
            ["oc_c"],
            "in the name"
        );
        assert_eq!(
            ids(inbox.items(Filter::All, Some("  "), &Words::EN)).len(),
            3,
            "a blank search is none"
        );
        let row = &inbox.items(Filter::All, None, &Words::EN)[0];
        assert_eq!(
            (row["subtitle"].as_str(), row["waiting"].as_str()),
            (Some("ops: text 5"), Some("you"))
        );
        let empty = &inbox.items(Filter::All, Some("oc_c"), &Words::EN)[0];
        assert!(empty["waiting"].is_null() && empty["time"] == 0);
    }

    #[test]
    fn a_filter_is_named_in_either_language() {
        assert_eq!(Filter::named(Some("Unread")), Filter::Unread);
        assert_eq!(Filter::named(Some("未读")), Filter::Unread);
        assert_eq!(Filter::named(Some("单聊")), Filter::Direct);
        assert_eq!(Filter::named(Some("something")), Filter::All);
        assert_eq!(Filter::named(None), Filter::All);
    }

    #[test]
    fn a_thread_names_the_others_and_marks_the_person_s_own() {
        let inbox = inbox();
        let post = Msg {
            markdown: Some("**plan** for @Lin(ou_lin): ![Image](img_v3_1)".into()),
            ..msg("oc_b", 3, "ops", 30)
        };
        let msgs = [msg("oc_b", 1, "ops", 10), msg("oc_b", 2, "me", 20), post];
        let thread = inbox.thread("oc_b", &msgs, false, "[图片]");
        assert_eq!(thread["title"], "name oc_b");
        assert_eq!(thread["people"], json!(["ops"]));
        assert_eq!(thread["messages"][1]["mine"], true);
        assert_eq!(thread["messages"].as_array().map(Vec::len), Some(3));
        assert!(
            thread["messages"][2].get("format").is_none(),
            "before 0.24: its text, no format"
        );
        assert_eq!(thread["messages"][2]["text"], "text 3");

        // UnifyTerm 0.24: a rich-text message as Markdown; the others as before.
        let rich = inbox.thread("oc_b", &msgs, true, "[图片]");
        assert_eq!(rich["messages"][2]["format"], "markdown");
        assert_eq!(rich["messages"][2]["text"], "**plan** for **@Lin**: [图片]");
        assert!(rich["messages"][0].get("format").is_none());
    }

    #[test]
    fn what_is_kept_survives_a_restart_and_a_bad_file_is_nothing() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("deep").join("state.json");
        let mut inbox = Inbox {
            kept_file: Some(KeptFile::new(Some(path.clone()))),
            ..inbox()
        };
        assert!(inbox.seen("oc_a", 4));
        assert_eq!(Kept::load(&path).seen.get("oc_a"), Some(&4));
        std::fs::write(&path, "{not json").expect("written");
        assert_eq!(Kept::load(&path), Kept::default());
        assert_eq!(
            Kept::load(&folder.path().join("none.json")),
            Kept::default()
        );
    }

    #[test]
    fn an_excerpt_is_the_first_line_kept_short() {
        assert_eq!(excerpt("\n  hello  \nworld"), "hello");
        assert_eq!(excerpt(""), "");
        let long = excerpt(&"字".repeat(500));
        assert_eq!(long.chars().count(), EXCERPT_MOST + 1, "{long}");
        assert!(long.ends_with('…'));
    }
}
