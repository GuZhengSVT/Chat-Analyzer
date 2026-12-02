mod native_db;
mod sqlite_snapshots;

pub use native_db::{NativeImport, NativeKind};

use analyzer_source::*;
use async_trait::async_trait;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufReader, Read},
    path::Path,
    sync::Arc,
};

pub const IMPORT_LIMIT: u64 = 48 * 1024 * 1024;
pub const EXCHANGE_APP_ID: i32 = 0x4348_414E;
const SQLITE_HEADER: &[u8] = b"SQLite format 3\0";
const QQ_HEADER: &[u8] = b"SQLite header 3\0";
const MOCK: &[u8] = include_bytes!("../../../fixtures/mock/sample.json");

#[derive(Deserialize)]
struct Exchange {
    format_version: u32,
    accounts: Vec<Account>,
    conversations: Vec<Conversation>,
    messages: Vec<Message>,
}

pub struct ImportedSource {
    accounts: Vec<Account>,
    conversations: Vec<Conversation>,
    group_kinds: HashMap<Scope, ConversationKind>,
    messages: Vec<Arc<Message>>,
    label: String,
    attachments: bool,
}

impl ImportedSource {
    pub fn mock() -> Result<Self, SourceError> {
        Self::from_reader("内置模拟群聊", MOCK)
    }

    pub fn from_path(path: &Path) -> Result<Self, SourceError> {
        let mut file = File::open(path).map_err(|err| SourceError::Read(err.kind().to_string()))?;
        if file
            .metadata()
            .map_err(|_| SourceError::Read("无法确定文件大小".into()))?
            .len()
            > IMPORT_LIMIT
        {
            return Err(SourceError::Read("导入文件超过 48 MiB".into()));
        }
        let mut header = [0; 20];
        let mut length = 0;
        while length < header.len() {
            let read = file
                .read(&mut header[length..])
                .map_err(|err| SourceError::Read(err.kind().to_string()))?;
            if read == 0 {
                break;
            }
            length += read;
        }
        if length >= 16 && header.starts_with(SQLITE_HEADER) {
            return Self::from_sqlite(path, header[18] == 2 || header[19] == 2);
        }
        if length >= 16 && header.starts_with(QQ_HEADER) {
            return Err(SourceError::Format(
                "检测到 QQ NT 原生数据库。手机本机原库可使用首页的「读取本机 QQ / 微信原库」，也可选取 QQBackup 结构化 SQLite 导出文件".into(),
            ));
        }
        let file = File::open(path).map_err(|err| SourceError::Read(err.kind().to_string()))?;
        Self::from_reader("JSON v1 导入", BufReader::new(file))
    }

