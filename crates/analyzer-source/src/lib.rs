use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::Arc};
use thiserror::Error;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Qq,
    Wechat,
    Mock,
}

impl Platform {
    pub fn label(self) -> &'static str {
        match self {
            Self::Qq => "QQ",
            Self::Wechat => "微信",
            Self::Mock => "模拟",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub platform: Platform,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    Group,
    Direct,
}

pub struct ChatData {
    pub accounts: Vec<Account>,
    pub conversations: Vec<Conversation>,
    pub messages: Vec<Arc<Message>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Conversation {
    pub id: String,
    pub account_id: String,
    pub platform: Platform,
    pub name: String,
    pub kind: ConversationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub platform: Platform,
    pub account_id: String,
    pub latest_ms: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub struct SenderScope {
    pub platform: Platform,
    pub account_id: String,
    pub sender_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AttachmentRef {
    #[serde(default)]
    pub data_base64: Option<Arc<str>>,
    #[serde(default)]
    pub thumbnail_base64: Option<Arc<str>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text {
        text: String,
    },
    Image {
        attachment: AttachmentRef,
        #[serde(default)]
        caption: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Text {
        text: String,
    },
    Image {
        attachment: AttachmentRef,
        #[serde(default)]
        caption: Option<String>,
    },
    Mixed {
        parts: Vec<ContentPart>,
    },
    System {
        text: String,
    },
    Unsupported {
        original_type: String,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Message {
    pub id: String,
    pub source: Platform,
    pub account_id: String,
    pub conversation_id: String,
    pub sender_id: String,
    pub sender_name: String,
    pub timestamp_ms: i64,
    pub content: Content,
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub is_self: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Scope {
    pub platform: Platform,
    pub account_id: String,
    pub conversation_id: String,
}

impl Conversation {
    pub fn scope(&self) -> Scope {
        Scope {
            platform: self.platform,
            account_id: self.account_id.clone(),
            conversation_id: self.id.clone(),
        }
    }
}

impl Message {
    pub fn scope(&self) -> Scope {
        Scope {
            platform: self.source,
            account_id: self.account_id.clone(),
            conversation_id: self.conversation_id.clone(),
        }
    }

    pub fn order_key(&self) -> (i64, Platform, &str, &str, &str) {
        (
            self.timestamp_ms,
            self.source,
            &self.account_id,
            &self.conversation_id,
            &self.id,
        )
    }

    pub fn text_parts(&self) -> impl Iterator<Item = &str> {
        let standalone = match &self.content {
            Content::Text { text } | Content::System { text } => Some(text.as_str()),
            Content::Image { caption, .. } => caption.as_deref(),
            _ => None,
        };
        let mixed = match &self.content {
            Content::Mixed { parts } => parts.as_slice(),
            _ => &[],
        };
        standalone
            .into_iter()
            .chain(mixed.iter().filter_map(|part| match part {
                ContentPart::Text { text } => Some(text.as_str()),
                ContentPart::Image { caption, .. } => caption.as_deref(),
            }))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Position {
    pub timestamp_ms: i64,
    pub scope: Scope,
    pub id: String,
}

impl From<&Message> for Position {
    fn from(message: &Message) -> Self {
        Self {
            timestamp_ms: message.timestamp_ms,
            scope: message.scope(),
            id: message.id.clone(),
        }
    }
}

impl Position {
    pub fn order_key(&self) -> (i64, Platform, &str, &str, &str) {
        (
            self.timestamp_ms,
            self.scope.platform,
            &self.scope.account_id,
            &self.scope.conversation_id,
            &self.id,
        )
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Query {
    pub platforms: Vec<Platform>,
    pub account_id: Option<String>,
    pub account_platform: Option<Platform>,
    pub kinds: Vec<ConversationKind>,
    pub scopes: Vec<Scope>,
    pub sender_ids: Vec<String>,
    pub senders: Vec<SenderScope>,
    pub start_time_ms: Option<i64>,
    pub end_time_ms: Option<i64>,
    pub limit: u32,
    pub include_text: bool,
    pub include_images: bool,
    pub include_system: bool,
    pub include_keywords: Vec<String>,
    pub exclude_keywords: Vec<String>,
    pub include_self: bool,
    pub since_last: bool,
    pub after: Option<Position>,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            platforms: vec![],
            account_id: None,
            account_platform: None,
            kinds: vec![],
            scopes: vec![],
            sender_ids: vec![],
            senders: vec![],
            start_time_ms: None,
            end_time_ms: None,
            limit: 500,
            include_text: true,
            include_images: false,
            include_system: false,
            include_keywords: vec![],
            exclude_keywords: vec![],
            include_self: true,
            since_last: false,
            after: None,
        }
    }
}

impl Query {
    pub fn validate(&self) -> Result<(), SourceError> {
        if self.limit == 0 || self.limit > 20_000 {
            return Err(SourceError::Filter("消息条数应在 1 至 20000 之间".into()));
        }
        if matches!((self.start_time_ms, self.end_time_ms), (Some(start), Some(end)) if start > end)
        {
            return Err(SourceError::Filter("开始时间晚于结束时间".into()));
        }
        if !self.include_text && !self.include_system && !self.include_images {
            return Err(SourceError::Filter("请至少选择一种消息类型".into()));
        }
        Ok(())
    }

    pub fn matching_content(&self, content: &Content) -> bool {
        match content {
            Content::Text { .. } => self.include_text,
            Content::Image { caption, .. } => {
                self.include_images || (self.include_text && caption.is_some())
            }
            Content::Mixed { parts } => parts.iter().any(|part| match part {
                ContentPart::Text { .. } => self.include_text,
                ContentPart::Image { caption, .. } => {
                    self.include_images || (self.include_text && caption.is_some())
                }
            }),
            Content::System { .. } => self.include_system,
            Content::Unsupported { .. } => false,
        }
    }

    pub fn matches_scope(&self, scope: &Scope, kind: ConversationKind) -> bool {
        (self.platforms.is_empty() || self.platforms.contains(&scope.platform))
            && self
                .account_id
                .as_ref()
                .is_none_or(|account| account == &scope.account_id)
            && self
                .account_platform
                .is_none_or(|platform| platform == scope.platform)
            && (self.scopes.is_empty() || self.scopes.contains(scope))
            && (self.kinds.is_empty() || self.kinds.contains(&kind))
    }

    pub fn message_filter(&self) -> impl Fn(&Message, ConversationKind) -> bool + '_ {
        let words = |values: &[String]| {
            values
                .iter()
                .filter(|value| !value.is_empty())
                .map(|value| value.to_lowercase())
                .collect::<Vec<_>>()
        };
        let includes = words(&self.include_keywords);
        let excludes = words(&self.exclude_keywords);
        move |message, kind| {
            if !self.matches_scope(&message.scope(), kind)
                || (!self.sender_ids.is_empty() && !self.sender_ids.contains(&message.sender_id))
                || (!self.senders.is_empty()
                    && !self.senders.iter().any(|sender| {
                        sender.platform == message.source
                            && sender.account_id == message.account_id
                            && sender.sender_id == message.sender_id
                    }))
                || (!self.include_self && message.is_self)
                || !self.matching_content(&message.content)
                || self
                    .after
                    .as_ref()
                    .is_some_and(|after| message.order_key() <= after.order_key())
            {
                return false;
            }
            if includes.is_empty() && excludes.is_empty() {
                return true;
            }
            let text = message
                .text_parts()
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            (includes.is_empty() || includes.iter().any(|term| text.contains(term)))
                && !excludes.iter().any(|term| text.contains(term))
        }
    }
}

#[derive(Debug, Error)]
pub enum SourceError {
    #[error("数据格式不兼容：{0}")]
    Format(String),
    #[error("无法读取数据：{0}")]
    Read(String),
    #[error("筛选条件错误：{0}")]
    Filter(String),
}

#[derive(Clone, Debug, Serialize)]
pub struct SourceStatus {
    pub label: String,
    pub message_count: u64,
    pub attachments: bool,
}

pub struct MessagePage {
    pub messages: Vec<Arc<Message>>,
    pub next_before: Option<Position>,
}

#[async_trait]
pub trait ChatSource: Send + Sync {
    fn detect(&self) -> SourceStatus;
    fn accounts(&self) -> &[Account];
    fn conversations(&self) -> &[Conversation];
    fn members(&self, scopes: &[Scope]) -> Result<Vec<Member>, SourceError>;
    async fn query(
        &self,
        query: &Query,
        before: Option<&Position>,
        page_size: usize,
    ) -> Result<MessagePage, SourceError>;
    fn read_attachment(&self, attachment: &AttachmentRef) -> AttachmentRef;
}

pub fn unique_members(messages: impl Iterator<Item = Arc<Message>>) -> Vec<Member> {
    let mut seen = HashSet::new();
    let mut members = messages
        .filter_map(|message| {
            seen.insert((
                message.source,
                message.account_id.clone(),
                message.sender_id.clone(),
            ))
            .then(|| Member {
                id: message.sender_id.clone(),
                name: message.sender_name.clone(),
                platform: message.source,
                account_id: message.account_id.clone(),
                latest_ms: message.timestamp_ms,
            })
        })
        .collect::<Vec<_>>();
    members.sort_by(|left, right| {
        right
            .latest_ms
            .cmp(&left.latest_ms)
            .then(left.name.cmp(&right.name))
            .then(left.id.cmp(&right.id))
    });
    members
}
