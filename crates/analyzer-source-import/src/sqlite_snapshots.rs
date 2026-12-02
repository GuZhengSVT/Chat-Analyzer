use super::{
    Exchange,
    native_db::{NATIVE_MESSAGE_LIMIT, NativeImport},
};
use analyzer_source::{
    Account, AttachmentRef, Content, ContentPart, Conversation, ConversationKind, Message,
    Platform, SourceError,
};
use prost::Message as _;
use rusqlite::{Connection, Row};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, io::Read, path::Path};

const MAX_MESSAGES: usize = 100_000;

const QQ_COMMON: &[&str] = &[
    "msg_id",
    "timestamp",
    "direction",
    "sender_uid",
    "sender_qq",
    "msg_type",
    "text",
    "content",
];
const WECHAT_MESSAGES: &[&str] = &[
    "msgsvrid",
    "type",
    "issend",
    "createtime",
    "talker",
    "content",
];
const WECHAT_CONTACTS: &[&str] = &["username", "conremark", "nickname"];

pub(super) fn read(db: &Connection, path: &Path) -> Result<(&'static str, Exchange), SourceError> {
    let wechat = has_columns(db, "message", WECHAT_MESSAGES)?;
    let qq = has_columns(db, "c2c_messages", QQ_COMMON)?
        && has_columns(db, "c2c_messages", &["peer_uid", "peer_qq"])?
        && has_columns(db, "group_messages", QQ_COMMON)?
        && has_columns(db, "group_messages", &["group_id", "group_qq"])?;

    if wechat && qq {
        return Err(SourceError::Format(
            "SQLite 包含多套聊天结构，请分开导出".into(),
        ));
    }
    if wechat {
        let mut snapshot = Snapshot::open(path, Platform::Wechat)?;
        read_wechat(db, &mut snapshot, None, None)?;
        return Ok(("微信明文 SQLite 快照", snapshot.finish()));
    }
    if qq {
        let mut snapshot = Snapshot::open(path, Platform::Qq)?;
        read_qq(
            db,
            &mut snapshot,
            ConversationKind::Direct,
            "SELECT msg_id, timestamp, direction, sender_uid, sender_qq, peer_uid, peer_qq, msg_type, text, content FROM c2c_messages",
        )?;
        read_qq(
            db,
            &mut snapshot,
            ConversationKind::Group,
            "SELECT msg_id, timestamp, direction, sender_uid, sender_qq, group_id, group_qq, msg_type, text, content FROM group_messages",
        )?;
        return Ok(("QQBackup 结构化 SQLite", snapshot.finish()));
    }
    Err(SourceError::Format(
        "SQLite 中没有匹配的聊天表，请选择 QQBackup 结构化导出、微信明文快照或 Chat Analyzer 交换文件".into(),
    ))
}

fn sqlite_error(error: rusqlite::Error) -> SourceError {
    let reason = match error {
        rusqlite::Error::InvalidColumnType(index, _, kind) => {
            format!("聊天表第 {} 列的实际类型为 {kind}", index + 1)
        }
        rusqlite::Error::SqliteFailure(code, _) => {
            format!("SQLite 快照读取失败（错误码 {}）", code.extended_code)
        }
        _ => "SQLite 快照已损坏或聊天表字段类型不符".into(),
    };
    SourceError::Format(reason)
}

pub(super) fn read_native(
    db: &Connection,
    platform: Platform,
    account_id: String,
    task: &NativeImport,
    identity: &str,
    since_ms: Option<i64>,
    names: &QqNames,
) -> Result<Exchange, SourceError> {
    let name = format!("{}原库 · {}", platform.label(), &account_id[7..15]);
    let mut snapshot = Snapshot {
        account: Account {
            id: account_id,
            name,
            platform,
        },
        conversations: BTreeMap::new(),
        messages: Vec::new(),
    };
    match platform {
        Platform::Qq => read_qq_native(db, &mut snapshot, task, identity, since_ms, names)?,
        Platform::Wechat => {
            if !has_columns(db, "message", WECHAT_MESSAGES)? {
                return Err(SourceError::Format("微信原库的消息表结构尚未支持".into()));
            }
            read_wechat(db, &mut snapshot, Some(task), since_ms)?;
        }
        Platform::Mock => unreachable!(),
    }
    Ok(snapshot.finish())
}