    fn from_sqlite(path: &Path, uses_wal: bool) -> Result<Self, SourceError> {
        let path = path
            .canonicalize()
            .map_err(|_| SourceError::Read("找不到 SQLite 快照".into()))?;
        let parent = path.parent().unwrap_or(Path::new("."));
        let name = path
            .file_name()
            .ok_or_else(|| SourceError::Format("无效的 SQLite 路径".into()))?;
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut name = name.to_os_string();
            name.push(suffix);
            if parent.join(name).exists() {
                return Err(SourceError::Format(
                    "请先导出不带 WAL 或日志的完整独立 SQLite 快照".into(),
                ));
            }
        }
        // Immutable mode prevents SQLite from creating or updating journal/shared-memory files.
        let mut uri = String::from("file:");
        for byte in path.as_os_str().as_encoded_bytes() {
            match byte {
                b'/' | b'-' | b'_' | b'.' | b'~' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => {
                    uri.push(char::from(*byte))
                }
                _ => uri.push_str(&format!("%{byte:02X}")),
            }
        }
        uri.push_str("?immutable=1");
        let db = Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|_| SourceError::Format("SQLite 文件无法以只读方式打开".into()))?;
        db.pragma_update(None, "trusted_schema", false)
            .map_err(|_| SourceError::Format("无法验证 SQLite 设置".into()))?;
        let app_id: i32 = db
            .pragma_query_value(None, "application_id", |row| row.get(0))
            .map_err(|_| SourceError::Format("SQLite 文件损坏或仍加密".into()))?;
        if uses_wal {
            return Err(SourceError::Format(
                "检测到 WAL 模式。请先从已导出的数据库生成完整独立快照，再导入该快照".into(),
            ));
        }
        if app_id != EXCHANGE_APP_ID {
            let (label, exchange) = sqlite_snapshots::read(&db, &path)?;
            return Self::from_exchange(label, exchange);
        }
        let bytes = db
            .query_row(
                "SELECT payload FROM chat_analyzer_exchange WHERE id = 1 AND length(payload) <= ?1",
                [IMPORT_LIMIT as i64],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .map_err(|_| SourceError::Format("SQLite 交换记录缺失、超限或已损坏".into()))?;
        Self::from_reader("SQLite v1 交换快照", bytes.as_slice())
    }

    fn from_reader(label: &str, reader: impl Read) -> Result<Self, SourceError> {
        let exchange: Exchange =
            serde_json::from_reader(reader.take(IMPORT_LIMIT + 1)).map_err(|err| {
                SourceError::Format(format!(
                    "需选择 Chat Analyzer JSON v1 或支持的 SQLite 快照；本机加密库使用首页的原库读取入口（第 {} 行，第 {} 列）",
                    err.line(),
                    err.column()
                ))
            })?;
        Self::from_exchange(label, exchange)
    }

    fn from_exchange(label: &str, exchange: Exchange) -> Result<Self, SourceError> {
        if exchange.format_version != 1 {
            return Err(SourceError::Format("仅支持 format_version = 1".into()));
        }
        let mut account_keys = HashSet::new();
        for account in &exchange.accounts {
            validate_id(&account.id)?;
            if !account_keys.insert((account.platform, account.id.as_str())) {
                return Err(SourceError::Format("账号 ID 重复".into()));
            }
        }
        let mut group_kinds = HashMap::new();
        for conversation in &exchange.conversations {
            validate_id(&conversation.id)?;
            if !account_keys.contains(&(conversation.platform, conversation.account_id.as_str())) {
                return Err(SourceError::Format("会话引用了不存在的账号".into()));
            }
            if group_kinds
                .insert(conversation.scope(), conversation.kind)
                .is_some()
            {
                return Err(SourceError::Format("会话 ID 重复".into()));
            }
        }
        let mut ids = HashSet::new();
        let mut messages = Vec::with_capacity(exchange.messages.len());
        let mut attachments = false;
        for message in exchange.messages {
            validate_id(&message.id)?;
            validate_id(&message.sender_id)?;
            if !(0..=253_402_300_799_999).contains(&message.timestamp_ms) {
                return Err(SourceError::Format("消息时间戳超出 UTC 毫秒范围".into()));
            }
            let scope = message.scope();
            if !group_kinds.contains_key(&scope) {
                return Err(SourceError::Format("消息引用了不存在的会话".into()));
            }
            if ids.insert((scope, message.id.clone())) {
                attachments |= match &message.content {
                    Content::Image { .. } => true,
                    Content::Mixed { parts } => parts
                        .iter()
                        .any(|part| matches!(part, ContentPart::Image { .. })),
                    _ => false,
                };
                messages.push(Arc::new(message));
            }
        }
        messages.sort_by(|left, right| left.order_key().cmp(&right.order_key()));
        Ok(Self {
            accounts: exchange.accounts,
            conversations: exchange.conversations,
            group_kinds,
            messages,
            label: label.into(),
            attachments,
        })
    }
}

fn validate_id(id: &str) -> Result<(), SourceError> {
    if id.trim().is_empty() || id.len() > 200 || id.chars().any(char::is_control) {
        return Err(SourceError::Format("标识符为空、过长或包含控制字符".into()));
    }
    Ok(())
}

#[async_trait]
impl ChatSource for ImportedSource {
    fn detect(&self) -> SourceStatus {
        SourceStatus {
            label: self.label.clone(),
            message_count: self.messages.len() as u64,
            attachments: self.attachments,
        }
    }
    fn accounts(&self) -> &[Account] {
        &self.accounts
    }
    fn conversations(&self) -> &[Conversation] {
        &self.conversations
    }

    fn members(&self, scopes: &[Scope]) -> Vec<Member> {
        unique_members(
            self.messages
                .iter()
                .rev()
                .filter(|message| scopes.is_empty() || scopes.contains(&message.scope()))
                .cloned(),
        )
    }

