use analyzer_provider::*;
use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header, method, path},
};

fn profile(uri: &str, protocol: Protocol, stream: bool) -> Profile {
    serde_json::from_value(json!({
        "id":"test", "name":"Test", "protocol":protocol, "base_url":format!("{uri}/v1"),
        "model":"model", "vision":true, "stream":stream, "context_window":4096, "timeout_seconds":2,
        "allow_lan_http":true
    }))
    .unwrap()
}

#[tokio::test]
async fn chat_completions_multimodal_stream_and_usage() {
    let server = MockServer::start().await;
    let sse = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"图文\"}}]}\r\n\r\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":18,\"completion_tokens\":5,\"prompt_tokens_details\":{\"cached_tokens\":3}}}\n\n",
        "data: [DONE]\n\n"
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("Authorization", "Bearer testing"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(sse, "text/event-stream"))
        .expect(1)
        .mount(&server)
        .await;
    let provider = OpenAiProvider::new(
        profile(&server.uri(), Protocol::OpenaiChatCompletions, true),
        &Credentials {
            api_key: "testing".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let parts = [
        Part::Text("before".into()),
        Part::Image("data:image/jpeg;base64,QUJD".into()),
        Part::Text("after".into()),
    ];
    let completion = provider.complete("system", &parts, &|_| {}).await.unwrap();
    assert_eq!(completion.text, "图文");
    assert_eq!(completion.usage.cached_input_tokens, Some(3));
    assert_eq!(completion.usage.reasoning_tokens, None);
    let requests = server.received_requests().await.unwrap();
    let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    let content = sent["messages"][1]["content"].as_array().unwrap();
    assert_eq!(content[0]["text"], "before");
    assert_eq!(
        content[1]["image_url"]["url"],
        "data:image/jpeg;base64,QUJD"
    );
    assert_eq!(content[2]["text"], "after");
    assert!(sent.get("temperature").is_none());
}

#[tokio::test]
async fn responses_uses_its_own_formats_and_model_discovery() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/v1/responses")).respond_with(ResponseTemplate::new(200).set_body_raw(
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"测试\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"测试\"}]}],\"usage\":{\"input_tokens\":9,\"output_tokens\":12,\"output_tokens_details\":{\"reasoning_tokens\":4}}}}\n\n",
        "text/event-stream"
    )).expect(1).mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"data":[{"id":"b"},{"id":"a"},{"id":"b"}]})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let mut config = profile(&server.uri(), Protocol::OpenaiResponses, true);
    config.reasoning = true;
    config
        .parameters
        .insert("reasoning_effort".into(), json!("low"));
    let provider = OpenAiProvider::new(config, &Credentials::default()).unwrap();
    let result = provider
        .complete(
            "instructions",
            &[Part::Image("data:image/jpeg;base64,QUJD".into())],
            &|_| {},
        )
        .await
        .unwrap();
    assert_eq!(result.text, "测试");
    assert_eq!(result.usage.reasoning_tokens, Some(4));
    assert_eq!(provider.list_models().await.unwrap(), ["a", "b"]);
    let requests = server.received_requests().await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(body["input"][0]["content"][0]["type"], "input_image");
    assert_eq!(body["instructions"], "instructions");
    assert_eq!(body["store"], false);
    assert_eq!(body["reasoning"]["effort"], "low");
}

#[tokio::test]
async fn distinguishes_api_failures_and_rejects_truncated_sse() {
    let cases = [
        (401, "invalid_api_key", "HTTP 401"),
        (429, "rate_limit", "限流"),
        (429, "insufficient_quota", "配额"),
        (500, "internal", "HTTP 500"),
        (400, "context_length_exceeded", "上下文超限"),
        (404, "model_not_found", "模型不存在"),
    ];
    for (status, code, expected) in cases {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(status).set_body_json(
                    json!({"error":{"code":code,"message":"secrets must never echo"}}),
                ),
            )
            .mount(&server)
            .await;
        let model = OpenAiProvider::new(
            profile(&server.uri(), Protocol::OpenaiChatCompletions, false),
            &Credentials::default(),
        )
        .unwrap();
        let error = model
            .complete("test", &[Part::Text("text".into())], &|_| {})
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("secrets"));
    }
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
            "text/event-stream",
        ))
        .mount(&server)
        .await;
    let model = OpenAiProvider::new(
        profile(&server.uri(), Protocol::OpenaiChatCompletions, true),
        &Credentials::default(),
    )
    .unwrap();
    assert!(
        model
            .complete("test", &[], &|_| {})
            .await
            .unwrap_err()
            .to_string()
            .contains("结束事件")
    );
}

#[tokio::test]
async fn rejects_public_http_and_does_not_send_unapproved_redirect() {
    let credentials = Credentials {
        api_key: "secret".into(),
        ..Default::default()
    };
    assert!(matches!(
        OpenAiProvider::new(
            profile("http://example.com", Protocol::OpenaiChatCompletions, false),
            &credentials
        ),
        Err(ProviderError::Config(_))
    ));
    let server = MockServer::start().await;
    let redirect = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(307).insert_header("Location", redirect.uri()))
        .mount(&server)
        .await;
    let model = OpenAiProvider::new(
        profile(&server.uri(), Protocol::OpenaiChatCompletions, false),
        &credentials,
    )
    .unwrap();
    assert!(model.complete("test", &[], &|_| {}).await.is_err());
    assert!(redirect.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn explicit_reasoning_levels_use_protocol_specific_fields_and_default_is_omitted() {
    let server = MockServer::start().await;
    for protocol in [Protocol::OpenaiChatCompletions, Protocol::OpenaiResponses] {
        let endpoint = match protocol {
            Protocol::OpenaiChatCompletions => "/v1/chat/completions",
            Protocol::OpenaiResponses => "/v1/responses",
        };
        Mock::given(path(endpoint))
            .respond_with(ResponseTemplate::new(200).set_body_json(match protocol {
                Protocol::OpenaiChatCompletions => json!({"choices":[{"message":{"content":"ok"}}]}),
                Protocol::OpenaiResponses => json!({"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"ok"}]}]}),
            }))
            .expect(2).mount(&server).await;
        for effort in [None, Some(ReasoningEffort::High)] {
            let mut config = profile(&server.uri(), protocol, false);
            config.reasoning_effort = effort;
            let provider = OpenAiProvider::new(config, &Credentials::default()).unwrap();
            provider.complete("test", &[], &|_| {}).await.unwrap();
        }
    }
    let requests = server.received_requests().await.unwrap();
    let bodies = requests
        .iter()
        .map(|request| request.body_json::<serde_json::Value>().unwrap())
        .collect::<Vec<_>>();
    assert!(bodies[0].get("reasoning_effort").is_none());
    assert_eq!(bodies[1]["reasoning_effort"], "high");
    assert!(bodies[2].get("reasoning").is_none());
    assert_eq!(bodies[3]["reasoning"]["effort"], "high");
}
