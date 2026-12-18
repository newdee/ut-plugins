//! What the plugin says, in Chinese or English: each word once, English then Chinese.

macro_rules! words {
    ($($(#[$doc:meta])* $name:ident: $en:expr, $zh:expr;)*) => {
        #[derive(Debug)]
        pub struct Words {
            /// The zones' filters, in order: all, not active, too many 5xx.
            pub zone_filters: [&'static str; 3],
            /// The DNS records' filters, in order: all, proxied, DNS only, mail.
            pub record_filters: [&'static str; 4],
            /// The Workers' and Pages' filters, in order: all, failing.
            pub worker_filters: [&'static str; 2],
            /// The storage's filters, in order: all, D1, KV, R2.
            pub store_filters: [&'static str; 4],
            /// The tunnels' filters, in order: all, in trouble, healthy.
            pub tunnel_filters: [&'static str; 3],
            /// The accounts' filters, in order: all, shown, hidden.
            pub account_filters: [&'static str; 3],
            /// Zone states, as Cloudflare says them and as the person reads them.
            zone_states: [(&'static str, &'static str); 5],
            tunnel_states: [(&'static str, &'static str); 4],
            deployment_states: [(&'static str, &'static str); 6],
            $($(#[$doc])* pub $name: &'static str,)*
        }

        const EN: Words = Words {
            zone_filters: ["All", "Not active", "Errors"],
            record_filters: ["All", "Proxied", "DNS only", "Mail"],
            worker_filters: ["All", "Failing"],
            store_filters: ["All", "D1", "KV", "R2"],
            tunnel_filters: ["All", "Trouble", "Healthy"],
            account_filters: ["All", "Shown", "Hidden"],
            zone_states: [("active", "active"), ("pending", "pending"),
                          ("initializing", "initializing"), ("moved", "moved"),
                          ("deactivated", "deactivated")],
            tunnel_states: [("healthy", "healthy"), ("degraded", "degraded"), ("down", "down"),
                            ("inactive", "never run")],
            deployment_states: [("success", "deployed"), ("failure", "failed"),
                                ("active", "building"), ("idle", "queued"),
                                ("canceled", "canceled"), ("skipped", "skipped")],
            $($name: $en,)*
        };

        const ZH: Words = Words {
            zone_filters: ["全部", "未生效", "出错"],
            record_filters: ["全部", "代理", "仅 DNS", "邮件"],
            worker_filters: ["全部", "出错的"],
            store_filters: ["全部", "D1", "KV", "R2"],
            tunnel_filters: ["全部", "有问题", "正常"],
            account_filters: ["全部", "显示的", "隐藏的"],
            zone_states: [("active", "已生效"), ("pending", "等待中"),
                          ("initializing", "初始化中"), ("moved", "已迁走"),
                          ("deactivated", "已停用")],
            tunnel_states: [("healthy", "正常"), ("degraded", "降级"), ("down", "断开"),
                            ("inactive", "从未运行")],
            deployment_states: [("success", "已部署"), ("failure", "失败"),
                                ("active", "构建中"), ("idle", "排队中"),
                                ("canceled", "已取消"), ("skipped", "已跳过")],
            $($name: $zh,)*
        };
    };
}

words! {
    title: "Cloudflare", "Cloudflare";
    zones: "Zones", "域名";
    dns: "DNS", "DNS";
    workers_pages: "Workers & Pages", "Workers 和 Pages";
    workers: "Workers", "Workers";
    pages: "Pages", "Pages";
    storage: "Storage", "存储";
    tunnels: "Tunnels", "隧道";
    logs: "Logs", "日志";
    accounts: "Accounts", "账号";
    token_view: "Token", "令牌";
    // Columns and fields.
    zone: "Zone", "域名";
    name: "Name", "名称";
    status_word: "Status", "状态";
    state: "State", "状态";
    plan: "Plan", "套餐";
    requests: "Requests", "请求";
    requests_day: "Requests 24 h", "24 小时请求";
    cached: "Cached", "缓存";
    uncached: "Not cached", "未缓存";
    server_errors: "5xx", "5xx";
    records: "Records", "记录";
    kind: "Type", "类型";
    content: "Content", "内容";
    proxy: "Proxy", "代理";
    ttl: "TTL", "TTL";
    comment: "Comment", "备注";
    priority: "Priority", "优先级";
    tags: "Tags", "标签";
    errors: "Errors", "错误";
    errors_day: "Errors 24 h", "24 小时错误";
    error_rate: "Error rate", "错误率";
    cpu: "CPU (median)", "CPU（中位数）";
    served_at: "Served at", "访问地址";
    deployed: "Deployed", "部署于";
    size: "Size", "大小";
    tables: "Tables", "表";
    location: "Location", "位置";
    jurisdiction: "Jurisdiction", "管辖区";
    storage_class: "Storage class", "存储类别";
    version: "Version", "版本";
    created: "Created", "创建于";
    changed: "Changed", "修改于";
    connections: "Connections", "连接";
    places: "Data centres", "数据中心";
    up_since: "Up since", "连上于";
    down_since: "Down since", "断开于";
    configured: "Configured", "配置位置";
    account: "Account", "账号";
    shown: "Shown", "显示";
    id: "Id", "ID";
    signed_in_as: "Signed in as", "登录身份";
    count: "Count", "数量";
    read_at: "Read at", "读取于";
    active_since: "Active since", "生效于";
    setup: "Setup", "接入方式";
    name_servers: "Name servers", "名称服务器";
    original_name_servers: "Name servers before", "原来的名称服务器";
    development_mode: "Development mode", "开发模式";
    workers_logs: "Workers Logs", "Workers Logs";
    production_branch: "Production branch", "生产分支";
    repository: "Repository", "仓库";
    latest_deployment: "Latest deployment", "最新部署";
    production_deployment: "Production deployment", "生产部署";
    last_day: "The last 24 hours", "最近 24 小时";
    answer_not_json: "Cloudflare's answer ({status}) is not JSON", "Cloudflare 的回答（{status}）不是 JSON";
    answer_no_data: "Cloudflare answered {status} without data", "Cloudflare 回答了 {status}，但没有数据";
    no_zone_traffic: "no traffic data for this zone", "这个域名没有流量数据";
    no_worker_data: "no Workers data for this account", "这个账户没有 Workers 数据";
    error_without_words: "an error without words", "一个没有说明的错误";
    the_proxy: "the proxy {proxy}", "代理 {proxy}";
    not_json: "cf {command}: the answer is not JSON", "cf {command}：回答不是 JSON";
    cf_failed: "the cf CLI failed", "cf 命令失败了";
    counted_short: "  Counted short: Cloudflare gave its most, {n} groups of hour, cache and status", "  少算了：Cloudflare 只给出最多 {n} 组（按小时、缓存、状态分）";
    d1_size: "D1 size", "D1 大小";
    inactive: "Never run", "从未运行";
    token_word: "Token", "令牌";
    // States.
    yes: "yes", "是";
    on: "on", "开";
    off: "off", "关";
    none: "none", "无";
    auto: "auto", "自动";
    hidden: "hidden (w shows it)", "隐藏（按 w 显示）";
    paused: "paused", "已暂停";
    proxied: "proxied", "代理";
    dns_only: "DNS only", "仅 DNS";
    not_proxiable: "DNS only (cannot be proxied)", "仅 DNS（不能代理）";
    failing: "failing", "出错";
    not_read: "not read yet", "还没读取";
    unread: "not read: {why}", "没读到：{why}";
    cut: "the first {n} only", "只读了前 {n} 个";
    no_numbers: "no numbers: {why}", "没有数字：{why}";
    add_token: "add an analytics token (view Token)", "添加分析令牌（令牌视图）";
    no_invocations: "No invocations in the last 24 hours.", "最近 24 小时没有调用。";
    // Actions.
    its_records: "Its DNS records", "它的 DNS 记录";
    follow_logs: "Follow logs", "跟踪日志";
    show_hide: "Show or hide", "显示或隐藏";
    sign_in: "Sign in (cf auth login)", "登录（cf auth login）";
    sign_in_tab: "Sign in to Cloudflare", "登录 Cloudflare";
    dashboard: "Open in the dashboard", "在控制台打开";
    refresh: "Read again", "重新读取";
    reading: "Reading Cloudflare…", "正在读取 Cloudflare…";
    reading_again: "Reading again", "正在重新读取";
    opened: "Opened {url}", "已打开 {url}";
    shown_note: "{account} is shown", "已显示 {account}";
    hidden_note: "{account} is hidden", "已隐藏 {account}";
    token_added: "The token works: its numbers come with the next read", "令牌可用：下次读取时会带上数字";
    token_read: "numbers of {zones} zones", "{zones} 个域名的数字";
    removed: "Removed", "已删除";
    unchanged: "Nothing changed", "没有改动";
    status: "{zones} zones · {not_active} not active · {trouble} tunnels in trouble · {failing} failing", "{zones} 个域名 · {not_active} 个未生效 · {trouble} 个隧道有问题 · {failing} 个出错";
    tunnel_trouble: "Tunnel {tunnel} is {status}", "隧道 {tunnel} {status}";
    tunnel_back: "Tunnel {tunnel} is healthy again", "隧道 {tunnel} 恢复正常";
    // Hints and refusals.
    signed_out: "cf is signed out: press l in Accounts to sign in", "cf 未登录：在账号视图按 l 登录";
    sign_in_hint: "Press l to run cf auth login in a tab: it opens the browser. Or set CLOUDFLARE_API_TOKEN before UnifyTerm starts.", "按 l 在标签页里运行 cf auth login，它会打开浏览器。也可以在启动 UnifyTerm 之前设置 CLOUDFLARE_API_TOKEN。";
    show_hint: "Press w to show this account's zones, Workers, storage and tunnels.", "按 w 显示这个账号的域名、Workers、存储和隧道。";
    token_needed_hint: "The numbers need an analytics token: add one in the view Token (an API token with Account Analytics Read and Zone Analytics Read only).", "数字需要分析令牌：在令牌视图添加一个（只带 Account Analytics Read 和 Zone Analytics Read 权限的 API 令牌）。";
    token_name_hint: "A name of your own for it", "给它起个名字";
    token_hint: "An API token with Account Analytics Read and Zone Analytics Read only (dash.cloudflare.com/profile/api-tokens)", "只带 Account Analytics Read 和 Zone Analytics Read 权限的 API 令牌（dash.cloudflare.com/profile/api-tokens）";
    logs_hint: "Press l to follow its logs.", "按 l 跟踪它的日志。";
    logs_off_hint: "Workers Logs is off for it: turn it on (observability in its wrangler config) to follow its logs.", "它没开 Workers Logs：在 wrangler 配置里打开 observability 才能跟踪日志。";
    cut_hint: "More than this were listed: the first ones only are shown.", "列出的比这更多：只显示了前面的。";
    healthy_means: "Healthy says cloudflared reaches Cloudflare, not that the services behind it answer.", "正常只说明 cloudflared 连得上 Cloudflare，不代表它后面的服务能访问。";
    no_cli: "cf (Cloudflare's CLI) is not on PATH: install it (npm install --global cf) or set cf in the settings", "PATH 里没有 cf（Cloudflare 的命令行）：安装它（npm install --global cf），或在设置里配置 cf";
    last_shown: "{account} is the only account shown: show another first (w on it)", "{account} 是唯一显示的账号：先显示另一个（在它上面按 w）";
    on_a_zone: "Put the cursor on a zone", "把光标移到一个域名上";
    on_a_worker: "Put the cursor on a Worker", "把光标移到一个 Worker 上";
    on_an_account: "Put the cursor on an account", "把光标移到一个账号上";
    no_page: "This row has no page in the dashboard", "这一行在控制台里没有页面";
    no_folder: "UnifyTerm gave the plugin no folder", "UnifyTerm 没有给插件文件夹";
    gone: "It is no longer there: read again (R)", "它已经不在了：重新读取（R）";
    one_token: "There is a token already: edit it or remove it", "已经有一个令牌了：修改或删除它";
    name_needed: "Give it a name", "给它起个名字";
    token_needed: "The token is needed", "需要令牌";
    token_refused: "The token does not work: {why}", "令牌不能用：{why}";
    secret_gone: "The token's secret is gone: edit the token", "令牌的密钥不见了：重新编辑令牌";
    secret_unread: "UnifyTerm did not give the token", "UnifyTerm 没有给出令牌";
    log_ended: "The log ended", "日志结束了";
    stopped_on_error: "the read stopped on an error", "读取因错误中止";
    agents_only_read: "Agents only read here: the person changes things in the window", "agent 在这里只能读：改动由人在窗口里做";
}

impl Words {
    pub fn of(chinese: bool) -> &'static Self {
        if chinese { &ZH } else { &EN }
    }

    fn said<'a>(pairs: &[(&'static str, &'static str)], state: &'a str) -> &'a str
    where
        'static: 'a,
    {
        pairs
            .iter()
            .find(|(said, _)| *said == state)
            .map_or(state, |(_, word)| word)
    }

    /// A zone's status as the person reads it (one Cloudflare has not said before: as it says
    /// it).
    pub fn zone_status<'a>(&self, state: &'a str) -> &'a str
    where
        'static: 'a,
    {
        Self::said(&self.zone_states, state)
    }

    pub fn tunnel_status<'a>(&self, state: &'a str) -> &'a str
    where
        'static: 'a,
    {
        Self::said(&self.tunnel_states, state)
    }

    pub fn deployment_status<'a>(&self, state: &'a str) -> &'a str
    where
        'static: 'a,
    {
        Self::said(&self.deployment_states, state)
    }
}