    async fn query(
        &self,
        query: &Query,
        before: Option<&Position>,
        page_size: usize,
    ) -> Result<MessagePage, SourceError> {
        query.validate()?;
        let includes: Vec<_> = query
            .include_keywords
            .iter()
            .map(|value| value.to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let excludes: Vec<_> = query
            .exclude_keywords
            .iter()
            .map(|value| value.to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let lower = query.start_time_ms.map_or(0, |start| {
            self.messages
                .partition_point(|message| message.timestamp_ms < start)
        });
        let mut upper = query.end_time_ms.map_or(self.messages.len(), |end| {
            self.messages
                .partition_point(|message| message.timestamp_ms <= end)
        });
        if let Some(before) = before {
            upper = upper.min(
                self.messages
                    .partition_point(|message| message.order_key() < before.order_key()),
            );
        }
        let limit = page_size.min(query.limit as usize);
        let mut selected = self
            .messages
            .get(lower..upper)
            .unwrap_or_default()
            .iter()
            .rev()
            .filter(|message| {
                let scope = message.scope();
                if !query.matches_scope(&scope, self.group_kinds[&scope])
                    || (!query.sender_ids.is_empty()
                        && !query.sender_ids.contains(&message.sender_id))
                    || (!query.senders.is_empty()
                        && !query.senders.iter().any(|sender| {
                            sender.platform == message.source
                                && sender.account_id == message.account_id
                                && sender.sender_id == message.sender_id
                        }))
                    || (!query.include_self && message.is_self)
                    || !query.matching_content(&message.content)
                    || query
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
            })
            .take(limit + 1)
            .cloned()
            .collect::<Vec<_>>();
        let next_before = if selected.len() > limit {
            selected.pop();
            selected
                .last()
                .map(|message| Position::from(message.as_ref()))
        } else {
            None
        };
        selected.reverse();
        Ok(MessagePage {
            messages: selected,
            next_before,
        })
    }

    fn read_attachment(&self, attachment: &AttachmentRef) -> AttachmentRef {
        attachment.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn filters_deduplicates_and_pages_in_stable_order() {
        let mock = ImportedSource::mock().unwrap();
        let scope = mock.conversations()[0].scope();
        let query = Query {
            scopes: vec![scope],
            include_images: true,
            ..Query::default()
        };
        let newest = mock.query(&query, None, 2).await.unwrap();
        assert_eq!(
            newest
                .messages
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["mock-5", "mock-6"]
        );
        let older = mock
            .query(&query, newest.next_before.as_ref(), 20)
            .await
            .unwrap();
        assert_eq!(
            older
                .messages
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["mock-1", "mock-2", "mock-3", "mock-4"]
        );
        let filtered = mock
            .query(
                &Query {
                    sender_ids: vec!["lin".into(), "zhou".into()],
                    include_self: false,
                    start_time_ms: Some(1_790_000_060_000),
                    end_time_ms: Some(1_790_000_180_000),
                    include_keywords: vec!["APK".into(), "文档".into()],
                    exclude_keywords: vec!["延期".into()],
                    ..query
                },
                None,
                10,
            )
            .await
            .unwrap();
        assert_eq!(
            filtered
                .messages
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["mock-2"]
        );
    }

    #[test]
    fn validates_sqlite_and_preserves_source_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("exchange 测试#1.db");
        let db = Connection::open(&path).unwrap();
        assert!(matches!(
            ImportedSource::from_path(&path),
            Err(SourceError::Format(_))
        ));
        db.pragma_update(None, "application_id", EXCHANGE_APP_ID)
            .unwrap();
        db.execute_batch(
            "CREATE TABLE chat_analyzer_exchange (id INTEGER PRIMARY KEY, payload BLOB NOT NULL);",
        )
        .unwrap();
        db.execute("INSERT INTO chat_analyzer_exchange VALUES(1, ?1)", [MOCK])
            .unwrap();
        drop(db);
        let before = std::fs::read(&path).unwrap();
        assert_eq!(
            ImportedSource::from_path(&path)
                .unwrap()
                .detect()
                .message_count,
            8
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        std::fs::write(&path, b"SQLite format 3\0garbage").unwrap();
        assert!(matches!(
            ImportedSource::from_path(&path),
            Err(SourceError::Format(_))
        ));
    }
}
