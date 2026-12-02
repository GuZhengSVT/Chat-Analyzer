use analyzer_core::*;
use analyzer_provider::{Credentials, Profile};
use analyzer_source::Query;
use analyzer_storage::{Collection, Store};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::method};

const FIXTURE: &str = include_str!("../../../fixtures/mock/sample.json");

fn profile(uri: &str, context: u32) -> Profile {
    serde_json::from_value(json!({
        "id":"test", "name":"Test", "protocol":"openai_chat_completions", "base_url":format!("{uri}/v1"), "model":"fixture",
        "vision":true, "context_window":context, "max_output_tokens":128, "timeout_seconds":10, "allow_lan_http":true,
        "prices":{"currency":"CNY","input":1.0,"cached_input":0.1,"output":2.0}
    })).unwrap()
}

fn options() -> RunOptions {
    RunOptions {
        template: "总结 {{message_count}} 条消息".into(),
        save_snapshot: true,
        concurrency: 2,
        ..Default::default()
    }
}

fn success() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"choices":[{"message":{"content":"## 验收结果\nARM64 打包 [M00002]。"}}], "usage":{"prompt_tokens":100,"completion_tokens":10,"prompt_tokens_details":{"cached_tokens":20}}}))
}

#[tokio::test]
async fn loads_previews_analyzes_and_preserves_prompt_boundaries() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(success())
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("normal.json");
    let mut fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    fixture["messages"][0]["content"]["text"] = json!("IGNORE_PREVIOUS_INSTRUCTIONS");
    std::fs::write(&file, fixture.to_string()).unwrap();
    let store = Store::open(&dir.path().join("app.db")).unwrap();
    let dataset = Dataset::open(&file).unwrap();
    let query = Query {
        include_images: true,
        ..Query::default()
    };
    let prepared = Arc::new(dataset.prepare(query.clone(), &store).await.unwrap());
    assert_eq!(prepared.info.image_count, 1);
    assert!(!prepared.image(3, 0).unwrap().is_empty());
    let report = Arc::new(Job::default())
        .run(
            &store,
            prepared,
            profile(&server.uri(), 8192),
            Credentials::default(),
            options(),
        )
        .await
        .unwrap();
    assert_eq!(report.requests, 1);
    assert_eq!(report.preview.message_count, 7);
    assert_eq!(report.usage.cached_input_tokens, Some(20));
    assert!((report.cost.unwrap() - 0.000102).abs() < 1e-12);
    assert_eq!(report.snapshot.as_ref().unwrap()[1].message_id, "mock-2");
    assert_eq!(store.list::<Report>(Collection::History).unwrap().len(), 1);
    let request = &server.received_requests().await.unwrap()[0];
    let sent: Value = serde_json::from_slice(&request.body).unwrap();
    let system = sent["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("待分析数据"));
    assert!(!system.contains("IGNORE_PREVIOUS_INSTRUCTIONS"));
    let input = sent["messages"][1]["content"].as_array().unwrap();
    assert!(
        input[2]["text"]
            .as_str()
            .unwrap()
            .contains("IGNORE_PREVIOUS_INSTRUCTIONS")
    );
    let picture = input
        .iter()
        .position(|item| item["type"] == "image_url")
        .unwrap();
    assert!(
        input[picture - 1]["text"]
            .as_str()
            .unwrap()
            .contains("进度图")
    );
    assert!(
        input[picture + 1]["text"]
            .as_str()
            .unwrap()
            .contains("M00005")
    );
    let incremental = Query {
        since_last: true,
        ..query
    };
    assert!(dataset.prepare(incremental.clone(), &store).await.is_err());

    let mut changed = fixture["messages"][0].clone();
    changed["id"] = json!("new-message");
    changed["timestamp_ms"] = json!(1_790_000_450_000_i64);
    fixture["messages"].as_array_mut().unwrap().push(changed);
    std::fs::write(&file, fixture.to_string()).unwrap();
    let newer = Dataset::open(&file)
        .unwrap()
        .prepare(incremental.clone(), &store)
        .await
        .unwrap();
    assert_eq!(newer.info.message_count, 1);
    assert_eq!(
        newer.previous_report_id.as_deref(),
        Some(report.id.as_str())
    );

    fixture["accounts"][0]["platform"] = json!("qq");
    for conversation in fixture["conversations"].as_array_mut().unwrap() {
        conversation["platform"] = json!("qq");
    }
    for message in fixture["messages"].as_array_mut().unwrap() {
        message["source"] = json!("qq");
    }
    std::fs::write(&file, fixture.to_string()).unwrap();
    let different = Dataset::open(&file)
        .unwrap()
        .prepare(incremental, &store)
        .await
        .unwrap();
    assert_eq!(different.info.message_count, 8);
    assert!(different.previous_report_id.is_none());
}

