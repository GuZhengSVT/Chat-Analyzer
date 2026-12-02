use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::{Client, Response, StatusCode, Url, header};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, net::IpAddr, time::Duration};
use thiserror::Error;

pub type TextSink = dyn for<'a> Fn(&'a str) + Send + Sync;

const RESPONSE_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    OpenaiChatCompletions,
    OpenaiResponses,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub protocol: Protocol,
    pub base_url: String,
    pub model: String,
    pub credential_ref: Option<String>,
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    #[serde(default)]
    pub stream: bool,
    pub context_window: u32,
    pub max_output_tokens: Option<u32>,
    pub timeout_seconds: u64,
    #[serde(default)]
    pub allow_lan_http: bool,
    pub proxy: Option<String>,
    #[serde(default)]
    pub parameters: BTreeMap<String, Value>,
    #[serde(default)]
    pub extra_body: Map<String, Value>,
    pub prices: Option<Prices>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Prices {
    pub currency: String,
    pub input: f64,
    pub cached_input: Option<f64>,
    pub output: f64,
}

#[derive(Clone, Default, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
}

impl Prices {
    pub fn estimate(&self, usage: &Usage) -> Option<f64> {
        let input = usage.input_tokens?;
        let output = usage.output_tokens?;
        let input_cost = match (self.cached_input, usage.cached_input_tokens) {
            (None, _) => input as f64 * self.input,
            (Some(price), Some(cached)) if cached <= input => {
                (input - cached) as f64 * self.input + cached as f64 * price
            }
            _ => return None,
        };
        Some((input_cost + output as f64 * self.output) / 1_000_000.0)
    }
}

#[derive(Clone, Serialize)]
pub enum Part {
    Text(String),
    Image(String),
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Credentials {
    pub api_key: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Completion {
    pub text: String,
    pub usage: Usage,
    pub requests: u32,
}

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("模型配置错误：{0}")]
    Config(&'static str),
    #[error("模型接口认证失败（HTTP {0}）")]
    Auth(u16),
    #[error("模型接口余额或配额不足")]
    Balance,
    #[error("模型不存在或当前凭证无访问权限")]
    Model,
    #[error("模型拒绝了请求参数（HTTP {0}）")]
    Parameter(u16),
    #[error("模型返回上下文超限")]
    Context,
    #[error("模型接口限流（HTTP 429）")]
    RateLimit,
    #[error("模型服务异常（HTTP {0}）")]
    Server(u16),
    #[error("模型网络请求超时")]
    Timeout,
    #[error("无法连接模型服务或验证 TLS")]
    Network,
    #[error("模型响应无效：{0}")]
    Response(&'static str),
}

#[async_trait]
pub trait ModelProvider: Send + Sync {
    async fn complete(
        &self,
        prompt: &str,
        parts: &[Part],
        on_text: &TextSink,
    ) -> Result<Completion, ProviderError>;
    async fn list_models(&self) -> Result<Vec<String>, ProviderError>;
}

pub struct OpenAiProvider {
    profile: Profile,
    base: Url,
    client: Client,
    headers: header::HeaderMap,
}

impl Profile {
    fn checked_url(&self) -> Result<Url, ProviderError> {
        if self.model.trim().is_empty()
            || self.model.len() > 300
            || !(128..=4_000_000).contains(&self.context_window)
            || self
                .max_output_tokens
                .is_some_and(|n| n == 0 || n >= self.context_window)
            || !(1..=600).contains(&self.timeout_seconds)
        {
            return Err(ProviderError::Config("检查模型 ID、上下文、输出上限和超时"));
        }
        if let Some(prices) = &self.prices {
            let valid = |n: f64| n.is_finite() && n >= 0.0;
            if !matches!(prices.currency.as_str(), "CNY" | "USD")
                || !valid(prices.input)
                || !valid(prices.output)
                || prices.cached_input.is_some_and(|n| !valid(n))
            {
                return Err(ProviderError::Config("费用需要非负单价和 CNY 或 USD"));
            }
        }
        let url =
            Url::parse(self.base_url.trim()).map_err(|_| ProviderError::Config("Base URL 无效"))?;
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(ProviderError::Config("Base URL 不能含凭证、查询参数或片段"));
        }
        let host = url
            .host_str()
            .ok_or(ProviderError::Config("Base URL 缺少主机名"))?;
        let local = host.eq_ignore_ascii_case("localhost")
            || match host.trim_matches(['[', ']']).parse::<IpAddr>() {
                Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
                Ok(IpAddr::V6(ip)) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00,
                Err(_) => false,
            };
        if url.scheme() != "https" && !(url.scheme() == "http" && self.allow_lan_http && local) {
            return Err(ProviderError::Config(
                "请使用 HTTPS。局域网明文 HTTP 需主动开启，地址须为本机或私有 IP",
            ));
        }
        if let Some(proxy) = &self.proxy {
            let proxy_url = Url::parse(proxy).map_err(|_| ProviderError::Config("代理地址无效"))?;
            if !matches!(proxy_url.scheme(), "http" | "https" | "socks5" | "socks5h")
                || !proxy_url.username().is_empty()
                || proxy_url.password().is_some()
                || proxy_url.host().is_none()
                || proxy_url.query().is_some()
                || proxy_url.fragment().is_some()
            {
                return Err(ProviderError::Config(
                    "代理应使用无内嵌凭证的 HTTP、HTTPS 或 SOCKS5 URL",
                ));
            }
        }
        Ok(url)
    }

    pub fn validate(&self) -> Result<(), ProviderError> {
        self.checked_url().map(|_| ())
    }
}

impl OpenAiProvider {
    pub fn new(profile: Profile, credentials: &Credentials) -> Result<Self, ProviderError> {
        let base = profile.checked_url()?;
        let mut headers = header::HeaderMap::new();
        if !credentials.api_key.is_empty() {
            let mut value =
                header::HeaderValue::from_str(&format!("Bearer {}", credentials.api_key))
                    .map_err(|_| ProviderError::Config("API Key 格式无效"))?;
            value.set_sensitive(true);
            headers.insert(header::AUTHORIZATION, value);
        }
        for (name, value) in &credentials.headers {
            let name = header::HeaderName::try_from(name.as_str())
                .map_err(|_| ProviderError::Config("附加请求头名称无效"))?;
            if matches!(
                name.as_str(),
                "authorization"
                    | "host"
                    | "content-type"
                    | "content-length"
                    | "transfer-encoding"
                    | "connection"
                    | "proxy-authorization"
            ) {
                return Err(ProviderError::Config("附加请求头包含保留字段"));
            }
            let mut value = header::HeaderValue::from_str(value)
                .map_err(|_| ProviderError::Config("附加请求头值无效"))?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        let mut client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(profile.timeout_seconds));
        if let Some(proxy) = &profile.proxy {
            client = client.proxy(
                reqwest::Proxy::all(proxy).map_err(|_| ProviderError::Config("代理协议无效"))?,
            );
        }
        let client = client
            .build()
            .map_err(|_| ProviderError::Config("无法初始化网络连接"))?;
        Ok(Self {
            profile,
            base,
            client,
            headers,
        })
    }

