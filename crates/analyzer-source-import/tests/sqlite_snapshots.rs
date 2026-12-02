use analyzer_source::{
    ChatSource, Content, ContentPart, ConversationKind, Platform, Query, SourceError,
};
use analyzer_source_import::ImportedSource;
use rusqlite::Connection;
use std::path::Path;

fn qq_fixture(path: &Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(
        r#"
        CREATE TABLE c2c_messages (
            msg_id INTEGER PRIMARY KEY, timestamp INTEGER NOT NULL, direction INTEGER NOT NULL,
            sender_uid TEXT NOT NULL, sender_qq INTEGER, peer_uid TEXT NOT NULL, peer_qq INTEGER NOT NULL,
            msg_type INTEGER NOT NULL, content_type INTEGER, proto_ver TEXT, inner_ts INTEGER, text TEXT, content TEXT
        );
        CREATE TABLE group_messages (
            msg_id INTEGER PRIMARY KEY, timestamp INTEGER NOT NULL, direction INTEGER NOT NULL,
            sender_uid TEXT NOT NULL, sender_qq INTEGER, group_id TEXT NOT NULL, group_qq INTEGER NOT NULL,
            msg_type INTEGER NOT NULL, subtype INTEGER, content_type INTEGER, text TEXT, parse_status TEXT NOT NULL, content TEXT
        );
        INSERT INTO c2c_messages VALUES (10, 1790000000, 1, 'u_self', 1001, 'u_peer', 1002, 2, 1, '1', NULL, NULL, '{"type":"text","text":"私聊文本"}');
        INSERT INTO group_messages VALUES (10, 1790000001, 0, 'u_peer', 1002, '3001', 3001, 2, NULL, NULL, '群聊文字', 'typed', '{"type":"mixed","segments":[{"type":"text","text":"群聊文字"},{"type":"image","cdn_url":"https://example.com/not-read"}]}');
        "#,
    )
    .unwrap();
    db
}

#[tokio::test]
async fn imports_qqbackup_messages_and_leaves_the_snapshot_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("聊天 #1.db");
    drop(qq_fixture(&path));
    let before = std::fs::read(&path).unwrap();
    let source = ImportedSource::from_path(&path).unwrap();
    assert_eq!(source.accounts()[0].platform, Platform::Qq);
    assert_eq!(source.detect().message_count, 2);
    assert!(source.detect().attachments);
    let group_query = Query {
        kinds: vec![ConversationKind::Group],
        ..Query::default()
    };
    let messages = source.query(&group_query, None, 10).await.unwrap().messages;
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].id, "10");
    assert!(messages[0].sender_name.starts_with("未命名成员"));
    assert!(!messages[0].is_self);
    assert_eq!(messages[0].timestamp_ms, 1_790_000_001_000);
    assert!(
        matches!(&messages[0].content, Content::Mixed { parts } if matches!(&parts[1], ContentPart::Image { attachment, .. } if attachment.data_base64.is_none()))
    );
    let direct_query = Query {
        kinds: vec![ConversationKind::Direct],
        ..Query::default()
    };
    let direct = source
        .query(&direct_query, None, 10)
        .await
        .unwrap()
        .messages;
    assert!(direct[0].is_self);
    assert_eq!(direct[0].text_parts().collect::<Vec<_>>(), ["私聊文本"]);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn imports_wechat_rows_group_senders_and_missing_contacts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("decoded.db");
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        r#"
        CREATE TABLE rcontact (username TEXT, conRemark TEXT, nickname TEXT);
        CREATE TABLE message (
           msgId INTEGER PRIMARY KEY, msgSvrId INTEGER, type INTEGER, isSend INTEGER,
           createTime INTEGER, talker TEXT, content TEXT, imgPath TEXT
        );
        INSERT INTO rcontact VALUES ('room@chatroom', '', '测试群'), ('wxid_speaker', '已备注', '昵称');
        INSERT INTO message VALUES (1, 123, 1, 0, 1790000000001, 'room@chatroom', 'wxid_speaker:' || char(10) || '群聊正文', NULL);
        INSERT INTO message VALUES (2, 0, 1, 1, 1790000000002, 'deleted_contact', '自发正文', NULL);
        INSERT INTO message VALUES (3, 125, 3, 0, 1790000000003, 'room@chatroom', 'wxid_speaker:' || char(10) || '<img/>', 'img2');
        INSERT INTO message VALUES (4, 126, 10000, 0, 1790000000004, 'room@chatroom', '已添加成员', NULL);
        "#,
    ).unwrap();
    drop(db);
    let before = std::fs::read(&path).unwrap();
    let source = ImportedSource::from_path(&path).unwrap();
    assert_eq!(source.accounts()[0].platform, Platform::Wechat);
    assert_eq!(source.detect().message_count, 4);
    assert!(
        source
            .conversations()
            .iter()
            .any(|chat| chat.name == "测试群")
    );
    assert!(
        source
            .conversations()
            .iter()
            .any(|chat| chat.name == "deleted_contact")
    );
    let query = Query {
        include_images: true,
        include_system: true,
        ..Query::default()
    };
    let rows = source.query(&query, None, 20).await.unwrap().messages;
    assert_eq!(rows[0].sender_name, "已备注");
    assert_eq!(rows[0].text_parts().collect::<Vec<_>>(), ["群聊正文"]);
    assert_eq!(rows[1].id, "local:2");
    assert!(rows[1].is_self);
    assert!(matches!(rows[2].content, Content::Image { .. }));
    assert!(matches!(rows[3].content, Content::System { .. }));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn refuses_native_qq_and_wal_mode_until_a_complete_snapshot_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("nt_msg.db");
    std::fs::write(&raw, b"SQLite header 3\0demo-not-a-real-database").unwrap();
    assert!(
        matches!(ImportedSource::from_path(&raw), Err(SourceError::Format(reason)) if reason.contains("结构化 SQLite"))
    );

    let exported = dir.path().join("nt_msg_export.db");
    let db = qq_fixture(&exported);
    assert_eq!(
        db.query_row("PRAGMA journal_mode=WAL", [], |row| row.get::<_, String>(0))
            .unwrap(),
        "wal"
    );
    db.execute("UPDATE c2c_messages SET text = 'WAL 中的更新'", [])
        .unwrap();
    let copy = dir.path().join("独立快照.db");
    db.execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    let raw_copy = dir.path().join("仅主文件.db");
    std::fs::copy(&exported, &raw_copy).unwrap();
    assert!(
        matches!(ImportedSource::from_path(&raw_copy), Err(SourceError::Format(reason)) if reason.contains("WAL 模式"))
    );
    let snapshot = ImportedSource::from_path(&copy).unwrap();
    assert_eq!(snapshot.detect().message_count, 2);
    let direct = Query {
        kinds: vec![ConversationKind::Direct],
        ..Query::default()
    };
    let rows = snapshot.query(&direct, None, 10).await.unwrap().messages;
    assert_eq!(rows[0].text_parts().collect::<Vec<_>>(), ["WAL 中的更新"]);
    assert!(
        matches!(ImportedSource::from_path(&exported), Err(SourceError::Format(reason)) if reason.contains("完整"))
    );
}