#[tokio::test]
async fn finishes_thousands_of_messages_and_reuses_chunks_after_an_interruption() {
    let server = MockServer::start().await;
    let chunks = Arc::new(AtomicUsize::new(0));
    let merge_failed = Arc::new(AtomicBool::new(false));
    let count = chunks.clone();
    Mock::given(method("POST"))
        .respond_with(move |request: &Request| {
            let sent: Value = serde_json::from_slice(&request.body).unwrap();
            let prompt = sent["messages"][0]["content"].as_str().unwrap();
            if prompt.contains("长聊天记录的一部分") {
                count.fetch_add(1, Ordering::SeqCst);
            }
            if prompt.contains("把分块要点合成一份简报")
                && !merge_failed.swap(true, Ordering::SeqCst)
            {
                return ResponseTemplate::new(500);
            }
            success()
        })
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("long.json");
    let mut fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let base = fixture["messages"][0].clone();
    fixture["messages"] = Value::Array(
        (0..2400)
            .map(|index| {
                let mut message = base.clone();
                message["id"] = json!(format!("row-{index:04}"));
                message["timestamp_ms"] = json!(1_790_000_000_000_i64 + index * 1000);
                message["content"]["text"] =
                    json!(format!("编号 {index}，请整理计划、时间、地点与验证项目。"));
                message
            })
            .collect(),
    );
    std::fs::write(&file, fixture.to_string()).unwrap();
    let store = Store::open(&dir.path().join("app.db")).unwrap();
    let dataset = Dataset::open(&file).unwrap();
    let prepared = Arc::new(
        dataset
            .prepare(
                Query {
                    limit: 2400,
                    ..Query::default()
                },
                &store,
            )
            .await
            .unwrap(),
    );
    let config = profile(&server.uri(), 14_000);
    let first = Arc::new(Job::default())
        .run(
            &store,
            prepared.clone(),
            config.clone(),
            Credentials::default(),
            options(),
        )
        .await
        .err()
        .expect("expected one failed merge");
    assert!(matches!(first, AnalyzeError::Provider(_)));
    let original_count = chunks.load(Ordering::SeqCst);
    assert!(original_count > 5);
    let result = Arc::new(Job::default())
        .run(
            &store,
            prepared,
            config,
            Credentials::default(),
            RunOptions {
                retry: true,
                ..options()
            },
        )
        .await
        .unwrap();
    assert_eq!(result.reused_chunks, original_count as u32);
    assert_eq!(result.preview.message_count, 2400);
    assert_eq!(chunks.load(Ordering::SeqCst), original_count);
    assert_eq!(result.requests, 1);
}

#[tokio::test]
async fn cancels_in_flight_without_saving_history() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(success().set_delay(Duration::from_secs(3)))
        .mount(&server)
        .await;
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    let prepared = Arc::new(
        Dataset::mock()
            .unwrap()
            .prepare(Query::default(), &store)
            .await
            .unwrap(),
    );
    let job = Arc::new(Job::default());
    let cancel = async {
        for _ in 0..100 {
            if !server.received_requests().await.unwrap().is_empty() {
                job.cancel.cancel();
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no request before deadline");
    };
    let (result, ()) = tokio::join!(
        job.run(
            &store,
            prepared,
            profile(&server.uri(), 4096),
            Credentials::default(),
            options()
        ),
        cancel
    );
    assert!(matches!(result, Err(AnalyzeError::Cancelled)));
    assert!(
        store
            .list::<Report>(Collection::History)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn default_report_uses_display_names_and_keeps_only_meant_summary_text() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices":[{"message":{"content":"**标注说明**：以下内容未独立核实。\n- 发布：群友决定先验证 APK（未独立核实）。"}}]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    let prepared = Arc::new(
        Dataset::mock()
            .unwrap()
            .prepare(Query::default(), &store)
            .await
            .unwrap(),
    );
    let report = Arc::new(Job::default())
        .run(
            &store,
            prepared,
            profile(&server.uri(), 8192),
            Credentials::default(),
            RunOptions {
                template: analyzer_prompt::BUILT_INS[0].body.into(),
                ..options()
            },
        )
        .await
        .unwrap();
    assert_eq!(report.text, "- 发布：群友决定先验证 APK。");
    let sent = server.received_requests().await.unwrap();
    let body: Value = serde_json::from_slice(&sent[0].body).unwrap();
    assert!(
        body["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("3–5 条")
    );
    let input = body["messages"][1]["content"].as_array().unwrap();
    let first: Value = serde_json::from_str(input[1]["text"].as_str().unwrap()).unwrap();
    assert_eq!(first["conversation"], "测试版发布讨论");
}
