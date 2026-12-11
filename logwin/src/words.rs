//! What the shared window says, in Chinese or English: each word once, English then Chinese.
//! Words with `{name}` in them are filled with `ut_plugin_kit::text::fill`.

macro_rules! words {
    ($($(#[$doc:meta])* $name:ident: $en:expr, $zh:expr;)*) => {
        #[derive(Debug)]
        pub struct Words {
            /// The targets' filters, in order: all, trouble, internal.
            pub target_filters: [&'static str; 3],
            /// The hits' filters, in order: all, errors, warnings.
            pub hit_filters: [&'static str; 3],
            /// The search form's ranges, in the order of [`crate::searches::RANGES`].
            pub ranges: [&'static str; 5],
            $($(#[$doc])* pub $name: &'static str,)*
        }

        const EN: Words = Words {
            target_filters: ["All", "Trouble", "Internal"],
            hit_filters: ["All", "Errors", "Warnings"],
            ranges: ["15 minutes", "1 hour", "6 hours", "24 hours", "7 days"],
            $($name: $en,)*
        };

        const ZH: Words = Words {
            target_filters: ["全部", "有问题", "内部"],
            hit_filters: ["全部", "错误", "警告"],
            ranges: ["15 分钟", "1 小时", "6 小时", "24 小时", "7 天"],
            $($name: $zh,)*
        };
    };
}

words! {
    // Views and columns.
    connections: "Connections", "连接";
    connection: "Connection", "连接";
    search_view: "Search", "搜索";
    hits: "Hits", "命中";
    searches: "Searches", "搜索记录";
    live: "Live", "实时";
    name: "Name", "名称";
    state: "State", "状态";
    time: "Time", "时间";
    level: "Level", "级别";
    source: "Source", "来源";
    message: "Message", "内容";
    when: "When", "时间";
    target: "Target", "目标";
    query: "Query", "查询";
    range: "Range", "时间范围";
    most: "Most hits", "最多条数";
    most_hint: "50 to 5000; 500 when empty", "50 到 5000；不填就是 500";
    hits_count: "Hits", "命中数";
    kept: "Kept", "保留";
    origin: "From", "来自";
    id: "Id", "ID";
    version: "Version", "版本";
    took: "Took", "耗时";
    total: "Total", "总数";
    failing: "Failing", "失败";
    trouble: "Trouble", "有问题";
    // The connection form.
    address: "Address", "地址";
    user: "User", "用户";
    password: "Password", "密码";
    api_key: "API key", "API key";
    api_key_hint: "Instead of a user and password: Elasticsearch's Authorization: ApiKey", "代替用户和密码：Elasticsearch 的 Authorization: ApiKey";
    tenant: "Tenant", "租户";
    tenant_hint: "Loki's X-Scope-OrgID; empty with one tenant", "Loki 的 X-Scope-OrgID；只有一个租户时不填";
    tls_hint: "insecure: a test server's own certificate", "insecure：测试服务器自己签的证书";
    time_field: "Time field", "时间字段";
    time_field_hint: "@timestamp when empty", "不填就是 @timestamp";
    // Actions.
    search: "Search", "搜索";
    search_here: "Search here", "在这里搜索";
    follow: "Follow live", "实时跟踪";
    around: "Around it", "前后文";
    again: "Search again", "再搜一次";
    keep: "Keep or let go", "保留 / 取消保留";
    forget: "Forget", "删除记录";
    open_ui: "Open in the browser", "在浏览器里打开";
    refresh: "Read again", "重新读取";
    // Notes and titles.
    found_cut: "{shown} of {total} hits, the newest", "共 {total} 条，显示最新的 {shown} 条";
    found_more: "{shown} hits, the newest (there are more)", "显示最新的 {shown} 条（还有更多）";
    found_all: "{shown} hits", "{shown} 条";
    no_search: "No search yet: press e to search", "还没有搜索：按 e 搜索";
    around_title: "Around {time} · {origin}", "{time} 前后 · {origin}";
    live_title: "Live · {target}", "实时 · {target}";
    live_stopped: "Stopped: {why}", "已停止：{why}";
    kept_note: "Kept: it stays in the list", "已保留：不会被挤出列表";
    unkept_note: "No longer kept", "已取消保留";
    forgotten: "Forgotten", "已删除";
    reading_again: "Reading again", "正在重新读取";
    opened: "Opened {url}", "已打开 {url}";
    reading: "Reading…", "正在读取…";
    failed_state: "failed", "失败";
    failed: "failed", "失败";
    cut_short: "cut", "已截断";
    cut: "Only the first {most} are shown", "只显示前 {most} 个";
    connection_one: "connection", "个连接";
    connections_many: "connections", "个连接";
    hits_word: "hits", "条命中";
    added: "Added", "已添加";
    changed: "Changed", "已修改";
    removed: "Removed", "已删除";
    // Refusals.
    no_connection: "No connection named {name}", "没有名为 {name} 的连接";
    no_connections: "No connection yet: add one in Connections (a)", "还没有连接：在“连接”里按 a 添加";
    bad_most: "Most hits is a number from 50 to 5000", "最多条数是 50 到 5000 之间的数字";
    bad_range: "The range is one of the choices given", "时间范围要选给出的选项之一";
    target_needed: "A target is needed", "需要填写目标";
    on_a_target: "Put the cursor on a row that can be searched", "把光标放在可以搜索的行上";
    on_a_hit: "Put the cursor on a hit", "把光标放在一条命中上";
    on_a_search: "Put the cursor on a search", "把光标放在一条搜索记录上";
    gone: "It is no longer there: read again (R)", "它已经不在了：按 R 重新读取";
    name_needed: "A name is needed", "需要名称";
    taken: "A connection of this name is there already", "已经有同名的连接";
    not_an_address: "The address starts with http:// or https://", "地址要以 http:// 或 https:// 开头";
    bad_tls: "TLS is on or insecure, not {tls}", "TLS 只能是 on 或 insecure，不是 {tls}";
    bad_ui: "The browser address starts with http:// or https://", "浏览器地址要以 http:// 或 https:// 开头";
    in_settings: "It is in the settings: change it there", "它写在设置里：请在设置里修改";
    secret_gone: "Its secret is no longer in UnifyTerm: enter it again (e)", "UnifyTerm 里已经没有它的密钥：按 e 重新填写";
    secret_unread: "UnifyTerm did not give its secret", "UnifyTerm 没有给出它的密钥";
    env_unset: "The environment variable {name} is not set", "环境变量 {name} 没有设置";
    setting_not_list: "The setting connections is not a list", "设置 connections 不是列表";
    setting_entry_bad: "Connection {n} in the settings", "设置里的第 {n} 个连接";
    setting_entry_twice: "Two connections in the settings are named {name}", "设置里有两个连接都叫 {name}";
    no_folder: "UnifyTerm gave the plugin no folder to keep things in", "UnifyTerm 没有给插件保存数据的目录";
    agents_only_read: "Agents only read here", "agent 在这里只能读";
    // What reaching a server can come to.
    no_answer: "No answer from {address} within {seconds} s", "{address} 在 {seconds} 秒内没有回应";
    refused: "Nothing took the connection at {address}: is the server running, at this port?", "{address} 没有接受连接：服务器在运行吗？端口对吗？";
    unreachable: "{address} cannot be reached from here", "从这里连不到 {address}";
    closed: "{address} closed the connection: does it want http or https?", "{address} 关闭了连接：它要的是 http 还是 https？";
    host_unknown: "The host of {address} is not known", "不认识 {address} 的主机名";
    not_address: "{address} is not an address", "{address} 不是一个地址";
    tls_failed: "TLS with {address} failed ({why}); a test server's own certificate needs TLS insecure", "和 {address} 的 TLS 失败（{why}）；测试服务器自己签的证书要把 TLS 设为 insecure";
    too_big: "The answer from {address} is over {mib} MiB: for a search, ask for fewer hits", "{address} 的回答超过 {mib} MiB：搜索时把最多条数调小";
    unauthorized: "{address} did not take the user, password or key", "{address} 不接受这个用户、密码或密钥";
    forbidden: "{address} refused: {why}", "{address} 拒绝了：{why}";
    answered: "{address} answered {status}: {why}", "{address} 回答 {status}：{why}";
    not_json: "{address} did not answer JSON: is it the right address?", "{address} 回答的不是 JSON：地址对吗？";
    bad_proxy: "The proxy {proxy}: {why}", "代理 {proxy}：{why}";
    too_late: "{address} did not answer in time", "{address} 没有及时回应";
    // Agents' search.
    ask_search: "Search the logs of {connection} ({target}) for {query} over the last {minutes} minutes, for an agent? Logs can hold personal data and keys.", "让 agent 在 {connection}（{target}）的日志里搜索 {query}，最近 {minutes} 分钟？日志里可能有个人数据和密钥。";
    everything: "everything", "全部";
    declined: "The person said no: nothing was searched", "对方拒绝了：没有搜索";
    cannot_ask: "The person cannot be asked here, so nothing was searched (the setting agents_search = \"free\" lets agents search without asking)", "这里没法问对方，所以没有搜索（设置 agents_search = \"free\" 可以让 agent 不问就搜）";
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
        for (en, zh) in [
            (EN.found_cut, ZH.found_cut),
            (EN.around_title, ZH.around_title),
            (EN.ask_search, ZH.ask_search),
            (EN.answered, ZH.answered),
            (EN.tls_failed, ZH.tls_failed),
            (EN.no_answer, ZH.no_answer),
        ] {
            let names = |text: &str| {
                let mut names: Vec<String> = text
                    .split('{')
                    .skip(1)
                    .filter_map(|part| part.split_once('}').map(|(name, _)| name.to_owned()))
                    .collect();
                names.sort();
                names
            };
            assert_eq!(names(en), names(zh), "{en} / {zh}");
        }
    }
}