fn has_columns(db: &Connection, table: &str, required: &[&str]) -> Result<bool, SourceError> {
    let real_table: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema = 'main' AND lower(name) = ?1 AND type = 'table')",
        [table],
        |row| row.get(0),
    ).map_err(sqlite_error)?;
    if !real_table {
        return Ok(false);
    }
    let mut stmt = db
        .prepare("SELECT lower(name) FROM pragma_table_info(?1)")
        .map_err(sqlite_error)?;
    let columns = stmt
        .query_map([table], |row| row.get::<_, String>(0))
        .map_err(sqlite_error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(sqlite_error)?;
    Ok(required
        .iter()
        .all(|name| columns.iter().any(|column| column == name)))
}

struct Snapshot {
    account: Account,
    conversations: BTreeMap<String, Conversation>,
    messages: Vec<Message>,
}

impl Snapshot {
    fn open(path: &Path, platform: Platform) -> Result<Self, SourceError> {
        let mut file = File::open(path).map_err(|_| SourceError::Read("无法读取快照".into()))?;
        let mut digest = Sha256::new();
        let mut buf = [0; 16 * 1024];
        loop {
            let len = file
                .read(&mut buf)
                .map_err(|_| SourceError::Read("无法读取快照".into()))?;
            if len == 0 {
                break;
            }
            digest.update(&buf[..len]);
        }
        let id = format!("{:x}", digest.finalize());
        Ok(Self {
            account: Account {
                id: format!("snapshot-{id}"),
                name: format!("{}快照 · {}", platform.label(), &id[..8]),
                platform,
            },
            conversations: BTreeMap::new(),
            messages: Vec::new(),
        })
    }

    fn add(
        &mut self,
        kind: ConversationKind,
        name: String,
        mut message: Message,
    ) -> Result<(), SourceError> {
        if self.messages.len() == MAX_MESSAGES {
            return Err(SourceError::Read(
                "SQLite 快照超过 10 万条消息，请按更小的范围导出".into(),
            ));
        }
        message.account_id.clone_from(&self.account.id);
        self.conversations
            .entry(message.conversation_id.clone())
            .or_insert_with(|| Conversation {
                id: message.conversation_id.clone(),
                account_id: self.account.id.clone(),
                platform: self.account.platform,
                name,
                kind,
                latest_ms: None,
                pinned: false,
                favorite: false,
            });
        self.messages.push(message);
        Ok(())
    }

    fn finish(self) -> Exchange {
        Exchange {
            format_version: 1,
            accounts: vec![self.account],
            conversations: self.conversations.into_values().collect(),
            messages: self.messages,
        }
    }
}

fn text(row: &Row<'_>, index: usize) -> rusqlite::Result<String> {
    Ok(row.get::<_, Option<String>>(index)?.unwrap_or_default())
}

fn unnamed(label: &str, id: &str) -> String {
    let fingerprint = format!("{:x}", Sha256::digest(id.as_bytes()));
    format!("{label} · {}", &fingerprint[..5])
}

#[derive(Clone)]
struct Contact {
    remark: Option<String>,
    nickname: Option<String>,
}

impl Contact {
    fn new(remark: String, nickname: String) -> Self {
        let present = |value: String| (!value.trim().is_empty()).then(|| value.trim().to_owned());
        Self {
            remark: present(remark),
            nickname: present(nickname),
        }
    }

    fn display(&self) -> Option<&str> {
        self.remark.as_deref().or(self.nickname.as_deref())
    }
}

#[derive(Default)]
pub(super) struct QqNames {
    groups: BTreeMap<String, Contact>,
    contacts: BTreeMap<String, Contact>,
    members: BTreeMap<String, BTreeMap<String, Contact>>,
}

