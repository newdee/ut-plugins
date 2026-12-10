//! What the plugin says, in Chinese or English: each word once, English then Chinese.

macro_rules! words {
    ($($(#[$doc:meta])* $name:ident: $en:expr, $zh:expr;)*) => {
        #[derive(Debug)]
        pub struct Words {
            /// The jobs' filters, in order: all, the last run failed, running now, stopped.
            pub job_filters: [&'static str; 4],
            /// The runs' filters, in order: all, failed, running.
            pub run_filters: [&'static str; 3],
            $($(#[$doc])* pub $name: &'static str,)*
        }

        const EN: Words = Words {
            job_filters: ["All", "Failed", "Running now", "Stopped"],
            run_filters: ["All", "Failed", "Running"],
            $($name: $en,)*
        };

        const ZH: Words = Words {
            job_filters: ["全部", "失败", "正在执行", "已停止"],
            run_filters: ["全部", "失败", "执行中"],
            $($name: $zh,)*
        };
    };
}

words! {
    title: "Scheduled jobs", "定时任务";
    admins: "Admins", "调度中心";
    admin: "Admin", "调度中心";
    jobs: "Jobs", "任务";
    job: "Job", "任务";
    runs: "Runs", "执行记录";
    job_runs: "Runs of the job", "任务的执行记录";
    executor: "Executor", "执行器";
    executors: "Executors", "执行器";
    // Columns and fields.
    name: "Name", "名称";
    address: "Address", "地址";
    address_hint: "http://host:8080/xxl-job-admin", "http://host:8080/xxl-job-admin";
    user: "User", "用户";
    password: "Password", "密码";
    description: "Description", "描述";
    id: "Id", "ID";
    schedule: "Schedule", "调度";
    state: "State", "状态";
    last_run: "Last run", "上次执行";
    result: "Result", "结果";
    next_run: "Next run", "下次执行";
    handler: "Handler", "JobHandler";
    owner: "Owner", "负责人";
    when: "When", "调度时间";
    trigger: "Trigger", "调度结果";
    handle: "Handle", "执行结果";
    handle_message: "Handle message", "执行备注";
    took: "Took", "耗时";
    retries: "Retries", "失败重试";
    alarm: "Alarm", "告警";
    appname: "App name", "AppName";
    route: "Route strategy", "路由策略";
    block: "Block strategy", "阻塞处理策略";
    misfire: "Misfire strategy", "调度过期策略";
    glue: "Glue type", "运行模式";
    children: "Child jobs", "子任务";
    alarm_mail: "Alarm mail", "报警邮件";
    timeout: "Timeout", "任务超时";
    parameter: "Parameter", "任务参数";
    /// In what agents read, in place of a job's parameter.
    parameter_hidden: "‹parameter›", "‹任务参数›";
    cut_short: "Read", "读取";
    cut: "the first 2,000 jobs or runs only", "只读了前 2000 个任务或执行记录";
    // States and results.
    scheduled: "running", "运行中";
    stopped: "stopped", "已停止";
    waiting: "waiting", "等待中";
    running: "running", "执行中";
    succeeded: "success", "成功";
    failed: "failed", "失败";
    triggered: "triggered", "已调度";
    timed_out: "timed out", "超时";
    alarm_sent: "sent", "已告警";
    alarm_failed: "failed to send", "告警失败";
    online_n: "{n} online", "{n} 个在线";
    offline: "none online", "无在线机器";
    by_hand_n: "{n} written by hand", "{n} 个手动录入";
    failing: "failing: {why}", "出错：{why}";
    read_at: "read {when}", "读取于 {when}";
    read_at_cut: "read {when}; the first 2,000 jobs or runs only", "读取于 {when}；只读了前 2000 个任务或执行记录";
    not_read: "not read yet", "尚未读取";
    jobs_n: "{n} jobs", "{n} 个任务";
    failing_admins: "Failing", "出错";
    none: "none", "无";
    // Details.
    addresses_heading: "Executor addresses online", "在线的执行器地址";
    addresses_by_hand: "Executor addresses (written by hand: whether they are up is not known)", "执行器地址（手动录入：不知道是否在线）";
    recent_heading: "Last runs", "最近执行";
    trigger_heading: "Trigger", "调度日志";
    log_heading: "Log", "执行日志";
    log_cut: "(the log is longer: the first 1 MiB is shown)", "（日志更长：只显示前 1 MiB）";
    log_unread: "The log could not be read: {why}", "读不到日志：{why}";
    log_empty: "(the log is empty)", "（日志为空）";
    no_log: "(no log: the run was not handed to an executor)", "（没有日志：这次没有交给执行器）";
    // Actions.
    run: "Run once", "执行一次";
    run_title: "Run the job once", "执行一次任务";
    run_confirm: "Run this job once, now, with this parameter?", "现在用这个参数执行一次这个任务？";
    parameter_hint: "Empty: the job's saved parameter", "留空：使用任务保存的参数";
    address_once: "Executor address", "机器地址";
    address_once_hint: "Empty: the job's route strategy chooses", "留空：按任务的路由策略选择";
    ran: "{job} was run once on {on} ({admin})", "{job} 已在 {on} 执行一次（{admin}）";
    on_route: "the executor its route strategy chooses ({route})", "路由策略选择的执行器（{route}）";
    on_a_job: "Choose a job", "请选中一个任务";
    page: "Open in the admin", "在调度中心打开";
    opened: "Opened {url}", "已打开 {url}";
    refresh: "Read again", "重新读取";
    reading_again: "Reading again", "正在重新读取";
    // The admins' list.
    added: "Added", "已添加";
    changed: "Changed", "已修改";
    removed: "Removed", "已删除";
    taken: "An admin of that name is there already", "已有同名的调度中心";
    in_settings: "It is named in the settings: change it there", "它写在设置里：请在设置里修改";
    field_refused: "That cannot be kept ({field})", "这个值不能保存（{field}）";
    setting_refused: "An admin in the settings cannot be used ({name}: {field})", "设置里的一个调度中心不能用（{name}：{field}）";
    setting_twice: "Two admins in the settings are named {name}: the first is used", "设置里有两个调度中心叫 {name}：使用第一个";
    no_folder: "UnifyTerm gave the plugin no folder to keep the list in", "UnifyTerm 没有给插件保存列表的文件夹";
    // Failures.
    gone: "It is no longer there: read again", "它已经不在了：请重新读取";
    busy: "The admin is still answering another request", "调度中心还在回答另一个请求";
    no_admin: "No admin named {name}", "没有叫 {name} 的调度中心";
    no_admins: "No admin is set up: add one in the view Admins", "还没有调度中心：在“调度中心”视图里添加";
    which_admin: "There is more than one admin: name one", "有多个调度中心：请指定一个";
    secret_gone: "The password kept for it is gone: set it again", "保存的密码不见了：请重新设置";
    secret_unread: "The password could not be read", "读不到保存的密码";
    env_unset: "The environment variable {name} is not set", "环境变量 {name} 没有设置";
    agents_only_read: "Agents only read here (and run a job through jobs_run, when the person says yes)", "agent 在这里只能读（经用户同意后可用 jobs_run 执行任务）";
    // Tools.
    run_needed: "Give the run's id", "请给出执行记录的 ID";
    job_needed: "Give the job's id", "请给出任务的 ID";
    no_job: "No job {job} on that admin", "这个调度中心上没有任务 {job}";
    log_of: "The log of run {run} on {admin} (the program's own words):", "{admin} 上执行记录 {run} 的日志（程序自己的输出）：";
    no_parameter: "(none)", "（无）";
    saved_parameter: "{parameter} (its saved parameter)", "{parameter}（任务保存的参数）";
    parameter_too_long: "The parameter has {n} characters; XXL-Job keeps at most {most} (a run's executor_param)", "参数有 {n} 个字符；XXL-Job 最多保存 {most} 个（执行记录的 executor_param）";
    log_not_read: "Run {run} is not among the runs read (those of the last {hours} hours, the setting runs_hours): the log is given for those only, so that the parameter it was run with can be hidden", "执行记录 {run} 不在已读取的记录里（最近 {hours} 小时，设置 runs_hours）：只给这些记录的日志，以便隐藏它运行时用的参数";
    run_question: "An agent asks to run the job \"{job}\" (id {id}, handler {handler}) once, now, on the admin {admin}, with the parameter: {parameter}. Allow it?", "有 agent 请求现在在调度中心 {admin} 上执行一次任务“{job}”（ID {id}，JobHandler {handler}），参数：{parameter}。允许吗？";
    run_declined: "The person said no", "用户拒绝了";
    cannot_ask: "The person cannot be asked here, so nothing was run", "这里无法询问用户，所以没有执行";
}

impl Words {
    pub fn of(chinese: bool) -> &'static Self {
        if chinese { &ZH } else { &EN }
    }
}