    fn url(&self, endpoint: &str) -> Url {
        let mut url = self.base.clone();
        let path = self.base.path().trim_end_matches('/');
        let root = path
            .strip_suffix("/chat/completions")
            .or_else(|| path.strip_suffix("/responses"))
            .unwrap_or(path);
        url.set_path(&format!("{root}/{endpoint}"));
        url
    }

    fn body(&self, prompt: &str, parts: &[Part]) -> Result<Value, ProviderError> {
        let responses = self.profile.protocol == Protocol::OpenaiResponses;
        let content = parts
            .iter()
            .map(|part| match (responses, part) {
                (true, Part::Text(text)) => json!({"type":"input_text","text":text}),
                (true, Part::Image(url)) => json!({"type":"input_image","image_url":url}),
                (false, Part::Text(text)) => json!({"type":"text","text":text}),
                (false, Part::Image(url)) => json!({"type":"image_url","image_url":{"url":url}}),
            })
            .collect::<Vec<_>>();
        let mut body = if responses {
            json!({"model": self.profile.model, "instructions": prompt, "input": [{"role":"user","content": content}], "stream": self.profile.stream, "store": false})
        } else {
            json!({"model": self.profile.model, "messages": [{"role":"system","content":prompt}, {"role":"user","content":content}], "stream":self.profile.stream})
        };
        let data = body.as_object_mut().expect("object literal");
        if self.profile.stream && !responses {
            data.insert("stream_options".into(), json!({"include_usage":true}));
        }
        if let Some(tokens) = self.profile.max_output_tokens {
            data.insert(
                if responses {
                    "max_output_tokens"
                } else {
                    "max_completion_tokens"
                }
                .into(),
                json!(tokens),
            );
        }
        for (name, value) in &self.profile.parameters {
            if value.is_null() {
                continue;
            }
            match name.as_str() {
                "temperature" | "top_p" => {
                    data.insert(name.clone(), value.clone());
                }
                "frequency_penalty" | "presence_penalty" if !responses => {
                    data.insert(name.clone(), value.clone());
                }
                "reasoning_effort" if self.profile.reasoning && responses => {
                    data.insert("reasoning".into(), json!({"effort": value}));
                }
                "reasoning_effort" if self.profile.reasoning => {
                    data.insert(name.clone(), value.clone());
                }
                _ => {}
            }
        }
        for (name, value) in &self.profile.extra_body {
            if matches!(
                name.as_str(),
                "model"
                    | "input"
                    | "instructions"
                    | "messages"
                    | "stream"
                    | "store"
                    | "previous_response_id"
                    | "conversation"
                    | "tools"
                    | "tool_choice"
                    | "background"
            ) {
                return Err(ProviderError::Config("附加 JSON 中含保留字段"));
            }
            data.insert(name.clone(), value.clone());
        }
        if let Some(effort) = self.profile.reasoning_effort {
            if responses {
                let mut reasoning = data
                    .remove("reasoning")
                    .and_then(|value| value.as_object().cloned())
                    .unwrap_or_default();
                reasoning.insert("effort".into(), json!(effort));
                data.insert("reasoning".into(), Value::Object(reasoning));
            } else {
                data.insert("reasoning_effort".into(), json!(effort));
            }
        }
        Ok(body)
    }
}

#[async_trait]
impl ModelProvider for OpenAiProvider {
    async fn complete(
        &self,
        prompt: &str,
        parts: &[Part],
        on_text: &TextSink,
    ) -> Result<Completion, ProviderError> {
        if !self.profile.vision && parts.iter().any(|part| matches!(part, Part::Image(_))) {
            return Err(ProviderError::Config("当前模型配置未启用图片能力"));
        }
        let endpoint = match self.profile.protocol {
            Protocol::OpenaiChatCompletions => "chat/completions",
            Protocol::OpenaiResponses => "responses",
        };
        let body = self.body(prompt, parts)?;
        let mut requests = 0;
        let response = loop {
            let response = self
                .client
                .post(self.url(endpoint))
                .headers(self.headers.clone())
                .json(&body)
                .send()
                .await
                .map_err(network_error)?;
            requests += 1;
            if response.status() == StatusCode::TOO_MANY_REQUESTS && requests == 1 {
                let retry = response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok());
                if let Some(delay @ 0..=15) = retry {
                    drop(response);
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                    continue;
                }
            }
            break checked(response).await?;
        };
        let (text, usage) = if self.profile.stream {
            stream_completion(response, self.profile.protocol, on_text).await?
        } else {
            let value = read_json(response).await?;
            let result = completed_json(&value, self.profile.protocol)?;
            on_text(&result.0);
            result
        };
        if text.trim().is_empty() {
            return Err(ProviderError::Response("模型没有返回可显示文本"));
        }
        Ok(Completion {
            text,
            usage,
            requests,
        })
    }

