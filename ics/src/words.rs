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
    // The sources view (UnifyTerm 0.21).
    pub calendars_view: &'static str,
    /// `{name}`.
    pub not_added: &'static str,
    pub no_such_color: &'static str,
    pub in_settings_only: &'static str,
    pub recolored: &'static str,
    pub not_an_ics_file: &'static str,
    pub added_read: &'static str,
    pub state_fine: &'static str,
    pub state_waiting: &'static str,
    /// The entry asked for is no longer there (the list is read again).
    pub gone: &'static str,
    pub name_needed: &'static str,
    /// `{name}`: a calendar added here whose link UnifyTerm does not have.
    pub no_link_kept: &'static str,
    // Agents' proposals (UnifyTerm 0.22).
    /// `{by}`: the notice of a calendar proposed.
    pub proposed: &'static str,
    pub too_many_proposals: &'static str,
    pub declined: &'static str,
    /// Who proposed, when the agent gave no name.
    pub an_agent: &'static str,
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
    calendars_view: "日历列表",
    not_added: "「{name}」不是在这里加入的日历（设置里的请改设置）",
    no_such_color: "没有这个颜色",
    in_settings_only: "这个日历在设置里：到设置里改",
    recolored: "已换颜色",
    not_an_ics_file: "这个链接读到的不是 ICS 日历",
    added_read: "已加入",
    state_fine: "正常",
    state_waiting: "还没读",
    gone: "这个日历已经不在了：列表已重新读取",
    name_needed: "要写一个名字",
    no_link_kept: "UnifyTerm 里没有「{name}」的链接：删掉这个日历，再加入一次",
    proposed: "{by} 提议加入日历",
    too_many_proposals: "等用户决定的提议太多了（50 个），先等用户处理",
    declined: "已拒绝",
    an_agent: "一个 agent",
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
    calendars_view: "Calendars",
    not_added: "{name} was not added here (one in the settings is changed there)",
    no_such_color: "There is no such color",
    in_settings_only: "That calendar is in the settings: change it there",
    recolored: "Color changed",
    not_an_ics_file: "That link reads no ICS calendar",
    added_read: "Added",
    state_fine: "Fine",
    state_waiting: "Not read yet",
    gone: "That calendar is gone: the list is read again",
    name_needed: "Give it a name",
    no_link_kept: "UnifyTerm keeps no link for {name}: remove the calendar and add it again",
    proposed: "{by} proposes a calendar",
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

    /// The `{…}` marks in a text, in order.
    fn marks(text: &str) -> Vec<&str> {
        text.match_indices('{')
            .filter_map(|(at, _)| text[at..].find('}').map(|end| &text[at..=at + end]))
            .collect()
    }

    #[test]
    fn texts_with_marks_have_the_marks_the_code_replaces() {
        for words in [&ZH, &EN] {
            assert_eq!(marks(words.not_added), ["{name}"], "{}", words.not_added);
            assert_eq!(
                marks(words.no_link_kept),
                ["{name}"],
                "{}",
                words.no_link_kept
            );
            assert_eq!(marks(words.proposed), ["{by}"], "{}", words.proposed);
        }
    }
}
