//! What the plugin says, in the person's language (UnifyTerm's `locale`): Chinese for `zh…`,
//! English otherwise.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Words {
    pub title: &'static str,
    pub view: &'static str,
    /// In the order of [`crate::inbox::Filter`].
    pub filters: [&'static str; 4],
    pub reply: &'static str,
    pub reply_confirm: &'static str,
    pub refresh: &'static str,
    pub me: &'static str,
    pub external: &'static str,
    pub bot: &'static str,
    pub syncing: &'static str,
    pub synced: &'static str,
    pub sent: &'static str,
    pub refreshing: &'static str,
    /// A send that took too long may still have gone.
    pub send_unsure: &'static str,
    pub signed_out: &'static str,
    /// After the author of a message an agent sent.
    pub by_agent: &'static str,
    /// The tag of a chat with an agent's draft.
    pub draft: &'static str,
}

impl Words {
    pub const ZH: Self = Self {
        title: "飞书",
        view: "消息",
        filters: ["全部", "未读", "群聊", "单聊"],
        reply: "回复",
        reply_confirm: "以你的身份把这条回复发到飞书？",
        refresh: "刷新",
        me: "我",
        external: "外部",
        bot: "机器人",
        syncing: "正在同步飞书…",
        synced: "已同步",
        sent: "已发送",
        refreshing: "正在刷新",
        send_unsure: "发送超时，可能已经发出：先在会话里确认，再决定是否重发",
        signed_out: "飞书没有登录：在终端运行 lark-cli auth login",
        by_agent: "agent 代发",
        draft: "草稿",
    };

    pub const EN: Self = Self {
        title: "Feishu",
        view: "Chats",
        filters: ["All", "Unread", "Groups", "Direct"],
        reply: "Reply",
        reply_confirm: "Send this reply to Feishu as you?",
        refresh: "Refresh",
        me: "Me",
        external: "external",
        bot: "bot",
        syncing: "Syncing Feishu…",
        synced: "Synced",
        sent: "Sent",
        refreshing: "Refreshing",
        send_unsure: "The send timed out and may have gone: look in the chat before sending again",
        signed_out: "Not signed in to Feishu: run lark-cli auth login in a terminal",
        by_agent: "sent by an agent",
        draft: "draft",
    };

    pub fn for_locale(locale: &str) -> &'static Self {
        if locale.to_ascii_lowercase().starts_with("zh") {
            &Self::ZH
        } else {
            &Self::EN
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_for_zh_english_otherwise() {
        assert_eq!(Words::for_locale("zh-CN").title, "飞书");
        assert_eq!(Words::for_locale("ZH_tw").title, "飞书");
        assert_eq!(Words::for_locale("en").title, "Feishu");
        assert_eq!(Words::for_locale("").title, "Feishu");
    }
}