    async fn list_models(&self) -> Result<Vec<String>, ProviderError> {
        let response = self
            .client
            .get(self.url("models"))
            .headers(self.headers.clone())
            .send()
            .await
            .map_err(network_error)?;
        let response = checked(response).await?;
        let body = read_json(response).await?;
        let list = body
            .get("data")
            .and_then(Value::as_array)
            .ok_or(ProviderError::Response("模型列表缺少 data 数组"))?;
        let mut ids = list
            .iter()
            .filter_map(|item| item["id"].as_str())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        Ok(ids)
    }
}

fn network_error(error: reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        ProviderError::Timeout
    } else {
        ProviderError::Network
    }
}

async fn checked(response: Response) -> Result<Response, ProviderError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let number = status.as_u16();
    let body = read_json(response).await.unwrap_or(Value::Null);
    let code = body["error"]["code"].as_str().unwrap_or_default();
    Err(match (number, code) {
        (402, _)
        | (_, "insufficient_quota" | "billing_hard_limit_reached" | "insufficient_balance") => {
            ProviderError::Balance
        }
        (401 | 403, _) => ProviderError::Auth(number),
        (404, _) | (_, "model_not_found") => ProviderError::Model,
        (_, "context_length_exceeded" | "context_window_exceeded") | (413, _) => {
            ProviderError::Context
        }
        (429, _) => ProviderError::RateLimit,
        (500..=599, _) => ProviderError::Server(number),
        _ => ProviderError::Parameter(number),
    })
}

