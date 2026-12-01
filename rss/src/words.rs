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
    no_feeds: "没有订阅源：在设置里写 [plugins.rss.settings] feeds = [\"https://…\"]",
    failed: "个订阅源读取失败",
    opened: "已在浏览器打开",
    marked_read: "已标为已读",
    marked_unread: "已标为未读",
    starred: "已收藏",
    unstarred: "已取消收藏",
    all_read: "全部已读",
    new_articles: "篇新文章",
    no_link: "这篇文章没有链接",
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
    no_feeds: "No feeds: set [plugins.rss.settings] feeds = [\"https://…\"]",
    failed: "feed(s) could not be read",
    opened: "Opened in the browser",
    marked_read: "Marked read",
    marked_unread: "Marked unread",
    starred: "Starred",
    unstarred: "Unstarred",
    all_read: "All read",
    new_articles: "new article(s)",
    no_link: "This article has no link",
};

impl Words {
    #[must_use]
    pub fn of(chinese: bool) -> &'static Self {
        if chinese { &ZH } else { &EN }
    }
}
