use serde_json::{Value, json};
use std::{path::Path, process::Command};

#[test]
fn local_cli_imports_queries_and_remembers_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("chats.sqlite3");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mock/sample.json");
    let run = |args: &[&str]| -> Value {
        let process = Command::new(env!("CARGO_BIN_EXE_chat-analyzer"))
            .arg("--db")
            .arg(&db)
            .args(args)
            .output()
            .unwrap();
        assert!(
            process.status.success(),
            "{}",
            String::from_utf8_lossy(&process.stderr)
        );
        serde_json::from_slice(&process.stdout).unwrap()
    };
    assert_eq!(run(&["import", fixture.to_str().unwrap()])["imported"], 8);
    let group = json!({"platform":"mock","account_id":"demo","conversation_id":"release"});
    let query = dir.path().join("query.json");
    std::fs::write(&query, json!({"scopes":[group],"limit":2}).to_string()).unwrap();
    let selected = run(&["search", "--query", query.to_str().unwrap()]);
    assert_eq!(selected["rows"].as_array().unwrap().len(), 2);
    assert_eq!(selected["rows"][0]["scope"], group);

    let scope = dir.path().join("scope.json");
    std::fs::write(&scope, group.to_string()).unwrap();
    run(&[
        "preferences",
        "--scope",
        scope.to_str().unwrap(),
        "--pinned",
        "--favorite",
    ]);
    let catalog = run(&["catalog"]);
    assert_eq!(catalog["conversations"][0]["id"], "release");
    assert_eq!(catalog["conversations"][0]["favorite"], true);
    assert_eq!(catalog["conversations"][0]["pinned"], true);
}
