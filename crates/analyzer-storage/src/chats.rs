use super::{StorageError, Store};
use analyzer_source::{
    Account, ChatData, Content, ContentPart, Conversation, ConversationKind, Member, Message,
    MessagePage, Platform, Position, Query, Scope, SourceStatus,
};
use rusqlite::{
    Connection, OptionalExtension, TransactionBehavior, params, params_from_iter, types::Value,
};
use std::{collections::HashSet, sync::Arc};

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS chat_accounts (
    platform INTEGER NOT NULL, account TEXT NOT NULL, payload TEXT NOT NULL,
    PRIMARY KEY(platform, account)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS chat_conversations (
    platform INTEGER NOT NULL, account TEXT NOT NULL, conversation TEXT NOT NULL,
    is_group INTEGER NOT NULL, name TEXT NOT NULL,
    PRIMARY KEY(platform, account, conversation),
    FOREIGN KEY(platform, account) REFERENCES chat_accounts ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS chat_messages (
    platform INTEGER NOT NULL, account TEXT NOT NULL, conversation TEXT NOT NULL,
    id TEXT NOT NULL, timestamp INTEGER NOT NULL, sender TEXT NOT NULL,
    has_image INTEGER NOT NULL, payload TEXT NOT NULL,
    PRIMARY KEY(platform, account, conversation, id),
    FOREIGN KEY(platform, account, conversation) REFERENCES chat_conversations ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS chat_timeline ON chat_messages(timestamp, platform, account, conversation, id);
CREATE INDEX IF NOT EXISTS chat_by_room ON chat_messages(platform, account, conversation, timestamp, id);
CREATE INDEX IF NOT EXISTS chat_by_sender ON chat_messages(platform, account, conversation, sender);
CREATE TABLE IF NOT EXISTS chat_members (
    platform INTEGER NOT NULL, account TEXT NOT NULL, conversation TEXT NOT NULL,
    sender TEXT NOT NULL, name TEXT NOT NULL, observed INTEGER NOT NULL,
    PRIMARY KEY(platform, account, conversation, sender),
    FOREIGN KEY(platform, account, conversation) REFERENCES chat_conversations ON DELETE CASCADE
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS chat_aliases (
    platform INTEGER NOT NULL, account TEXT NOT NULL, conversation TEXT NOT NULL,
    sender TEXT NOT NULL, name TEXT NOT NULL, PRIMARY KEY(platform, account, conversation, sender)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS chat_preferences (
    platform INTEGER NOT NULL, account TEXT NOT NULL, conversation TEXT NOT NULL,
    pinned INTEGER NOT NULL, favorite INTEGER NOT NULL,
    PRIMARY KEY(platform, account, conversation)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS chat_native_marks (
    platform INTEGER NOT NULL, account TEXT NOT NULL, timestamp INTEGER NOT NULL,
    PRIMARY KEY(platform, account)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS chat_retention (id INTEGER PRIMARY KEY CHECK(id=1), group_since INTEGER NOT NULL);
";

pub struct ChatCatalog {
    pub status: SourceStatus,
    pub accounts: Vec<Account>,
    pub conversations: Vec<Conversation>,
}

fn code(platform: Platform) -> i64 {
    match platform {
        Platform::Qq => 0,
        Platform::Wechat => 1,
        Platform::Mock => 2,
    }
}

fn platform(value: i64) -> Platform {
    match value {
        0 => Platform::Qq,
        1 => Platform::Wechat,
        _ => Platform::Mock,
    }
}

fn kind(is_group: bool) -> ConversationKind {
    if is_group {
        ConversationKind::Group
    } else {
        ConversationKind::Direct
    }
}

fn has_image(message: &Message) -> bool {
    match &message.content {
        Content::Image { .. } => true,
        Content::Mixed { parts } => parts
            .iter()
            .any(|part| matches!(part, ContentPart::Image { .. })),
        _ => false,
    }
}

impl Store {
    pub fn chat_native_mark(
        &self,
        source: Platform,
        account: &str,
    ) -> Result<Option<i64>, StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        Ok(db
            .query_row(
                "SELECT timestamp FROM chat_native_marks WHERE platform=? AND account=?",
                params![code(source), account],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn save_chat_data(
        &self,
        data: &ChatData,
        native: bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<u64, StorageError> {
        let mut db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let earliest: Option<i64> = tx
            .query_row(
                "SELECT group_since FROM chat_retention WHERE id=1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let mut save = ChatImporter::new(&tx, earliest)?;
        for account in &data.accounts {
            save.account(account)?;
        }
        let groups = data
            .conversations
            .iter()
            .map(|room| (room.scope(), room))
            .collect::<std::collections::HashMap<_, _>>();
        let mut written = 0;
        for message in &data.messages {
            if cancelled() {
                return Err(StorageError::Cancelled);
            }
            if let Some(room) = groups.get(&message.scope()) {
                written += save.message(room, message)?;
            }
        }
        if native {
            for account in &data.accounts {
                if let Some(latest) = data
                    .messages
                    .iter()
                    .filter(|m| m.source == account.platform && m.account_id == account.id)
                    .map(|m| m.timestamp_ms)
                    .max()
                {
                    tx.execute("INSERT INTO chat_native_marks VALUES(?,?,?) ON CONFLICT DO UPDATE SET timestamp=max(timestamp,excluded.timestamp)", params![code(account.platform), account.id, latest])?;
                }
            }
        }
        if cancelled() {
            return Err(StorageError::Cancelled);
        }
        drop(save);
        tx.commit()?;
        Ok(written as u64)
    }

    pub fn chat_catalog(&self) -> Result<ChatCatalog, StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let count = db.query_row("SELECT count(*) FROM chat_messages", [], |row| row.get(0))?;
        let images = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM chat_messages WHERE has_image=1)",
            [],
            |row| row.get(0),
        )?;
        let mut accounts = db.prepare("SELECT a.payload FROM chat_accounts a WHERE EXISTS (SELECT 1 FROM chat_conversations c WHERE c.platform=a.platform AND c.account=a.account) ORDER BY a.platform,a.account")?;
        let accounts = accounts
            .query_map([], |row| row.get::<_, String>(0))?
            .map(|row| Ok(serde_json::from_str(&row?)?))
            .collect::<Result<_, StorageError>>()?;
        let mut rooms = db.prepare(
            "SELECT r.platform,r.account,r.conversation,coalesce(a.name,r.name),r.is_group,
             (SELECT max(m.timestamp) FROM chat_messages m WHERE
               (m.platform,m.account,m.conversation)=(r.platform,r.account,r.conversation)),
             coalesce(p.pinned,0),coalesce(p.favorite,0)
             FROM chat_conversations r LEFT JOIN chat_aliases a ON
               (a.platform,a.account,a.conversation)=(r.platform,r.account,r.conversation) AND a.sender=''
             LEFT JOIN chat_preferences p USING(platform,account,conversation)
             ORDER BY 7 DESC,6 DESC,4,1,2,3",
        )?;
        let conversations = rooms
            .query_map([], |row| {
                Ok(Conversation {
                    platform: platform(row.get(0)?),
                    account_id: row.get(1)?,
                    id: row.get(2)?,
                    name: row.get(3)?,
                    kind: kind(row.get(4)?),
                    latest_ms: row.get(5)?,
                    pinned: row.get(6)?,
                    favorite: row.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ChatCatalog {
            status: SourceStatus {
                label: "本地聊天库".into(),
                message_count: count,
                attachments: images,
            },
            accounts,
            conversations,
        })
    }

    pub fn chat_members(&self, scopes: &[Scope]) -> Result<Vec<Member>, StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let selected: HashSet<_> = scopes.iter().collect();
        let mut statement = db.prepare("SELECT m.platform,m.account,m.conversation,m.sender,coalesce(a.name,m.name),m.observed,a.name IS NOT NULL FROM chat_members m LEFT JOIN chat_aliases a USING(platform,account,conversation,sender) ORDER BY 7 DESC,m.observed DESC,m.platform,m.account,m.conversation,m.sender")?;
        let mut rows = statement.query([])?;
        let mut result = vec![];
        let mut seen = std::collections::HashMap::<_, usize>::new();
        while let Some(row) = rows.next()? {
            let scope = Scope {
                platform: platform(row.get(0)?),
                account_id: row.get(1)?,
                conversation_id: row.get(2)?,
            };
            if !selected.is_empty() && !selected.contains(&scope) {
                continue;
            }
            let id: String = row.get(3)?;
            let latest_ms: i64 = row.get(5)?;
            let key = (scope.platform, scope.account_id.clone(), id.clone());
            match seen.entry(key) {
                std::collections::hash_map::Entry::Occupied(entry) => {
                    let member: &mut Member = &mut result[*entry.get()];
                    member.latest_ms = member.latest_ms.max(latest_ms);
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(result.len());
                    result.push(Member {
                        platform: scope.platform,
                        account_id: scope.account_id,
                        id,
                        name: row.get(4)?,
                        latest_ms,
                    });
                }
            }
        }
        result.sort_by(|a, b| {
            b.latest_ms
                .cmp(&a.latest_ms)
                .then(a.name.cmp(&b.name))
                .then(a.id.cmp(&b.id))
        });
        Ok(result)
    }

    pub fn chat_page(
        &self,
        query: &Query,
        before: Option<&Position>,
        page_size: usize,
    ) -> Result<MessagePage, StorageError> {
        let check = query.message_filter();
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let lower = query
            .start_time_ms
            .unwrap_or(i64::MIN)
            .max(query.after.as_ref().map_or(i64::MIN, |p| p.timestamp_ms));
        let mut sql = String::from(
            "SELECT m.payload,r.is_group,coalesce(a.name,n.name) FROM chat_messages m JOIN chat_conversations r USING(platform,account,conversation) LEFT JOIN chat_members n USING(platform,account,conversation,sender) LEFT JOIN chat_aliases a ON a.platform=m.platform AND a.account=m.account AND a.conversation=m.conversation AND a.sender=m.sender WHERE m.timestamp BETWEEN ? AND ?",
        );
        let mut values = vec![
            Value::Integer(lower),
            Value::Integer(query.end_time_ms.unwrap_or(i64::MAX)),
        ];
        if let Some(before) = before {
            sql.push_str(
                " AND (m.timestamp,m.platform,m.account,m.conversation,m.id) < (?,?,?,?,?)",
            );
            values.extend([
                before.timestamp_ms.into(),
                code(before.scope.platform).into(),
                before.scope.account_id.clone().into(),
                before.scope.conversation_id.clone().into(),
                before.id.clone().into(),
            ]);
        }
        if !query.scopes.is_empty() && query.scopes.len() <= 100 {
            sql.push_str(" AND (m.platform,m.account,m.conversation) IN (VALUES ");
            for (index, scope) in query.scopes.iter().enumerate() {
                if index > 0 {
                    sql.push(',');
                }
                sql.push_str("(?,?,?)");
                values.extend([
                    code(scope.platform).into(),
                    scope.account_id.clone().into(),
                    scope.conversation_id.clone().into(),
                ]);
            }
            sql.push(')');
        }
        sql.push_str(" ORDER BY m.timestamp DESC,m.platform DESC,m.account DESC,m.conversation DESC,m.id DESC");
        let mut statement = db.prepare(&sql)?;
        let mut rows = statement.query(params_from_iter(values))?;
        let limit = page_size.min(query.limit as usize);
        let mut selected = Vec::with_capacity(limit + 1);
        while let Some(row) = rows.next()? {
            let mut message: Message = serde_json::from_str(&row.get::<_, String>(0)?)?;
            if !check(&message, kind(row.get(1)?)) {
                continue;
            }
            if let Some(name) = row.get(2)? {
                message.sender_name = name;
            }
            selected.push(Arc::new(message));
            if selected.len() > limit {
                break;
            }
        }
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

    pub fn set_chat_preferences(
        &self,
        scope: &Scope,
        pinned: bool,
        favorite: bool,
    ) -> Result<bool, StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let changed = db.execute(
            "INSERT INTO chat_preferences SELECT platform,account,conversation,?,?
             FROM chat_conversations WHERE (platform,account,conversation)=(?,?,?) AND (?=0 OR is_group=1)
             ON CONFLICT DO UPDATE SET pinned=excluded.pinned,favorite=excluded.favorite",
            params![pinned, favorite, code(scope.platform), scope.account_id, scope.conversation_id, favorite],
        )?;
        Ok(changed > 0)
    }

    pub fn chat_alias(
        &self,
        scope: &Scope,
        sender: Option<&str>,
        value: &str,
    ) -> Result<(), StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let sender = sender.unwrap_or_default();
        if value.is_empty() {
            db.execute("DELETE FROM chat_aliases WHERE platform=? AND account=? AND conversation=? AND sender=?", params![code(scope.platform), scope.account_id, scope.conversation_id, sender])?;
        } else {
            db.execute("INSERT INTO chat_aliases VALUES(?,?,?,?,?) ON CONFLICT DO UPDATE SET name=excluded.name", params![code(scope.platform), scope.account_id, scope.conversation_id, sender, value])?;
        }
        Ok(())
    }

    pub fn clean_chats(&self, before: Option<i64>) -> Result<u64, StorageError> {
        let mut db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = if let Some(cutoff) = before {
            tx.execute("INSERT INTO chat_retention VALUES(1,?) ON CONFLICT DO UPDATE SET group_since=max(group_since,excluded.group_since)", [cutoff])?;
            let cutoff: i64 = tx.query_row(
                "SELECT group_since FROM chat_retention WHERE id=1",
                [],
                |r| r.get(0),
            )?;
            tx.execute("DELETE FROM chat_messages WHERE timestamp < ? AND EXISTS (SELECT 1 FROM chat_conversations r WHERE (r.platform,r.account,r.conversation)=(chat_messages.platform,chat_messages.account,chat_messages.conversation) AND r.is_group=1)", [cutoff])?
        } else {
            let count = tx.execute("DELETE FROM chat_messages", [])?;
            tx.execute_batch("DELETE FROM chat_native_marks; DELETE FROM chat_aliases; DELETE FROM chat_preferences; DELETE FROM sync_checkpoints;")?;
            count
        };
        tx.execute_batch("DELETE FROM chat_members WHERE NOT EXISTS (SELECT 1 FROM chat_messages q WHERE (q.platform,q.account,q.conversation,q.sender)=(chat_members.platform,chat_members.account,chat_members.conversation,chat_members.sender));
          DELETE FROM chat_conversations WHERE NOT EXISTS (SELECT 1 FROM chat_messages q WHERE (q.platform,q.account,q.conversation)=(chat_conversations.platform,chat_conversations.account,chat_conversations.conversation));
          DELETE FROM chat_accounts WHERE NOT EXISTS (SELECT 1 FROM chat_conversations r WHERE (r.platform,r.account)=(chat_accounts.platform,chat_accounts.account));
          DELETE FROM analysis_chunks;")?;
        tx.commit()?;
        Ok(removed as u64)
    }
}

struct ChatImporter<'db> {
    account: rusqlite::Statement<'db>,
    room: rusqlite::Statement<'db>,
    member: rusqlite::Statement<'db>,
    row: rusqlite::Statement<'db>,
    group_since: Option<i64>,
}

impl<'db> ChatImporter<'db> {
    fn new(db: &'db Connection, group_since: Option<i64>) -> rusqlite::Result<Self> {
        Ok(Self {
            account: db.prepare("INSERT INTO chat_accounts VALUES(?,?,?) ON CONFLICT DO UPDATE SET payload=excluded.payload")?,
            room: db.prepare("INSERT INTO chat_conversations VALUES(?,?,?,?,?) ON CONFLICT DO UPDATE SET name=excluded.name WHERE excluded.name NOT LIKE '未命名群聊%' OR chat_conversations.name LIKE '未命名群聊%'")?,
            member: db.prepare("INSERT INTO chat_members VALUES(?,?,?,?,?,?) ON CONFLICT DO UPDATE SET name=excluded.name, observed=excluded.observed WHERE (excluded.observed >= chat_members.observed OR chat_members.name LIKE '未命名成员%') AND (excluded.name NOT LIKE '未命名成员%' OR chat_members.name LIKE '未命名成员%')")?,
            row: db.prepare("INSERT INTO chat_messages VALUES(?,?,?,?,?,?,?,?) ON CONFLICT DO NOTHING")?,
            group_since,
        })
    }

    fn account(&mut self, account: &Account) -> Result<(), StorageError> {
        self.account.execute(params![
            code(account.platform),
            account.id,
            serde_json::to_string(account)?
        ])?;
        Ok(())
    }

    fn message(&mut self, room: &Conversation, message: &Message) -> Result<usize, StorageError> {
        let is_group = room.kind == ConversationKind::Group;
        if is_group
            && self
                .group_since
                .is_some_and(|time| message.timestamp_ms < time)
        {
            return Ok(0);
        }
        let p = code(message.source);
        self.room.execute(params![
            p,
            message.account_id,
            message.conversation_id,
            is_group,
            room.name
        ])?;
        self.member.execute(params![
            p,
            message.account_id,
            message.conversation_id,
            message.sender_id,
            message.sender_name,
            message.timestamp_ms
        ])?;
        Ok(self.row.execute(params![
            p,
            message.account_id,
            message.conversation_id,
            message.id,
            message.timestamp_ms,
            message.sender_id,
            has_image(message),
            serde_json::to_string(message)?
        ])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ChatData {
        let account = Account {
            id: "local".into(),
            name: "测试账号".into(),
            platform: Platform::Qq,
        };
        let room = |id: &str, name: &str, kind| Conversation {
            id: id.into(),
            account_id: account.id.clone(),
            platform: account.platform,
            name: name.into(),
            kind,
            latest_ms: None,
            pinned: false,
            favorite: false,
        };
        let messages = [
            ("one", "room", 10),
            ("two", "room", 20),
            ("three", "room", 20),
            ("direct", "person", 5),
        ]
        .into_iter()
        .map(|(id, conversation, at)| {
            Arc::new(Message {
                id: id.into(),
                source: account.platform,
                account_id: account.id.clone(),
                conversation_id: conversation.into(),
                sender_id: "member".into(),
                sender_name: "小禾".into(),
                timestamp_ms: at,
                content: Content::Text {
                    text: format!("内容 {id}"),
                },
                reply_to: None,
                is_self: false,
            })
        })
        .collect();
        ChatData {
            conversations: vec![
                room("room", "讨论组", ConversationKind::Group),
                room("person", "小禾", ConversationKind::Direct),
            ],
            accounts: vec![account],
            messages,
        }
    }

    #[test]
    fn sync_deduplicates_persists_and_does_not_restore_deleted_group_rows() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("analyzer.sqlite");
        let data = sample();
        let scope = data.conversations[0].scope();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.save_chat_data(&data, true, || false).unwrap(), 4);
        assert_eq!(store.save_chat_data(&data, true, || false).unwrap(), 0);
        assert_eq!(
            store.chat_native_mark(Platform::Qq, "local").unwrap(),
            Some(20)
        );
        store.chat_alias(&scope, None, "自定义群名").unwrap();
        store
            .chat_alias(&scope, Some("member"), "本群备注")
            .unwrap();
        assert_eq!(store.clean_chats(Some(15)).unwrap(), 1);
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.save_chat_data(&data, true, || false).unwrap(), 0);
        let catalog = store.chat_catalog().unwrap();
        assert_eq!(catalog.status.message_count, 3);
        assert!(
            catalog
                .conversations
                .iter()
                .any(|room| room.name == "自定义群名")
        );
        assert_eq!(
            store.chat_members(std::slice::from_ref(&scope)).unwrap()[0].name,
            "本群备注"
        );
        let query = Query {
            scopes: vec![scope],
            include_keywords: vec!["内容".into()],
            ..Default::default()
        };
        let first = store.chat_page(&query, None, 1).unwrap();
        let next = store
            .chat_page(&query, first.next_before.as_ref(), 1)
            .unwrap();
        assert_eq!(first.messages[0].id, "two");
        assert_eq!(next.messages[0].id, "three");
        assert_eq!(next.messages[0].sender_name, "本群备注");
        assert!(next.next_before.is_none());
        let all = store.chat_page(&Query::default(), None, 10).unwrap();
        assert_eq!(all.messages[0].id, "direct");
    }

    #[test]
    fn preferences_survive_reopen_and_last_message_orders_unpinned_chats() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let store = Store::open(file.path()).unwrap();
        let data = sample();
        store.save_chat_data(&data, false, || false).unwrap();
        let rooms = store.chat_catalog().unwrap().conversations;
        let group = &rooms[0];
        let direct = &rooms[1];
        assert_eq!(group.latest_ms, Some(20));
        assert_eq!(direct.latest_ms, Some(5));
        assert!(
            !store
                .set_chat_preferences(&direct.scope(), true, true)
                .unwrap()
        );
        assert!(
            store
                .set_chat_preferences(&group.scope(), false, true)
                .unwrap()
        );
        assert!(
            store
                .set_chat_preferences(&direct.scope(), true, false)
                .unwrap()
        );
        drop(store);

        let store = Store::open(file.path()).unwrap();
        let reopened = store.chat_catalog().unwrap().conversations;
        assert_eq!(reopened[0].scope(), direct.scope());
        assert!(reopened[0].pinned && !reopened[0].favorite);
        assert!(reopened[1].favorite && !reopened[1].pinned);
        assert!(
            store
                .set_chat_preferences(&direct.scope(), false, false)
                .unwrap()
        );
        assert_eq!(
            store.chat_catalog().unwrap().conversations[0].scope(),
            group.scope()
        );
    }

    #[test]
    fn cancellation_rolls_back_and_report_deletion_keeps_imported_messages() {
        use crate::Collection;
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("analyzer.sqlite")).unwrap();
        let calls = std::cell::Cell::new(0);
        let data = sample();
        let result = store.save_chat_data(&data, true, || {
            calls.set(calls.get() + 1);
            calls.get() > 2
        });
        assert!(matches!(result, Err(StorageError::Cancelled)));
        assert_eq!(store.chat_catalog().unwrap().status.message_count, 0);
        assert_eq!(store.chat_native_mark(Platform::Qq, "local").unwrap(), None);
        store.save_chat_data(&data, false, || false).unwrap();
        store
            .finish(
                "fingerprint",
                "report",
                &"saved output",
                "checkpoint",
                &"saved cursor",
            )
            .unwrap();
        store.put_chunk("retry", 0, &"current draft").unwrap();
        assert_eq!(store.clear_reports().unwrap(), 1);
        assert!(
            store
                .list::<String>(Collection::History)
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .list::<String>(Collection::Checkpoints)
                .unwrap()
                .is_empty()
        );
        assert!(store.chunk::<String>("retry", 0).unwrap().is_none());
        assert_eq!(store.chat_catalog().unwrap().status.message_count, 4);
        assert_eq!(store.clean_chats(None).unwrap(), 4);
        assert_eq!(store.chat_catalog().unwrap().status.message_count, 0);
    }
}
