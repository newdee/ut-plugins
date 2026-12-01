//! What the plugin says, in Chinese or English.

#[derive(Debug)]
pub struct Words {
    pub title: &'static str,
    pub view: &'static str,
    pub refresh: &'static str,
    pub refreshing: &'static str,
    pub add: &'static str,
    pub add_title: &'static str,
    pub add_submit: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub url_hint: &'static str,
    pub color: &'static str,
    pub added: &'static str,
    pub remove: &'static str,
    pub remove_title: &'static str,
    pub remove_confirm: &'static str,
    pub removed: &'static str,
    pub synced: &'static str,
    pub reading: &'static str,
    pub no_calendars: &'static str,
    pub failed: &'static str,
    pub organizer: &'static str,
    pub untitled: &'static str,
    pub taken: &'static str,
    pub not_a_calendar_address: &'static str,
}

const ZH: Words = Words {
    title: "日历",
    view: "日历",
    refresh: "刷新",
    refreshing: "正在重新读取日历",
    add: "加入日历",
    add_title: "加入一个日历（ICS 链接）",
    add_submit: "加入",
    name: "名字",
    url: "ICS 链接",
    url_hint: "日历设置里的私密地址：https://… 或 webcal://…，加密保存在 UnifyTerm",
    color: "颜色",
    added: "已加入，正在读取",
    remove: "移除日历",
    remove_title: "移除一个加入的日历",
    remove_confirm: "移除这个日历，并删掉保存的链接？",
    removed: "已移除",
    synced: "已同步",
    reading: "正在读取日历",
    no_calendars: "没有日历：按 a 加入一个 ICS 链接，或在设置里写 [plugins.ics.settings] calendars",
    failed: "个日历读取失败",
    organizer: "组织者",
    untitled: "(无主题)",
    taken: "这个名字已经有了",
    not_a_calendar_address: "不是日历地址（https://、http:// 或 webcal://）",
};

const EN: Words = Words {
    title: "Calendar",
    view: "Calendar",
    refresh: "Refresh",
    refreshing: "Reading the calendars again",
    add: "Add a calendar",
    add_title: "Add a calendar (ICS link)",
    add_submit: "Add",
    name: "Name",
    url: "ICS link",
    url_hint: "The secret address from the calendar's settings: https://… or webcal://…, kept sealed by UnifyTerm",
    color: "Color",
    added: "Added; reading it",
    remove: "Remove a calendar",
    remove_title: "Remove a calendar added here",
    remove_confirm: "Remove this calendar and its kept link?",
    removed: "Removed",
    synced: "Synced",
    reading: "Reading the calendars",
    no_calendars: "No calendars: press a to add an ICS link, or set [plugins.ics.settings] calendars",
    failed: "calendar(s) could not be read",
    organizer: "Organizer",
    untitled: "(no title)",
    taken: "that name is taken",
    not_a_calendar_address: "not a calendar address (https://, http:// or webcal://)",
};

impl Words {
    #[must_use]
    pub fn of(chinese: bool) -> &'static Self {
        if chinese { &ZH } else { &EN }
    }
}
