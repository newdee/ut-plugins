//! What the plugin says, in Chinese or English.

#[derive(Debug)]
pub struct Words {
    pub title: &'static str,
    pub view: &'static str,
    /// The first filters, in order: unread, all, starred (each feed's name follows).
    pub filters: [&'static str; 3],
    pub open: &'static str,
    pub toggle_read: &'static str,
    pub star: &'static str,
    pub read_all: &'static str,
    pub read_all_confirm: &'static str,
    pub refresh: &'static str,
    pub refreshing: &'static str,
    pub synced: &'static str,
    pub reading: &'static str,
    pub no_feeds: &'static str,
    pub failed: &'static str,
    pub opened: &'static str,
    pub marked_read: &'static str,
    pub marked_unread: &'static str,
    pub starred: &'static str,
    pub unstarred: &'static str,
    pub all_read: &'static str,
    pub new_articles: &'static str,
    pub no_link: &'static str,
    // Adding and removing feeds in the window.
    pub add: &'static str,
    pub add_title: &'static str,
    pub add_submit: &'static str,
    pub url: &'static str,
    pub url_hint: &'static str,
    pub name: &'static str,
    pub name_hint: &'static str,
    pub remove: &'static str,
    pub remove_title: &'static str,
    pub remove_confirm: &'static str,
    pub not_web: &'static str,
    pub unreadable: &'static str,
    pub not_a_feed: &'static str,
    pub found_none_read: &'static str,
    /// `{name}`, `{place}`.
    pub taken: &'static str,
    pub in_settings: &'static str,
    pub added_here: &'static str,
    /// `{name}`.
    pub name_taken: &'static str,
    /// `{name}`, `{count}`, `{unread}`.
    pub added: &'static str,
    /// `{url}`.
    pub found_at: &'static str,
    pub filter_later: &'static str,
    /// `{name}`.
    pub removed: &'static str,
    pub filter_later_gone: &'static str,
    /// `{name}`.
    pub not_added: &'static str,
    pub added_elsewhere: &'static str,
    // The sources view (UnifyTerm 0.21).
    pub sources_view: &'static str,
    pub state_fine: &'static str,
    pub state_waiting: &'static str,
    /// `{name}`.
    pub renamed: &'static str,
    pub in_settings_only: &'static str,
    /// The entry asked for is no longer there (the list is read again).
    pub gone: &'static str,
    /// What an address gave is not a feed (the parser's reason follows).
    pub no_feed_here: &'static str,
    // Agents' proposals (UnifyTerm 0.22).
    /// `{by}`: the notice of a feed proposed.
    pub proposed: &'static str,
    pub already_proposed: &'static str,
    pub too_many_proposals: &'static str,
    pub declined: &'static str,
    /// Who proposed, when the agent gave no name.
    pub an_agent: &'static str,
}

const ZH: Words = Words {
    title: "RSS",
    view: "订阅",
    filters: ["未读", "全部", "收藏"],
    open: "在浏览器打开",
    toggle_read: "标为已读 / 未读",
    star: "收藏 / 取消收藏",
    read_all: "全部标为已读",
    read_all_confirm: "把所有文章标为已读？",
    refresh: "刷新",
    refreshing: "正在刷新",
    synced: "已同步",
    reading: "正在读取订阅源",
    no_feeds: "没有订阅源：按 a 添加，或在设置里写 [plugins.rss.settings] feeds = [\"https://…\"]",
    failed: "个订阅源读取失败",
    opened: "已在浏览器打开",
    marked_read: "已标为已读",
    marked_unread: "已标为未读",
    starred: "已收藏",
    unstarred: "已取消收藏",
    all_read: "全部已读",
    new_articles: "篇新文章",
    no_link: "这篇文章没有链接",
    add: "添加订阅源",
    add_title: "添加订阅源",
    add_submit: "添加",
    url: "地址",
    url_hint: "订阅源的地址；网站首页也行，会从网页里找它的订阅源",
    name: "名称",
    name_hint: "可空：用订阅源自己的标题。名称也是它的过滤器名",
    remove: "删除订阅源",
    remove_title: "删除订阅源（只能删在这里加的）",
    remove_confirm: "删除这个订阅源？它保存的文章、已读和收藏记录一并删除。",
    not_web: "这不是网址：要以 http:// 或 https:// 开头",
    unreadable: "读不到这个地址",
    not_a_feed: "这个地址是网页，里面也没有订阅源链接；请找网站上的 RSS 图标，复制它的地址",
    found_none_read: "网页里写了订阅源，但都读不出来",
    taken: "已经订阅了：「{name}」（{place}）",
    in_settings: "在设置里",
    added_here: "在这里加的",
    name_taken: "名称「{name}」已经有了，换一个",
    added: "已添加「{name}」：{count} 篇，{unread} 篇未读",
    found_at: "（在网页里找到：{url}）",
    filter_later: "；它的过滤器在插件重启后出现",
    removed: "已删除「{name}」",
    filter_later_gone: "；它的过滤器在插件重启后消失",
    not_added: "「{name}」不是在这里加的订阅源（设置里的请改设置）",
    added_elsewhere: "这个订阅源刚在另一边（窗口或网页）加上了",
    sources_view: "订阅源",
    state_fine: "正常",
    state_waiting: "还没读",
    renamed: "已改名为「{name}」",
    in_settings_only: "这个订阅源在设置里：到设置里改",
    gone: "这个订阅源已经不在了：列表已重新读取",
    no_feed_here: "读到的不是订阅源",
    proposed: "{by} 提议订阅",
    already_proposed: "这个地址已经提议过了，在等用户决定",
    too_many_proposals: "等用户决定的提议太多了（50 个），先等用户处理",
    declined: "已拒绝",
    an_agent: "一个 agent",
};

const EN: Words = Words {
    title: "RSS",
    view: "Feeds",
    filters: ["Unread", "All", "Starred"],
    open: "Open in the browser",
    toggle_read: "Mark read / unread",
    star: "Star / unstar",
    read_all: "Mark all read",
    read_all_confirm: "Mark every article read?",
    refresh: "Refresh",
    refreshing: "Refreshing",
    synced: "Synced",
    reading: "Reading the feeds",
    no_feeds: "No feeds: press a to add one, or set [plugins.rss.settings] feeds = [\"https://…\"]",
    failed: "feed(s) could not be read",
    opened: "Opened in the browser",
    marked_read: "Marked read",
    marked_unread: "Marked unread",
    starred: "Starred",
    unstarred: "Unstarred",
    all_read: "All read",
    new_articles: "new article(s)",
    no_link: "This article has no link",
    add: "Add a feed",
    add_title: "Add a feed",
    add_submit: "Add",
    url: "Address",
    url_hint: "The feed's address; a site's page will do, its feed is found in it",
    name: "Name",
    name_hint: "May be left empty: the feed's own title. The name is its filter's too",
    remove: "Remove a feed",
    remove_title: "Remove a feed (one added here)",
    remove_confirm: "Remove this feed? Its articles, and what was read and starred of them, go too.",
    not_web: "That is no web address: it begins with http:// or https://",
    unreadable: "That address could not be read",
    not_a_feed: "That address is a page, and it names no feed: copy the address of the site's RSS link",
    found_none_read: "The page names feeds, but none could be read",
    taken: "Already a feed: {name} ({place})",
    in_settings: "in the settings",
    added_here: "added here",
    name_taken: "There is a feed named {name} already: give another name",
    added: "Added {name}: {count} article(s), {unread} unread",
    found_at: " (found in the page: {url})",
    filter_later: "; its filter shows once the plugin starts again",
    removed: "Removed {name}",
    filter_later_gone: "; its filter goes once the plugin starts again",
    not_added: "{name} was not added here (one in the settings is removed there)",
    added_elsewhere: "This feed was just added on the other side (the window or the web page)",
    sources_view: "Sources",
    state_fine: "Fine",
    state_waiting: "Not read yet",
    renamed: "Renamed {name}",
    in_settings_only: "That feed is in the settings: change it there",
    gone: "That feed is gone: the list is read again",
    no_feed_here: "What it gives is no feed",
    proposed: "{by} proposes a feed",
    already_proposed: "That address is proposed already, and waits for the person",
    too_many_proposals: "Too many proposals wait for the person (50): wait until they are taken or declined",
    declined: "Declined",
    an_agent: "An agent",
};

impl Words {
    #[must_use]
    pub fn of(chinese: bool) -> &'static Self {
        if chinese { &ZH } else { &EN }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `{…}` marks in a text, sorted (languages put them in their own order).
    fn marks(text: &str) -> Vec<&str> {
        let mut marks: Vec<&str> = text
            .match_indices('{')
            .filter_map(|(at, _)| text[at..].find('}').map(|end| &text[at..=at + end]))
            .collect();
        marks.sort_unstable();
        marks
    }

    #[test]
    fn texts_with_marks_have_the_marks_the_code_replaces() {
        for words in [&ZH, &EN] {
            for (text, wanted) in [
                (words.taken, &["{name}", "{place}"][..]),
                (words.name_taken, &["{name}"]),
                (words.added, &["{count}", "{name}", "{unread}"]),
                (words.found_at, &["{url}"]),
                (words.removed, &["{name}"]),
                (words.not_added, &["{name}"]),
                (words.renamed, &["{name}"]),
                (words.proposed, &["{by}"]),
            ] {
                assert_eq!(marks(text), wanted, "{text}");
            }
            assert!(
                marks(words.no_feeds).is_empty()
                    && marks(words.gone).is_empty()
                    && marks(words.no_feed_here).is_empty(),
                "texts shown as they are have no marks"
            );
        }
    }
}
