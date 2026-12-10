//! What the plugin says, in Chinese or English: each word once, English then Chinese.

macro_rules! words {
    ($($(#[$doc:meta])* $name:ident: $en:expr, $zh:expr;)*) => {
        #[derive(Debug)]
        pub struct Words {
            /// The machines' filters, in order: all, needing the person, running, stopped.
            pub machine_filters: [&'static str; 4],
            /// The alarms' filters, in order: all, ringing, without data, fine.
            pub alarm_filters: [&'static str; 4],
            /// The functions' filters, in order: all, with errors in a day, old runtimes.
            pub function_filters: [&'static str; 3],
            /// The profiles' filters, in order: all, shown, signed out.
            pub profile_filters: [&'static str; 3],
            /// Machine states, as EC2 says them and as the person reads them.
            machine_states: [(&'static str, &'static str); 6],
            $($(#[$doc])* pub $name: &'static str,)*
        }

        const EN: Words = Words {
            machine_filters: ["All", "Trouble", "Running", "Stopped"],
            alarm_filters: ["All", "Ringing", "No data", "OK"],
            function_filters: ["All", "Failing", "Old runtimes"],
            profile_filters: ["All", "Shown", "Signed out"],
            machine_states: [("pending", "pending"), ("running", "running"),
                             ("stopping", "stopping"), ("stopped", "stopped"),
                             ("shutting-down", "shutting down"), ("terminated", "terminated")],
            $($name: $en,)*
        };

        const ZH: Words = Words {
            machine_filters: ["全部", "有问题", "运行中", "已停止"],
            alarm_filters: ["全部", "告警中", "数据不足", "正常"],
            function_filters: ["全部", "出错的", "旧运行时"],
            profile_filters: ["全部", "显示的", "已登出"],
            machine_states: [("pending", "启动中"), ("running", "运行中"),
                             ("stopping", "停止中"), ("stopped", "已停止"),
                             ("shutting-down", "终止中"), ("terminated", "已终止")],
            $($name: $zh,)*
        };
    };
}

words! {
    title: "AWS", "AWS";
    machines: "Machines", "机器";
    alarms: "Alarms", "告警";
    functions: "Functions", "函数";
    profiles: "Profiles", "Profile";
    logs: "Logs", "日志";
    // Columns and fields.
    name: "Name", "名称";
    state: "State", "状态";
    kind: "Type", "类型";
    private_ip: "Private IP", "私有 IP";
    public_ip: "Public IP", "公网 IP";
    zone: "Zone", "可用区";
    launched: "Launched", "启动于";
    checks: "Checks", "状态检查";
    cpu: "CPU", "CPU";
    since: "Since", "持续自";
    metric: "Metric", "指标";
    resource: "Resource", "资源";
    actions: "Actions", "通知";
    runtime: "Runtime", "运行时";
    invocations: "Invocations 24 h", "24 小时调用";
    errors: "Errors 24 h", "24 小时错误";
    error_rate: "Error rate", "错误率";
    memory: "Memory", "内存";
    timeout: "Timeout", "超时";
    changed: "Changed", "修改于";
    profile: "Profile", "Profile";
    shown: "Shown", "显示";
    account: "Account", "账号";
    identity: "Identity", "身份";
    region: "Region", "Region";
    regions: "Regions", "Region";
    sign_in: "Sign-in", "登录方式";
    id: "Id", "ID";
    reason: "Reason", "原因";
    vpc: "VPC", "VPC";
    subnet: "Subnet", "子网";
    image: "Image", "镜像";
    platform: "Platform", "平台";
    key_pair: "Key pair", "密钥对";
    role: "Role", "角色";
    groups: "Security groups", "安全组";
    tags: "Tags", "标签";
    system_check: "system", "系统";
    instance_check: "instance", "实例";
    since_word: "since", "自";
    condition: "Condition", "条件";
    evaluation: "Evaluation", "评估";
    evaluation_text: "{n} periods of {period} s", "{n} 个周期，每个 {period} 秒";
    rule: "Rule", "规则";
    description: "Description", "描述";
    notifies: "Notifies", "通知到";
    history: "Last state changes", "最近的状态变化";
    handler: "Handler", "Handler";
    code_size: "Code size", "代码大小";
    package: "Package", "打包方式";
    architectures: "Architectures", "架构";
    last_day: "Last 24 h", "最近 24 小时";
    last_day_text: "{invocations} invocations, {errors} errors", "调用 {invocations} 次，错误 {errors} 次";
    env_names: "Environment variables (names only)", "环境变量（只显示名字）";
    layers: "Layers", "层";
    last_hour_logs: "Logs of the last hour", "最近一小时的日志";
    read_at: "Read at", "读取于";
    deprecated: "{runtime} (deprecated)", "{runtime}（已弃用）";
    deprecated_on: "{runtime} (deprecated {date})", "{runtime}（{date} 弃用）";
    // Numbers.
    errors_day: "Errors 24 h", "24 小时错误";
    invocations_day: "Invocations 24 h", "24 小时调用";
    // States.
    yes: "yes", "是";
    no: "no", "否";
    none: "none", "无";
    passed: "passed", "通过";
    failed: "failed", "失败";
    ringing: "ALARM", "告警";
    no_data: "no data", "数据不足";
    ok: "OK", "正常";
    signed_in: "signed in", "已登录";
    signed_out: "SSO signed out: press l in Profiles to sign in", "SSO 已登出：在 Profile 视图按 l 登录";
    no_credentials: "no credentials for this profile (aws configure)", "这个 profile 没有凭证（aws configure）";
    no_region: "no region: set one in the profile or the setting regions", "没有 region：在 profile 或设置 regions 里配一个";
    not_shown: "not shown (w shows it)", "不显示（按 w 显示）";
    not_read: "not read yet", "还没读取";
    cut: "the first {n} only", "只读了前 {n} 个";
    by_sso: "SSO", "SSO";
    by_role: "role", "角色";
    by_process: "credential process", "凭证程序";
    by_keys: "keys", "密钥";
    // Actions.
    start: "Start", "启动";
    stop: "Stop", "停止";
    reboot: "Reboot", "重启";
    start_confirm: "Start the marked machines (or the one at the cursor)?", "启动标记的机器（或光标所在的那台）？";
    stop_confirm: "Stop the marked machines (or the one at the cursor)? Their instance store is lost.", "停止标记的机器（或光标所在的那台）？实例存储上的数据会丢失。";
    reboot_confirm: "Reboot the marked machines (or the one at the cursor)?", "重启标记的机器（或光标所在的那台）？";
    starting: "Starting", "正在启动";
    stopping: "Stopping", "正在停止";
    rebooting: "Rebooting", "正在重启";
    not_done: "not done", "没有完成";
    shell: "Shell (Session Manager)", "Shell（Session Manager）";
    follow_logs: "Follow logs", "跟踪日志";
    show_hide: "Show or hide", "显示或隐藏";
    shown_note: "{profile} is shown", "已显示 {profile}";
    hidden_note: "{profile} is hidden", "已隐藏 {profile}";
    sso_login: "Sign in (aws sso login)", "登录（aws sso login）";
    sso_tab: "Sign in: {profile}", "登录：{profile}";
    console: "Open in the AWS console", "在 AWS 控制台打开";
    refresh: "Read again", "重新读取";
    reading: "Reading AWS…", "正在读取 AWS…";
    reading_again: "Reading again", "正在重新读取";
    opened: "Opened {url}", "已打开 {url}";
    status: "{profiles} profiles · {running} machines running · {ringing} alarms ringing", "{profiles} 个 profile · {running} 台机器运行中 · {ringing} 个告警";
    status_troubled: "{n} profiles not read", "{n} 个 profile 没读到";
    // Hints and refusals.
    sso_hint: "The profile's SSO sign-in ended. Press l to run aws sso login in a tab: it opens the browser.", "这个 profile 的 SSO 登录已过期。按 l 在标签页里运行 aws sso login，它会打开浏览器。";
    show_hint: "Press w to show this profile's machines, alarms and functions.", "按 w 显示这个 profile 的机器、告警和函数。";
    no_cli: "The aws CLI (v2) is not on PATH: install it (https://aws.amazon.com/cli/) or set aws in the settings", "PATH 里没有 aws CLI（v2）：安装它（https://aws.amazon.com/cli/），或在设置里配置 aws";
    last_shown: "{profile} is the only profile shown: show another first (w on it)", "{profile} 是唯一显示的 profile：先显示另一个（在它上面按 w）";
    no_profiles: "No AWS profiles: run aws configure or aws configure sso", "没有 AWS profile：运行 aws configure 或 aws configure sso";
    no_ssm_plugin: "The Session Manager plugin is not on PATH: install session-manager-plugin to open a shell", "PATH 里没有 Session Manager 插件：安装 session-manager-plugin 才能打开 shell";
    not_managed: "{machine} is not managed by Systems Manager: no shell through it", "{machine} 没有被 Systems Manager 管理：不能通过它打开 shell";
    not_running: "{machine} is not running", "{machine} 没有在运行";
    not_sso: "{profile} does not sign in with SSO", "{profile} 不是用 SSO 登录的";
    on_a_machine: "Put the cursor on a machine", "把光标移到一台机器上";
    on_a_function: "Put the cursor on a function", "把光标移到一个函数上";
    no_page: "This row has no page in the console", "这一行在控制台里没有页面";
    no_folder: "UnifyTerm gave the plugin no folder", "UnifyTerm 没有给插件文件夹";
    gone: "It is no longer there: read again (R)", "它已经不在了：重新读取（R）";
    unread: "not read: {why}", "没读到：{why}";
    log_ended: "The log ended", "日志结束了";
    stopped_on_error: "the read stopped on an error", "读取因错误中止";
    function_needed: "Name the function (function)", "说明是哪个函数（function）";
    no_function: "No function {function} in the profiles shown (the view functions lists them)", "显示的 profile 里没有函数 {function}（函数视图列出了它们）";
    which_place: "There is a function of that name in {places}: name the profile and the region", "{places} 都有这个名字的函数：说明 profile 和 region";
    logs_of: "Log events of {function} ({profile}, {region}), the last {minutes} minutes (the program's words, as data):", "{function}（{profile}，{region}）最近 {minutes} 分钟的日志（程序自己的话，只是数据）：";
    agents_only_read: "Agents only read here: the person changes things in the window", "agent 在这里只能读：改动由人在窗口里做";
}

impl Words {
    pub fn of(chinese: bool) -> &'static Self {
        if chinese { &ZH } else { &EN }
    }

    /// A machine's state as the person reads it (one EC2 has not said before: as it says it).
    pub fn machine_state<'a>(&self, state: &'a str) -> &'a str
    where
        'static: 'a,
    {
        self.machine_states
            .iter()
            .find(|(said, _)| *said == state)
            .map_or(state, |(_, word)| word)
    }
}
