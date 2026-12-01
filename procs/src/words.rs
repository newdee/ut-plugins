//! What the plugin says, in Chinese or English.

#[derive(Debug)]
pub struct Words {
    pub title: &'static str,
    pub view: &'static str,
    /// The filters, in order: all, the person's own, the ones using much.
    pub filters: [&'static str; 3],
    pub name: &'static str,
    pub pid: &'static str,
    pub cpu: &'static str,
    pub memory: &'static str,
    pub user: &'static str,
    pub started: &'static str,
    pub load: &'static str,
    pub high_cpu: &'static str,
    pub big_memory: &'static str,
    pub end: &'static str,
    pub end_confirm: &'static str,
    pub force: &'static str,
    pub force_confirm: &'static str,
    pub ended: &'static str,
    pub failed_some: &'static str,
    pub not_ours: &'static str,
    pub gone: &'static str,
    pub processes: &'static str,
    pub memory_word: &'static str,
    // Details.
    pub path: &'static str,
    pub parent: &'static str,
    pub status: &'static str,
    pub disk: &'static str,
    pub cpu_cores: &'static str,
    pub command_line: &'static str,
}

const ZH: Words = Words {
    title: "进程",
    view: "进程",
    filters: ["全部", "我的进程", "占资源"],
    name: "名称",
    pid: "PID",
    cpu: "CPU",
    memory: "内存",
    user: "用户",
    started: "启动",
    load: "负载",
    high_cpu: "高 CPU",
    big_memory: "大内存",
    end: "结束",
    end_confirm: "结束这些进程？",
    force: "强制结束",
    force_confirm: "强制结束这些进程？它们没有机会保存。",
    ended: "已结束",
    failed_some: "个没有结束",
    not_ours: "这是 UnifyTerm 自己或它的上级进程，不结束",
    gone: "这个进程已经不在了",
    processes: "个进程",
    memory_word: "内存",
    path: "路径",
    parent: "父进程",
    status: "状态",
    disk: "读 / 写",
    cpu_cores: "CPU（以单核计）",
    command_line: "命令行",
};

const EN: Words = Words {
    title: "Processes",
    view: "Processes",
    filters: ["All", "Mine", "Busy"],
    name: "Name",
    pid: "PID",
    cpu: "CPU",
    memory: "Memory",
    user: "User",
    started: "Started",
    load: "Load",
    high_cpu: "high CPU",
    big_memory: "big memory",
    end: "End",
    end_confirm: "End these processes?",
    force: "Force end",
    force_confirm: "Force these processes to end? They get no chance to save.",
    ended: "Ended",
    failed_some: "did not end",
    not_ours: "that is UnifyTerm itself or one above it: not ended",
    gone: "that process is gone",
    processes: "processes",
    memory_word: "memory",
    path: "Path",
    parent: "Parent",
    status: "Status",
    disk: "Read / written",
    cpu_cores: "CPU (of one core)",
    command_line: "Command line",
};

impl Words {
    #[must_use]
    pub fn of(chinese: bool) -> &'static Self {
        if chinese { &ZH } else { &EN }
    }
}
