//! What the plugin says, in Chinese or English: each word once, English then Chinese.

macro_rules! words {
    ($($(#[$doc:meta])* $name:ident: $en:expr, $zh:expr;)*) => {
        #[derive(Debug)]
        pub struct Words {
            /// The topics' filters, in order: all, lagging, no consumers, internal.
            pub topic_filters: [&'static str; 4],
            /// The groups' filters, in order: all, lagging, empty, rebalancing.
            pub group_filters: [&'static str; 4],
            $($(#[$doc])* pub $name: &'static str,)*
        }

        const EN: Words = Words {
            topic_filters: ["All", "Lagging", "No consumers", "Internal"],
            group_filters: ["All", "Lagging", "Empty", "Rebalancing"],
            $($name: $en,)*
        };

        const ZH: Words = Words {
            topic_filters: ["全部", "落后", "无人消费", "内部"],
            group_filters: ["全部", "落后", "空闲", "重平衡中"],
            $($name: $zh,)*
        };
    };
}

words! {
    title: "Message queues", "消息队列";
    connections: "Connections", "连接";
    connection: "Connection", "连接";
    topics: "Topics", "主题";
    topic: "Topic", "主题";
    queues: "Queues", "队列";
    groups: "Groups", "消费组";
    messages: "Messages", "消息";
    /// The charts' y axis.
    messages_word: "messages", "条消息";
    // Columns and fields.
    name: "Name", "名称";
    kind: "Kind", "类型";
    partitions: "Partitions", "分区";
    backlog: "Backlog", "积压";
    rate_in: "In/s", "写入/秒";
    rate_out: "Out/s", "消费/秒";
    lag: "Lag", "落后";
    largest_lag: "Largest lag", "最大落后";
    state: "State", "状态";
    members: "Members", "成员";
    trend: "Trend", "趋势";
    partition: "Partition", "分区";
    offset: "Offset", "偏移";
    end: "end", "末尾";
    time: "Time", "时间";
    key: "Key", "键";
    size: "Size", "大小";
    headers: "Headers", "头部";
    engine: "Engine", "引擎";
    address: "Address", "地址";
    address_hint: "Kafka host:9092,host:9092 · RabbitMQ http://host:15672 · RocketMQ name server host:9876", "Kafka 填 host:9092,host:9092 · RabbitMQ 填 http://host:15672 · RocketMQ 填 name server host:9876";
    user: "User", "用户";
    user_hint: "Kafka SASL user · RabbitMQ user · RocketMQ access key", "Kafka 的 SASL 用户 · RabbitMQ 用户 · RocketMQ 的 access key";
    password: "Password", "密码";
    mechanism: "SASL", "SASL";
    mechanism_hint: "Kafka only", "仅 Kafka";
    vhost: "Virtual host", "虚拟主机";
    vhost_hint: "RabbitMQ only; empty: every one the user sees", "仅 RabbitMQ；留空：该用户能看到的全部";
    took: "Read in", "读取耗时";
    ready: "Ready", "待投递";
    unacked: "Unacked", "未确认";
    consumers: "Consumers", "消费者";
    redelivered: "Redelivered", "重新投递过";
    yes: "yes", "是";
    none: "none", "无";
    unknown: "unknown", "未知";
    // Kinds of rows.
    topic_kind: "topic", "主题";
    queue_kind: "queue", "队列";
    internal_kind: "internal", "内部";
    vhost_kind: "vhost", "虚拟主机";
    // Trends.
    rising: "rising", "上升";
    falling: "falling", "下降";
    flat: "flat", "平稳";
    // Numbers above the tables.
    failing: "Failing", "失败";
    lagging: "Lagging", "落后";
    empty: "Empty", "空闲";
    rebalancing: "Rebalancing", "重平衡中";
    // Details.
    partitions_heading: "Partitions:", "分区：";
    offsets: "offsets", "偏移";
    leader: "leader", "leader";
    readers_heading: "Groups that read it:", "读取它的消费组：";
    offsets_heading: "Where it is:", "消费位置：";
    members_heading: "Members:", "成员：";
    cut_short: "cut", "已截断";
    cut: "More than 2,000 topics or groups: the rest are not shown", "主题或消费组超过 2000 个：其余未显示";
    // Actions.
    peek: "Peek at the last messages", "查看最近的消息";
    peek_requeue: "Peek (RabbitMQ: the next messages, taken and put back)", "查看消息（RabbitMQ：下一批消息，取出再放回）";
    requeue_confirm: "Read the messages? On RabbitMQ this takes the next ones to be delivered and puts them back: they come back marked redelivered and may change order", "读取消息？在 RabbitMQ 上会取出下一批待投递的消息再放回：消息会被标为重新投递，顺序可能改变";
    readers: "Its consumer groups", "它的消费组";
    terminal: "The engine's own tool", "引擎自带工具";
    refresh: "Read again", "重新读取";
    // Notes.
    reading: "reading…", "读取中…";
    /// A connection's state, before why.
    failing_state: "failing", "失败";
    reading_again: "Reading again", "正在重新读取";
    rabbit_use_requeue: "On RabbitMQ a peek takes the messages and puts them back (marked redelivered): press P to do it", "在 RabbitMQ 上查看消息会先取出再放回（标为重新投递）：要这样做请按 P";
    /// `{count}` `{messages}` of `{topic}`.
    peeked: "{count} {messages} of {topic}", "{topic} 的 {count} {messages}";
    /// `{count}` `{messages}` of `{topic}`, the next to be delivered (RabbitMQ).
    peeked_next: "{count} {messages} next to be delivered from {topic} (put back, marked redelivered)", "{topic} 下一批待投递的 {count} {messages}（已放回，标为重新投递）";
    message_one: "message", "条消息";
    messages_many: "messages", "条消息";
    no_readers: "No group reads it", "没有消费组读取它";
    on_a_topic: "Put the cursor on a topic or a queue", "请把光标放在主题或队列上";
    /// `{url}`.
    opened: "Opened {url}", "已打开 {url}";
    topic_one: "topic", "个主题";
    topics_many: "topics", "个主题";
    group_lagging_one: "group lagging", "个消费组落后";
    groups_lagging_many: "groups lagging", "个消费组落后";
    failed: "failed", "个失败";
    // Connections.
    added: "Added", "已添加";
    changed: "Changed", "已修改";
    removed: "Removed", "已删除";
    taken: "A connection has that name", "已有同名连接";
    name_needed: "A name is needed", "需要名称";
    in_settings: "Named in the settings: change it there", "这个连接写在设置里：请在设置里修改";
    gone: "It is gone: read again", "已经不在了：请重新读取";
    no_folder: "UnifyTerm gave no folder to keep it in", "UnifyTerm 没有提供保存数据的文件夹";
    /// `{engine}`.
    bad_engine: "No engine {engine}: kafka, rabbitmq or rocketmq", "没有引擎 {engine}：可选 kafka、rabbitmq、rocketmq";
    /// `{tls}`.
    bad_tls: "No TLS {tls}: off, on or insecure", "没有 TLS 选项 {tls}：可选 off、on、insecure";
    /// `{mechanism}`.
    bad_mechanism: "No SASL mechanism {mechanism}: none, PLAIN, SCRAM-SHA-256 or SCRAM-SHA-512", "没有 SASL 机制 {mechanism}：可选 none、PLAIN、SCRAM-SHA-256、SCRAM-SHA-512";
    /// `{engine}`.
    not_an_address: "Not an address for {engine}: Kafka and RocketMQ take host:port (several split by , or ;), RabbitMQ http(s)://host:15672", "不是 {engine} 的地址：Kafka 和 RocketMQ 填 host:port（多个用 , 或 ; 分隔），RabbitMQ 填 http(s)://host:15672";
    /// `{name}`.
    no_connection: "No connection {name}", "没有连接 {name}";
    no_connections: "No connection: add one in the Message queues window, or name them in the setting connections", "没有连接：请在消息队列窗口里添加，或写在设置 connections 里";
    secret_gone: "The password's secret is gone from UnifyTerm: set the password again", "密码对应的 secret 已不在 UnifyTerm 里：请重新设置密码";
    secret_unread: "UnifyTerm did not give the password", "UnifyTerm 没有给出密码";
    /// `{name}`.
    env_unset: "The environment variable {name} is not set", "环境变量 {name} 未设置";
    busy: "The connection is busy: try again", "连接正忙：请稍后再试";
    setting_not_list: "The setting connections is not a list", "设置 connections 不是列表";
    /// `{n}`.
    setting_entry_bad: "Connection {n} in the settings", "设置里的第 {n} 个连接";
    /// `{name}`.
    setting_entry_twice: "The settings name {name} twice: the first is kept", "设置里有两个 {name}：只保留第一个";
    // Agents.
    agents_only_read: "Agents only read here", "agent 在这里只能读";
    rabbit_refused: "RabbitMQ is not peeked for agents: reading a queue takes the messages and puts them back (marked redelivered). The person can peek in the window", "不为 agent 查看 RabbitMQ 的消息：读取队列会先取出再放回（标为重新投递）。用户可以在窗口里查看";
    /// `{count}`, `{topic}`, `{connection}`, `{engine}`.
    peek_question: "An agent asks to read the last {count} messages of each partition of {topic} on {connection} ({engine}; nothing changes there). Messages may hold personal data. Allow it?", "有 agent 请求读取 {connection}（{engine}）上 {topic} 每个分区最近的 {count} 条消息（不会改动任何东西）。消息里可能有个人数据。允许吗？";
    peek_declined: "The person said no", "用户拒绝了";
    cannot_ask: "The person cannot be asked here, so nothing was read", "这里无法询问用户，所以没有读取";
}

impl Words {
    pub fn of(chinese: bool) -> &'static Self {
        if chinese { &ZH } else { &EN }
    }
}
