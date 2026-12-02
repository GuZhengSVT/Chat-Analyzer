use analyzer_source::{ChatSource, ConversationKind, Query};
use analyzer_source_import::{NativeImport, NativeKind};
use std::{io, path::Path};
use zeroize::Zeroizing;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let kind = match args.next().as_deref() {
        Some("qq") => NativeKind::Qq,
        Some("wechat") => NativeKind::Wechat,
        _ => return Err("unknown source".into()),
    };
    let path = args.next().ok_or("missing staging path")?;
    let mut identifier = Zeroizing::new(String::new());
    io::stdin().read_line(&mut identifier)?;
    let source = NativeImport::default().load(kind, Path::new(&path), identifier.trim())?;
    let stats = source.detect();
    let query = Query {
        limit: 20000,
        ..Default::default()
    };
    let mut cursor = None;
    let mut text = 0;
    loop {
        let batch = source.query(&query, cursor.as_ref(), 1024).await?;
        text += batch
            .messages
            .iter()
            .filter(|message| message.text_parts().any(|part| !part.trim().is_empty()))
            .count();
        cursor = batch.next_before;
        if cursor.is_none() {
            break;
        }
    }
    println!(
        "rows={} conversations={} text_rows={text}",
        stats.message_count,
        source.conversations().len()
    );
    let groups: Vec<_> = source
        .conversations()
        .iter()
        .filter(|room| room.kind == ConversationKind::Group)
        .collect();
    let scopes: Vec<_> = groups.iter().map(|room| room.scope()).collect();
    let named_groups = groups
        .iter()
        .filter(|room| !room.name.starts_with("未命名群聊"))
        .count();
    let members = if scopes.is_empty() {
        vec![]
    } else {
        source.members(&scopes)?
    };
    let named_members = members
        .iter()
        .filter(|member| {
            !["未命名成员", "未知群成员", "未知发送者"]
                .iter()
                .any(|prefix| member.name.starts_with(prefix))
        })
        .count();
    println!(
        "groups={}; named_groups={named_groups}; members={}; named_members={named_members}",
        groups.len(),
        members.len()
    );
    Ok(())
}
