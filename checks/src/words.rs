//! What the plugin says, in Chinese or English: each word once, English then Chinese. Words with
//! `{name}` in them are filled with `ut_plugin_kit::text::fill`.

macro_rules! words {
    ($($name:ident: $en:expr, $zh:expr;)*) => {
        #[derive(Debug)]
        pub struct Words {
            /// The checks' filters, in order: all, trouble, down, expiring.
            pub check_filters: [&'static str; 4],
            /// The certificates' filters: all, expiring, not trusted.
            pub certificate_filters: [&'static str; 3],
            /// The domains' filters: all, expiring, unknown.
            pub domain_filters: [&'static str; 3],
            $(pub $name: &'static str,)*
        }

        const EN: Words = Words {
            check_filters: ["All", "Trouble", "Down", "Expiring"],
            certificate_filters: ["All", "Expiring", "Not trusted"],
            domain_filters: ["All", "Expiring", "Unknown"],
            $($name: $en,)*
        };

        const ZH: Words = Words {
            check_filters: ["全部", "有问题", "掉线", "快到期"],
            certificate_filters: ["全部", "快到期", "不受信任"],
            domain_filters: ["全部", "快到期", "不知道"],
            $($name: $zh,)*
        };

        /// Every word in both languages, for the check that both fill the same names.
        #[cfg(test)]
        const PAIRS: &[(&str, &str)] = &[$(($en, $zh),)*];
    };
}

words! {
    // Views and columns.
    title: "Checks", "健康检查";
    checks: "Checks", "检查";
    certificates: "Certificates", "证书";
    domains: "Domains", "域名";
    name: "Name", "名称";
    kind: "Kind", "类型";
    target: "Target", "目标";
    state: "State", "状态";
    code: "Code", "状态码";
    time: "ms", "毫秒";
    up_day: "Up 24 h", "24 小时在线";
    cert: "Cert", "证书";
    domain: "Domain", "域名";
    checked: "Checked", "检查于";
    group: "Group", "分组";
    subject: "Subject", "主体";
    issuer: "Issuer", "签发者";
    ends: "Ends", "到期";
    days: "Days left", "剩余天数";
    key: "Key", "密钥";
    trusted: "Trusted", "受信任";
    registrar: "Registrar", "注册商";
    statuses: "Statuses", "状态";
    from: "From", "来源";
    read: "Read", "读取于";
    // States.
    up: "up", "在线";
    down: "down", "掉线";
    slow: "slow", "慢";
    unchecked: "not checked yet", "还没检查";
    unknown: "unknown", "不知道";
    yes: "yes", "是";
    no: "no", "否";
    // The form.
    target_hint: "http: https://example.com/health · tcp, tls: host:port · domain: example.com", "http：https://example.com/health · tcp、tls：主机:端口 · domain：example.com";
    group_hint: "Optional: the tree's first level", "可选：树的第一层";
    method: "Method", "方法";
    expect: "Expected status", "期望的状态码";
    expect_hint: "200-399; or 200,204,301-302 (http)", "200-399；或 200,204,301-302（http）";
    contains: "Body contains", "正文包含";
    contains_hint: "A text the body must hold (http)", "正文里必须有的文字（http）";
    header: "Header", "请求头";
    header_hint: "One header sent with it, kept as a secret: Authorization: Bearer …", "随请求发送的一个请求头，存为密钥：Authorization: Bearer …";
    every: "Every (seconds)", "间隔（秒）";
    every_hint: "10 to 3600, default 60; a domain is read once a day", "10 到 3600，默认 60；域名每天读一次";
    timeout: "Timeout (seconds)", "超时（秒）";
    timeout_hint: "1 to 60, default 10", "1 到 60，默认 10";
    insecure: "Untrusted certificate is fine", "允许不受信任的证书";
    insecure_hint: "yes: a test server's own certificate is not down; its days left are still read", "是：测试服务器的自签证书不算掉线；仍然读取剩余天数";
    // Details.
    said: "Answer", "回答";
    redirects: "Redirects", "重定向";
    final_url: "Final URL", "最终地址";
    error: "Error", "错误";
    not_before: "Not before", "生效于";
    covers: "Names it covers", "覆盖的名称";
    why_not: "Why not trusted", "不受信任的原因";
    tls_version: "TLS version", "TLS 版本";
    serial: "Serial", "序列号";
    fingerprint: "SHA-256", "SHA-256";
    usage: "Key usage", "密钥用途";
    created: "Created", "注册于";
    changed_at: "Changed", "更新于";
    servers: "Name servers", "域名服务器";
    whois_lines: "WHOIS lines with dates", "WHOIS 里带日期的行";
    changes: "Changes", "状态变化";
    down_at: "down at {at}", "{at} 掉线";
    up_at: "up at {at}, after {for}", "{at} 恢复，掉线 {for}";
    up_again_at: "up at {at}", "{at} 恢复";
    chain_of: "{count} in the chain", "证书链 {count} 张";
    // Actions.
    check_now: "Check now", "立即检查";
    open: "Open in the browser", "在浏览器打开";
    check_all: "Check all now", "全部立即检查";
    read_domains: "Read the domains again", "重新读取域名";
    checking: "Checking {count}", "正在检查 {count} 项";
    reading_domains: "Reading {count} domains", "正在读取 {count} 个域名";
    // Notices.
    went_down: "{name} is down", "{name} 掉线了";
    came_up: "{name} is up again", "{name} 恢复了";
    down_for: "after {for}", "掉线了 {for}";
    cert_ends: "The certificate of {host} ends in {days} days", "{host} 的证书还有 {days} 天到期";
    cert_ended: "The certificate of {host} has ended", "{host} 的证书已经到期";
    domain_ends: "{domain} ends in {days} days", "{domain} 还有 {days} 天到期";
    domain_ended: "{domain} has ended", "{domain} 已经到期";
    // Status line and numbers.
    check_one: "check", "项检查";
    checks_many: "checks", "项检查";
    expiring: "expiring", "快到期";
    // Sources.
    added: "Added: {state}", "已添加：{state}";
    changed: "Changed", "已修改";
    removed: "Removed", "已删除";
    taken: "A check of that name is there already", "已经有这个名称的检查";
    gone: "That check is no longer there", "这项检查已经不在了";
    in_settings: "This check is in the settings: change it there", "这项检查写在设置里：请到设置里改";
    no_folder: "UnifyTerm gave no folder to keep checks in", "UnifyTerm 没有给出保存检查的文件夹";
    checks_most: "200 checks at most", "最多 200 项检查";
    past_most: "{count} checks past the first 200 left out", "超过 200 项的 {count} 项检查没有用上";
    name_needed: "A name is needed, without control characters", "需要名称，不能有控制字符";
    kind_choice: "The kind is http, tcp, tls or domain", "类型是 http、tcp、tls 或 domain";
    http_target: "An http check's target is a URL: https://example.com/health", "http 检查的目标是网址：https://example.com/health";
    method_choice: "The method is GET or HEAD", "方法是 GET 或 HEAD";
    expect_bad: "The expected status {expect} is not codes and ranges like 200-399,404", "期望的状态码 {expect} 不对，要写成 200-399,404 这样";
    port_target: "The target is host:port", "目标要写成 主机:端口";
    domain_target: "The target is a domain name: example.com", "目标是域名：example.com";
    number_bad: "{field} is a number", "{field} 要填数字";
    header_bad: "The header is written Name: value", "请求头要写成 名称: 值";
    setting_kind: "Check {at} in the settings: no kind {kind}", "设置里第 {at} 项检查：没有 {kind} 这种类型";
    setting_problem: "Check {name} in the settings: {why}", "设置里的检查 {name}：{why}";
    setting_twice: "Check {name} is in the settings twice", "检查 {name} 在设置里出现了两次";
    secret_gone: "Its header's secret is gone from UnifyTerm", "它的请求头密钥已经不在 UnifyTerm 里了";
    secret_unread: "Its header's secret could not be read", "读不到它的请求头密钥";
    env_unset: "The variable {name} is not set", "环境变量 {name} 没有设置";
    on_a_check: "Put the cursor on a check", "把光标放在一项检查上";
    not_http: "Only an http check opens in the browser", "只有 http 检查能在浏览器打开";
    agents_only_read: "Agents only read here", "agent 在这里只能读";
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