impl QqNames {
    pub(super) fn read(&mut self, db: &Connection) -> Result<(), SourceError> {
        for table in ["group_list", "group_detail_info_ver1"] {
            if !has_columns(db, table, &["60001", "60007"])? {
                continue;
            }
            let remark = if has_columns(db, table, &["60026"])? {
                r#"CAST("60026" AS TEXT)"#
            } else {
                "NULL"
            };
            let mut stmt = db
                .prepare(&format!(
                    r#"SELECT CAST("60001" AS TEXT), {remark}, CAST("60007" AS TEXT) FROM {table}"#
                ))
                .map_err(sqlite_error)?;
            let mut rows = stmt.query([]).map_err(sqlite_error)?;
            while let Some(row) = rows.next().map_err(sqlite_error)? {
                let id = text(row, 0).map_err(sqlite_error)?;
                let current = Contact::new(
                    text(row, 1).map_err(sqlite_error)?,
                    text(row, 2).map_err(sqlite_error)?,
                );
                if current.display().is_some() {
                    let group = self
                        .groups
                        .entry(id)
                        .or_insert_with(|| Contact::new(String::new(), String::new()));
                    if current.remark.is_some() {
                        group.remark = current.remark;
                    }
                    if current.nickname.is_some() {
                        group.nickname = current.nickname;
                    }
                }
            }
        }
        if has_columns(
            db,
            "group_member3",
            &["60001", "1000", "1002", "64003", "20002"],
        )? {
            let mut stmt = db.prepare(r#"SELECT CAST("60001" AS TEXT), CAST("1000" AS TEXT), CAST("1002" AS TEXT), CAST("64003" AS TEXT), CAST("20002" AS TEXT) FROM group_member3"#).map_err(sqlite_error)?;
            let mut rows = stmt.query([]).map_err(sqlite_error)?;
            while let Some(row) = rows.next().map_err(sqlite_error)? {
                let group = text(row, 0).map_err(sqlite_error)?;
                put_qq_contact(self.members.entry(group).or_default(), row, 1)?;
            }
        }
        if has_columns(db, "profile_info_v6", &["1000", "1002", "20009", "20002"])? {
            let mut stmt = db.prepare(r#"SELECT CAST("1000" AS TEXT), CAST("1002" AS TEXT), CAST("20009" AS TEXT), CAST("20002" AS TEXT) FROM profile_info_v6"#).map_err(sqlite_error)?;
            let mut rows = stmt.query([]).map_err(sqlite_error)?;
            while let Some(row) = rows.next().map_err(sqlite_error)? {
                put_qq_contact(&mut self.contacts, row, 0)?;
            }
        }
        Ok(())
    }

    fn contact(&self, uid: &str, number: &str) -> Option<&Contact> {
        self.contacts.get(uid).or_else(|| self.contacts.get(number))
    }

    fn group_member(&self, group: &str, uid: &str, number: &str) -> Option<&Contact> {
        let room = self.members.get(group)?;
        room.get(uid).or_else(|| room.get(number))
    }
}

fn put_qq_contact(
    target: &mut BTreeMap<String, Contact>,
    row: &Row<'_>,
    offset: usize,
) -> Result<(), SourceError> {
    let person = Contact::new(
        text(row, offset + 2).map_err(sqlite_error)?,
        text(row, offset + 3).map_err(sqlite_error)?,
    );
    if person.display().is_none() {
        return Ok(());
    }
    for i in offset..=offset + 1 {
        let key = text(row, i).map_err(sqlite_error)?;
        if !key.is_empty() && key != "0" {
            target.insert(key, person.clone());
        }
    }
    Ok(())
}

fn qq_identity(uid: String, number: Option<i64>) -> Option<(String, String)> {
    let number = number
        .filter(|value| *value > 0)
        .map(|value| value.to_string());
    match (uid.trim().is_empty(), number) {
        (false, Some(number)) => Some((uid, number)),
        (false, None) => Some((uid.clone(), uid)),
        (true, Some(number)) => Some((number.clone(), number)),
        (true, None) => None,
    }
}

fn read_qq(
    db: &Connection,
    snapshot: &mut Snapshot,
    kind: ConversationKind,
    query: &str,
) -> Result<(), SourceError> {
    let mut stmt = db.prepare(query).map_err(sqlite_error)?;
    let mut rows = stmt.query([]).map_err(sqlite_error)?;
    while let Some(row) = rows.next().map_err(sqlite_error)? {
        let (mut name, mut message) = qq_message(row, kind)?;
        if kind == ConversationKind::Group {
            name = unnamed("未命名群聊", &message.conversation_id);
            message.sender_name = if message.is_self {
                "我".into()
            } else {
                unnamed("未命名成员", &message.sender_id)
            };
        }
        snapshot.add(kind, name, message)?;
    }
    Ok(())
}

fn qq_message(row: &Row<'_>, kind: ConversationKind) -> Result<(String, Message), SourceError> {
    let msg_type: i64 = row.get(7).map_err(sqlite_error)?;
    let text = text(row, 8).map_err(sqlite_error)?;
    let data: Option<String> = row.get(9).map_err(sqlite_error)?;
    qq_row(row, kind, None, qq_content(msg_type, text, data.as_deref()))
}

fn qq_row(
    row: &Row<'_>,
    kind: ConversationKind,
    identity: Option<&str>,
    content: Content,
) -> Result<(String, Message), SourceError> {
    let id: i64 = row.get(0).map_err(sqlite_error)?;
    let seconds: i64 = row.get(1).map_err(sqlite_error)?;
    let sender_uid = text(row, 3).map_err(sqlite_error)?;
    let direction: Option<i64> = row.get(2).map_err(sqlite_error)?;
    let is_self = match identity {
        Some(own) if !sender_uid.is_empty() => sender_uid == own,
        _ => direction == Some(1),
    };
    let (sender_id, sender_name) = qq_identity(sender_uid, row.get(4).map_err(sqlite_error)?)
        .unwrap_or_else(|| {
            if is_self {
                ("qq:self".into(), "本方".into())
            } else {
                ("qq:unknown".into(), "未知发送者".into())
            }
        });
    let (target_id, target_name) = qq_identity(
        text(row, 5).map_err(sqlite_error)?,
        row.get(6).map_err(sqlite_error)?,
    )
    .ok_or_else(|| SourceError::Format("QQ 导出记录中缺少会话标识".into()))?;
    let conversation_id = match kind {
        ConversationKind::Direct => format!("direct:{target_id}"),
        ConversationKind::Group => format!("group:{target_id}"),
    };
    let name = match kind {
        ConversationKind::Direct => format!("QQ {target_name}"),
        ConversationKind::Group => format!("QQ群 {target_name}"),
    };
    let timestamp_ms = seconds
        .checked_mul(1000)
        .ok_or_else(|| SourceError::Format("QQ 时间戳超出范围".into()))?;
    Ok((
        name,
        Message {
            id: id.to_string(),
            source: Platform::Qq,
            account_id: String::new(),
            conversation_id,
            sender_id,
            sender_name,
            timestamp_ms,
            content,
            reply_to: None,
            is_self,
        },
    ))
}

fn read_qq_native(
    db: &Connection,
    snapshot: &mut Snapshot,
    task: &NativeImport,
    identity: &str,
    since_ms: Option<i64>,
    names: &QqNames,
) -> Result<(), SourceError> {
    const REQUIRED: &[&str] = &[
        "40001", "40050", "40013", "40020", "40033", "40021", "40030", "40011", "40800",
    ];
    if !has_columns(db, "c2c_msg_table", REQUIRED)?
        || !has_columns(db, "group_msg_table", REQUIRED)?
    {
        return Err(SourceError::Format("QQ NT 原库的消息表结构尚未支持".into()));
    }
    // These optional message fields fill gaps when the user or group is absent from the profile cache.
    let select = |table: &str, group| -> Result<String, SourceError> {
        let mut names = Vec::new();
        for column in ["40090", "40093"] {
            names.push(if has_columns(db, table, &[column])? {
                format!(r#"CAST("{column}" AS TEXT)"#)
            } else {
                "NULL".into()
            });
        }
        Ok(format!(
            r#"SELECT "40001", "40050" AS time, "40013", "40020", CAST("40033" AS INTEGER),
                  CAST("40021" AS TEXT), CAST("40030" AS INTEGER), "40011", "40800", {group}, {}
             FROM {table} WHERE "40050" >= ?1"#,
            names.join(",")
        ))
    };
    let sql = format!(
        "{} UNION ALL {} ORDER BY time DESC, 1 DESC, 10 LIMIT ?2",
        select("c2c_msg_table", 0)?,
        select("group_msg_table", 1)?
    );
    let mut stmt = db.prepare(&sql).map_err(sqlite_error)?;
    let mut rows = stmt
        .query([
            since_ms.map_or(1, |ms| (ms / 1000).max(1)),
            if since_ms.is_some() {
                -1
            } else {
                NATIVE_MESSAGE_LIMIT
            },
        ])
        .map_err(sqlite_error)?;
    while let Some(row) = rows.next().map_err(sqlite_error)? {
        task.check()?;
        let kind = if row.get::<_, i64>(9).map_err(sqlite_error)? == 0 {
            ConversationKind::Direct
        } else {
            ConversationKind::Group
        };
        if text(row, 5).map_err(sqlite_error)?.is_empty()
            && row
                .get::<_, Option<i64>>(6)
                .map_err(sqlite_error)?
                .unwrap_or(0)
                <= 0
        {
            continue;
        }
        let blob: Option<Vec<u8>> = row.get(8).map_err(sqlite_error)?;
        let message_type: i64 = row.get(7).map_err(sqlite_error)?;
        let content = qq_proto_content(message_type, blob.as_deref().unwrap_or_default());
        let (_, mut message) = qq_row(row, kind, Some(identity), content)?;
        let group = row
            .get::<_, Option<i64>>(6)
            .map_err(sqlite_error)?
            .unwrap_or(0)
            .to_string();
        let sender = row
            .get::<_, Option<i64>>(4)
            .map_err(sqlite_error)?
            .unwrap_or(0)
            .to_string();
        let group_key = if group != "0" {
            group.as_str()
        } else {
            message
                .conversation_id
                .strip_prefix("group:")
                .unwrap_or_default()
        };
        let peer_id = message
            .conversation_id
            .strip_prefix("direct:")
            .unwrap_or_default();
        let display = if kind == ConversationKind::Group {
            names
                .groups
                .get(group_key)
                .and_then(Contact::display)
                .map_or_else(|| unnamed("未命名群聊", group_key), str::to_owned)
        } else {
            names
                .contact(peer_id, &group)
                .and_then(Contact::display)
                .map_or_else(|| unnamed("未命名私聊", peer_id), str::to_owned)
        };
        let account = names.contact(&message.sender_id, &sender);
        let card = (kind == ConversationKind::Group)
            .then(|| names.group_member(group_key, &message.sender_id, &sender))
            .flatten();
        let in_message = Contact::new(
            text(row, 10).map_err(sqlite_error)?,
            text(row, 11).map_err(sqlite_error)?,
        );
        message.sender_name = account
            .and_then(|person| person.remark.as_deref())
            .or_else(|| card.and_then(|person| person.remark.as_deref()))
            .or(in_message.remark.as_deref())
            .or_else(|| account.and_then(|person| person.nickname.as_deref()))
            .or_else(|| card.and_then(|person| person.nickname.as_deref()))
            .or(in_message.nickname.as_deref())
            .filter(|name| *name != message.sender_id && *name != sender)
            .map_or_else(
                || {
                    if message.is_self {
                        "我".into()
                    } else {
                        unnamed("未命名成员", &message.sender_id)
                    }
                },
                str::to_owned,
            );
        snapshot.add(kind, display, message)?;
    }
    Ok(())
}

// Fields used by the QQBackup 40800 schema for text and image segments.
#[derive(prost::Message)]
struct QqBody {
    #[prost(message, repeated, tag = "40800")]
    parts: Vec<QqPart>,
}

#[derive(prost::Message)]
struct QqPart {
    #[prost(int32, tag = "45002")]
    kind: i32,
    #[prost(bytes, tag = "45101")]
    text: Vec<u8>,
    #[prost(int32, tag = "45411")]
    width: i32,
    #[prost(int32, tag = "45412")]
    height: i32,
}

fn qq_proto_content(message_type: i64, data: &[u8]) -> Content {
    let unsupported = || Content::Unsupported {
        original_type: message_type.to_string(),
    };
    let Ok(body) = QqBody::decode(data) else {
        return unsupported();
    };
    let mut parts: Vec<_> = body
        .parts
        .into_iter()
        .filter_map(|part| {
            if part.kind == 2 && part.width > 0 && part.height > 0 {
                Some(ContentPart::Image {
                    attachment: image_placeholder(),
                    caption: None,
                })
            } else if !part.text.is_empty() {
                Some(ContentPart::Text {
                    text: String::from_utf8_lossy(&part.text).into_owned(),
                })
            } else {
                None
            }
        })
        .collect();
    match parts.pop() {
        None => unsupported(),
        Some(ContentPart::Text { text }) if parts.is_empty() => Content::Text { text },
        Some(ContentPart::Image {
            attachment,
            caption,
        }) if parts.is_empty() => Content::Image {
            attachment,
            caption,
        },
        Some(last) => {
            parts.push(last);
            Content::Mixed { parts }
        }
    }
}

fn image_placeholder() -> AttachmentRef {
    AttachmentRef {
        data_base64: None,
        thumbnail_base64: None,
    }
}

fn qq_content(msg_type: i64, merged_text: String, data: Option<&str>) -> Content {
    let body: Option<Value> = data.and_then(|json| serde_json::from_str(json).ok());
    let kind = body.as_ref().and_then(|value| value["type"].as_str());
    match kind {
        Some("image") => {
            return Content::Image {
                attachment: image_placeholder(),
                caption: (!merged_text.is_empty()).then_some(merged_text),
            };
        }
        Some("sys") => {
            let text = body
                .as_ref()
                .and_then(|value| value["text"].as_str())
                .filter(|text| !text.is_empty());
            if let Some(text) = text {
                return Content::System { text: text.into() };
            }
            if !merged_text.is_empty() {
                return Content::System { text: merged_text };
            }
        }
        Some("mixed") => {
            let mut parts: Vec<_> = body
                .as_ref()
                .and_then(|value| value["segments"].as_array())
                .into_iter()
                .flatten()
                .filter_map(|part| match part["type"].as_str()? {
                    "text" => Some(ContentPart::Text {
                        text: part["text"].as_str()?.to_owned(),
                    }),
                    "image" => Some(ContentPart::Image {
                        attachment: image_placeholder(),
                        caption: None,
                    }),
                    _ => None,
                })
                .collect();
            if !parts.is_empty() {
                if !merged_text.is_empty()
                    && !parts
                        .iter()
                        .any(|part| matches!(part, ContentPart::Text { .. }))
                {
                    parts.insert(0, ContentPart::Text { text: merged_text });
                }
                return Content::Mixed { parts };
            }
        }
        _ => {}
    }
    let text = if merged_text.is_empty() && kind == Some("text") {
        body.as_ref()
            .and_then(|value| value["text"].as_str())
            .unwrap_or_default()
            .into()
    } else {
        merged_text
    };
    if text.is_empty() {
        Content::Unsupported {
            original_type: kind.map_or_else(|| msg_type.to_string(), str::to_owned),
        }
    } else {
        Content::Text { text }
    }
}

fn read_wechat(
    db: &Connection,
    snapshot: &mut Snapshot,
    task: Option<&NativeImport>,
    since_ms: Option<i64>,
) -> Result<(), SourceError> {
    let mut contacts = BTreeMap::new();
    if has_columns(db, "rcontact", WECHAT_CONTACTS)? {
        let mut stmt = db
            .prepare("SELECT username, conRemark, nickname FROM rcontact")
            .map_err(sqlite_error)?;
        let mut rows = stmt.query([]).map_err(sqlite_error)?;
        while let Some(row) = rows.next().map_err(sqlite_error)? {
            if let Some(task) = task {
                task.check()?;
            }
            let id = text(row, 0).map_err(sqlite_error)?;
            let remark = text(row, 1).map_err(sqlite_error)?;
            let nick = text(row, 2).map_err(sqlite_error)?;
            if !id.is_empty() {
                contacts.insert(id, Contact::new(remark, nick));
            }
        }
    }
    let rooms = wechat_rooms(db, task)?;
    let mut stmt = db.prepare(if task.is_some() {
        "SELECT rowid, msgSvrId, type, isSend, createTime, talker, CAST(content AS BLOB)
         FROM message WHERE createTime >= ?1 AND talker <> '' ORDER BY createTime DESC, rowid DESC LIMIT ?2"
    } else {
        "SELECT rowid, msgSvrId, type, isSend, createTime, talker, CAST(content AS BLOB) FROM message WHERE ?1 IS NOT NULL LIMIT ?2"
    }).map_err(sqlite_error)?;
    let mut rows = stmt
        .query([
            since_ms.unwrap_or(1),
            if task.is_some() && since_ms.is_none() {
                NATIVE_MESSAGE_LIMIT
            } else {
                -1
            },
        ])
        .map_err(sqlite_error)?;
    while let Some(row) = rows.next().map_err(sqlite_error)? {
        if let Some(task) = task {
            task.check()?;
        }
        let local_id: i64 = row.get(0).map_err(sqlite_error)?;
        let server_id: Option<i64> = row.get(1).map_err(sqlite_error)?;
        let msg_type: i64 = row.get(2).map_err(sqlite_error)?;
        let is_self = row.get::<_, Option<i64>>(3).map_err(sqlite_error)? == Some(1);
        let timestamp_ms = row.get(4).map_err(sqlite_error)?;
        let talker = text(row, 5).map_err(sqlite_error)?;
        let bytes: Option<Vec<u8>> = row.get(6).map_err(sqlite_error)?;
        let payload = String::from_utf8_lossy(bytes.as_deref().unwrap_or_default());
        let sender_prefix = payload.split_once(":\n").filter(|(sender, _)| {
            !sender.is_empty()
                && sender.len() <= 200
                && (contacts.contains_key(*sender)
                    || sender
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-')))
        });
        let is_group = talker.ends_with("@chatroom");
        let kind = if is_group {
            ConversationKind::Group
        } else {
            ConversationKind::Direct
        };
        let (sender, payload) = if is_self {
            ("wechat:self", payload.as_ref())
        } else if msg_type == 10000 || msg_type == 10002 {
            ("wechat:system", payload.as_ref())
        } else if is_group {
            sender_prefix.unwrap_or(("wechat:unknown", payload.as_ref()))
        } else {
            (talker.as_str(), payload.as_ref())
        };
        let room = rooms.get(&talker);
        let sender_name = match sender {
            "wechat:self" => room
                .and_then(|item| item.own.as_deref())
                .unwrap_or("我")
                .into(),
            "wechat:system" => "系统".into(),
            "wechat:unknown" => "未知群成员".into(),
            _ => {
                let person = contacts.get(sender);
                person
                    .and_then(|person| person.remark.as_deref())
                    .or_else(|| {
                        room.and_then(|item| item.members.get(sender))
                            .map(String::as_str)
                    })
                    .or_else(|| person.and_then(|person| person.nickname.as_deref()))
                    .map_or_else(
                        || {
                            if is_group {
                                unnamed("未命名成员", sender)
                            } else {
                                sender.into()
                            }
                        },
                        str::to_owned,
                    )
            }
        };
        let content = match msg_type {
            1 => Content::Text {
                text: payload.into(),
            },
            3 => Content::Image {
                attachment: image_placeholder(),
                caption: None,
            },
            10000 => Content::System {
                text: payload.into(),
            },
            _ => Content::Unsupported {
                original_type: msg_type.to_string(),
            },
        };
        let sender_id = sender.to_owned();
        let name = contacts
            .get(&talker)
            .and_then(Contact::display)
            .or_else(|| room.and_then(|item| item.name.as_deref()))
            .map_or_else(
                || {
                    if is_group {
                        unnamed("未命名群聊", &talker)
                    } else {
                        talker.clone()
                    }
                },
                str::to_owned,
            );
        snapshot.add(
            kind,
            name,
            Message {
                id: server_id
                    .filter(|id| *id != 0)
                    .map_or_else(|| format!("local:{local_id}"), |id| id.to_string()),
                source: Platform::Wechat,
                account_id: String::new(),
                conversation_id: talker,
                sender_id,
                sender_name,
                timestamp_ms,
                content,
                reply_to: None,
                is_self,
            },
        )?;
    }
    Ok(())
}

#[derive(prost::Message)]
struct WechatRoomData {
    #[prost(message, repeated, tag = "1")]
    members: Vec<WechatRoomMember>,
}

#[derive(prost::Message)]
struct WechatRoomMember {
    #[prost(string, tag = "1")]
    id: String,
    #[prost(string, tag = "2")]
    display: String,
}

#[derive(Default)]
struct WechatRoom {
    name: Option<String>,
    own: Option<String>,
    members: BTreeMap<String, String>,
}

fn wechat_rooms(
    db: &Connection,
    task: Option<&NativeImport>,
) -> Result<BTreeMap<String, WechatRoom>, SourceError> {
    let mut rooms = BTreeMap::new();
    if !has_columns(db, "chatroom", &["chatroomname"])? {
        return Ok(rooms);
    }
    let mut fields = Vec::new();
    for (column, kind) in [
        ("chatroomnick", "TEXT"),
        ("selfdisplayname", "TEXT"),
        ("roomdata", "BLOB"),
        ("memberlist", "TEXT"),
        ("displayname", "TEXT"),
    ] {
        fields.push(if has_columns(db, "chatroom", &[column])? {
            format!("CAST({column} AS {kind})")
        } else {
            "NULL".into()
        });
    }
    let mut stmt = db
        .prepare(&format!(
            "SELECT chatroomname, {} FROM chatroom",
            fields.join(",")
        ))
        .map_err(sqlite_error)?;
    let mut rows = stmt.query([]).map_err(sqlite_error)?;
    while let Some(row) = rows.next().map_err(sqlite_error)? {
        if let Some(task) = task {
            task.check()?;
        }
        let id = text(row, 0).map_err(sqlite_error)?;
        let name = text(row, 1).map_err(sqlite_error)?;
        let own = text(row, 2).map_err(sqlite_error)?;
        let mut room = WechatRoom {
            name: (!name.trim().is_empty() && name != id).then_some(name),
            own: (!own.trim().is_empty()).then_some(own),
            ..Default::default()
        };
        let blob: Option<Vec<u8>> = row.get(3).map_err(sqlite_error)?;
        if let Some(blob) = blob
            && let Ok(metadata) = WechatRoomData::decode(blob.as_slice())
        {
            for member in metadata.members {
                if !member.id.is_empty()
                    && !member.display.trim().is_empty()
                    && member.display != member.id
                {
                    room.members.insert(member.id, member.display);
                }
            }
        }
        let member_list = text(row, 4).map_err(sqlite_error)?;
        let display_list = text(row, 5).map_err(sqlite_error)?;
        let ids = member_list.split(';');
        let names = display_list.split('、');
        if ids.clone().count() == names.clone().count() {
            for (id, name) in ids.zip(names) {
                if !id.is_empty() && !name.trim().is_empty() && id != name {
                    room.members.entry(id.into()).or_insert_with(|| name.into());
                }
            }
        }
        rooms.insert(id, room);
    }
    Ok(rooms)
}

#[cfg(test)]
pub(super) fn qq_test_text(text: &str) -> Vec<u8> {
    QqBody {
        parts: vec![QqPart {
            kind: 1,
            text: text.as_bytes().to_vec(),
            width: 0,
            height: 0,
        }],
    }
    .encode_to_vec()
}