async fn read_json(response: Response) -> Result<Value, ProviderError> {
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(next) = stream.next().await {
        let next = next.map_err(network_error)?;
        if bytes.len() + next.len() > RESPONSE_LIMIT {
            return Err(ProviderError::Response("响应超过 4 MiB"));
        }
        bytes.extend_from_slice(&next);
    }
    serde_json::from_slice(&bytes).map_err(|_| ProviderError::Response("期待 JSON"))
}

fn usage(value: &Value, protocol: Protocol) -> Usage {
    let (input, output, input_details, output_details) = match protocol {
        Protocol::OpenaiChatCompletions => (
            "prompt_tokens",
            "completion_tokens",
            "prompt_tokens_details",
            "completion_tokens_details",
        ),
        Protocol::OpenaiResponses => (
            "input_tokens",
            "output_tokens",
            "input_tokens_details",
            "output_tokens_details",
        ),
    };
    Usage {
        input_tokens: value[input].as_u64(),
        cached_input_tokens: value[input_details]["cached_tokens"].as_u64(),
        output_tokens: value[output].as_u64(),
        reasoning_tokens: value[output_details]["reasoning_tokens"].as_u64(),
    }
}

fn completed_json(value: &Value, protocol: Protocol) -> Result<(String, Usage), ProviderError> {
    let text = match protocol {
        Protocol::OpenaiChatCompletions => {
            if value["choices"][0]["finish_reason"] == "length" {
                return Err(ProviderError::Response(
                    "输出触及配置上限，请调整输出 Token",
                ));
            }
            value["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        }
        Protocol::OpenaiResponses => {
            if matches!(
                value["status"].as_str(),
                Some("failed" | "incomplete" | "cancelled")
            ) {
                return Err(ProviderError::Response("模型未完成生成"));
            }
            value["output"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|item| item["type"] == "message")
                .flat_map(|item| item["content"].as_array().into_iter().flatten())
                .filter(|part| part["type"] == "output_text")
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    Ok((text, usage(&value["usage"], protocol)))
}

async fn stream_completion(
    response: Response,
    protocol: Protocol,
    on_text: &TextSink,
) -> Result<(String, Usage), ProviderError> {
    let mut stream = response.bytes_stream();
    let mut line = Vec::new();
    let mut data = Vec::new();
    let mut text = String::new();
    let mut totals = Usage::default();
    while let Some(next) = stream.next().await {
        for byte in next.map_err(network_error)? {
            if byte != b'\n' {
                if line.len() >= RESPONSE_LIMIT {
                    return Err(ProviderError::Response("SSE 行过长"));
                }
                line.push(byte);
                continue;
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.is_empty() && !data.is_empty() {
                data.pop();
                if protocol == Protocol::OpenaiChatCompletions && data == b"[DONE]" {
                    return Ok((text, totals));
                }
                let event: Value = serde_json::from_slice(&data)
                    .map_err(|_| ProviderError::Response("SSE 事件不可解析"))?;
                data.clear();
                if !event["error"].is_null()
                    || matches!(
                        event["type"].as_str(),
                        Some("error" | "response.failed" | "response.incomplete")
                    )
                {
                    return Err(ProviderError::Response("模型中断流式输出"));
                }
                if protocol == Protocol::OpenaiResponses && event["type"] == "response.completed" {
                    let (finished, actual) = completed_json(&event["response"], protocol)?;
                    return Ok((if finished.is_empty() { text } else { finished }, actual));
                }
                if event["choices"][0]["finish_reason"] == "length" {
                    return Err(ProviderError::Response(
                        "输出触及配置上限，请调整输出 Token",
                    ));
                }
                if !event["usage"].is_null() {
                    totals = usage(&event["usage"], protocol);
                }
                let delta = match protocol {
                    Protocol::OpenaiResponses if event["type"] == "response.output_text.delta" => {
                        event["delta"].as_str()
                    }
                    Protocol::OpenaiResponses => None,
                    Protocol::OpenaiChatCompletions => {
                        event["choices"][0]["delta"]["content"].as_str()
                    }
                };
                if let Some(delta) = delta {
                    if text.len() + delta.len() > RESPONSE_LIMIT {
                        return Err(ProviderError::Response("流式文本超过 4 MiB"));
                    }
                    text.push_str(delta);
                    on_text(delta);
                }
            } else if let Some(value) = line.strip_prefix(b"data:") {
                let value = value.strip_prefix(b" ").unwrap_or(value);
                if data.len() + value.len() + 1 > RESPONSE_LIMIT {
                    return Err(ProviderError::Response("SSE 事件过长"));
                }
                data.extend_from_slice(value);
                data.push(b'\n');
            }
            line.clear();
        }
    }
    Err(ProviderError::Response("SSE 在结束事件之前断开，可以重试"))
}
