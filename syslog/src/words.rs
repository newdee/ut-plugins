//! What the plugin says, in Chinese or English: each word once, English then Chinese. Words with
//! `{name}` in them are filled with `ut_plugin_kit::text::fill`.

macro_rules! words {
    ($($name:ident: $en:expr, $zh:expr;)*) => {
        #[derive(Debug)]
        pub struct Words {
            /// The sources' filters, in order: all, failing, quiet.
            pub source_filters: [&'static str; 3],
            /// The errors' filters: all, errors, warnings.
            pub error_filters: [&'static str; 3],
            /// The search's ranges, as [`crate::RANGES`] has them.
            pub ranges: [&'static str; 5],
            /// The search's least levels: any, info, warning, error.
            pub levels: [&'static str; 4],
            $(pub $name: &'static str,)*
        }

        const EN: Words = Words {
            source_filters: ["All", "Failing", "Quiet"],
            error_filters: ["All", "Errors", "Warnings"],
            ranges: ["15 minutes", "1 hour", "6 hours", "24 hours", "7 days"],
            levels: ["any", "info", "warning", "error"],
            $($name: $en,)*
        };

        const ZH: Words = Words {
            source_filters: ["全部", "有错误", "安静"],
            error_filters: ["全部", "错误", "警告"],
            ranges: ["15 分钟", "1 小时", "6 小时", "24 小时", "7 天"],
            levels: ["任意", "信息", "警告", "错误"],
            $($name: $zh,)*
        };

        /// Every word in both languages, for the check that both fill the same names.
        #[cfg(test)]
        const PAIRS: &[(&str, &str)] = &[$(($en, $zh),)*];
    };
}

words! {
    // Views and columns.
    title: "System logs", "系统日志";
    sources: "Sources", "来源";
    errors: "Errors", "错误";
    log: "Log", "日志";
    name: "Name", "名称";
    warnings: "Warnings", "警告";
    last_error: "Last error", "最近错误";
    note: "Note", "说明";
    source: "Source", "来源";
    level: "Level", "级别";
    message: "Message", "消息";
    times: "Times", "次数";
    first: "First", "最早";
    last: "Last", "最近";
    kind: "Kind", "类型";
    // The systems' logs.
    windows_log: "Windows event logs", "Windows 事件日志";
    journal_log: "the journal", "systemd 日志";
    macos_log: "the unified log", "统一日志";
    system_log: "the system log", "系统日志";
    // Actions and the search form.
    show_log: "Log", "日志";
    search: "Search", "搜索";
    refresh: "Read again", "重新读取";
    text: "Text", "文字";
    text_hint: "Any case; empty: every line", "不分大小写；留空：所有行";
    source_hint: "A channel, unit or process as the sources list it; empty: all", "来源列表里的通道、单元或进程；留空：全部";
    range: "Range", "时间范围";
    least: "Least level", "最低级别";
    // The log's titles.
    all_title: "All sources · last {range}", "全部来源 · 最近 {range}";
    source_title: "{source} · last {range}", "{source} · 最近 {range}";
    around_title: "{source} around {at}", "{source} 在 {at} 前后";
    search_title: "{source} · {text} · last {range}", "{source} · {text} · 最近 {range}";
    all_sources: "All sources", "全部来源";
    minutes: "{minutes} minutes", "{minutes} 分钟";
    any_text: "any text", "任意文字";
    // Details.
    last_errors: "Last errors", "最近的错误";
    no_errors: "No errors or warnings in the last {hours} hours", "最近 {hours} 小时没有错误和警告";
    children: "Sources under it", "下面的来源";
    whole: "The message", "消息全文";
    when_came: "When it came (the last {count})", "出现时间（最近 {count} 次）";
    fields: "Its last record's fields", "最近一条记录的字段";
    records: "Records", "记录数";
    size: "Size", "大小";
    full: "Full", "已满";
    yes: "yes", "是";
    no: "no", "否";
    // States and notes.
    denied: "Only an administrator may read it", "只有管理员能读";
    unreadable: "Cannot be read (error {code})", "读不了（错误 {code}）";
    only_own: "Only your own lines: join the systemd-journal or adm group to read all", "只能看到你自己的日志：加入 systemd-journal 或 adm 组才能看全部";
    status: "{errors} errors in the last hour · {failing} sources failing", "最近 1 小时 {errors} 个错误 · {failing} 个来源有错误";
    reading: "Reading {log}…", "正在读取{log}…";
    read_failed: "Cannot read {log}: {why}", "读不了{log}：{why}";
    cut: "More than shown: the newest kept", "超出上限，只保留最新的";
    unlisted: "The channels cannot be listed (error {code})", "列不出通道（错误 {code}）";
    too_long: "log show took too long: choose a shorter range", "log show 用时太长：请选短一点的时间范围";
    timed_out: "Out of time: {count} channels' errors not read", "超时：{count} 个通道的错误没有读";
    not_here: "There is no {system} log on this machine; the setting system is windows, journal or macos", "这台机器上没有 {system} 日志；设置 system 可以是 windows、journal 或 macos";
    reading_again: "Reading again", "正在重新读取";
    log_failed: "The log cannot be read: {why}", "读不了日志：{why}";
    follow_stopped: "Following stopped: {why}", "停止跟踪：{why}";
    gone: "It is gone: read again", "已经没有了：请重新读取";
    on_a_row: "Put the cursor on a source or an error", "把光标放在一个来源或错误上";
    // Agents.
    agents_only_read: "Agents only read here", "agent 在这里只能读";
    ask_lines: "An agent asks for the system log's lines of {source} holding {text}, of the last {minutes} minutes. Allow it?", "有个 agent 想读系统日志里 {source} 最近 {minutes} 分钟包含 {text} 的行。允许吗？";
    declined: "The person said no", "用户拒绝了";
    cannot_ask: "The person could not be asked; set agents_lines to \"free\" to let agents read lines without asking", "没法询问用户；把 agents_lines 设为 \"free\" 可以让 agent 不经询问读取日志行";
}

impl Words {
    #[must_use]
    pub fn of(chinese: bool) -> &'static Self {
        if chinese { &ZH } else { &EN }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_fill_the_same_names() {
        let names = |text: &str| {
            let mut names: Vec<String> = text
                .split('{')
                .skip(1)
                .filter_map(|part| part.split_once('}').map(|(name, _)| name.to_owned()))
                .collect();
            names.sort();
            names
        };
        for (en, zh) in PAIRS {
            assert_eq!(names(en), names(zh), "{en} / {zh}");
        }
    }
}
