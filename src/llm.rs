use crate::settings::{ChatProviderConfig, ChatProviderKind, EmbeddingProviderConfig, EmbeddingProviderKind};
use anyhow::{Context, Result, anyhow};
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

/// Role of a message in the LLM conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

/// A tool invocation requested by the LLM.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    /// Preserves provider-specific metadata (e.g. Gemini `extra_content.google.thought_signature`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_content: Option<Value>,
}

/// Normalized chat message shared across providers and mocks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: Role::System,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
        }
    }

    pub fn assistant(content: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
            tool_calls,
            tool_call_id: None,
        }
    }

    pub fn tool_result(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: Role::Tool,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: Some(tool_call_id.into()),
        }
    }
}

/// JSON-schema tool definition passed to the chat provider.
#[derive(Debug, Clone, Serialize)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Incremental stream items produced by an `LlmClient`.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamChunk {
    Delta(String),
    ToolCall(ToolCall),
    Done,
}

pub type LlmStream = Pin<Box<dyn Stream<Item = Result<StreamChunk>> + Send>>;
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Minimal provider-agnostic streaming chat completion trait.
pub trait LlmClient: Send + Sync {
    fn stream_chat<'a>(
        &'a self,
        config: &'a ChatProviderConfig,
        messages: &'a [Message],
        tools: &'a [ToolDef],
    ) -> BoxFuture<'a, Result<LlmStream>>;
}

/// Minimal embedding client trait.
pub trait EmbeddingClient: Send + Sync {
    fn embed<'a>(
        &'a self,
        config: &'a EmbeddingProviderConfig,
        inputs: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<Vec<f32>>>>;
}

/// Build an outbound HTTP client with bundled WebPKI root CAs on Android.
///
/// On Android, `reqwest` 0.13's default `rustls-platform-verifier` requires
/// JNI initialization and rejects some CRL-only certificates; passing Mozilla's
/// compiled-in roots via `tls_certs_only` avoids both issues cleanly.
fn build_http_client(timeout: Duration) -> reqwest::Client {
    let builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(timeout);

    #[cfg(target_os = "android")]
    let builder = {
        let certs = webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .filter_map(|der| reqwest::Certificate::from_der(der.as_ref()).ok());
        builder.tls_certs_only(certs)
    };

    builder.build().unwrap_or_else(|_| reqwest::Client::new())
}

/// `reqwest`-backed LLM client supporting OpenAI-compatible and Anthropic streaming APIs.
#[derive(Clone)]
pub struct ReqwestLlmClient {
    http: reqwest::Client,
}

impl Default for ReqwestLlmClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ReqwestLlmClient {
    pub fn new() -> Self {
        Self {
            http: build_http_client(Duration::from_secs(180)),
        }
    }
}

impl LlmClient for ReqwestLlmClient {
    fn stream_chat<'a>(
        &'a self,
        config: &'a ChatProviderConfig,
        messages: &'a [Message],
        tools: &'a [ToolDef],
    ) -> BoxFuture<'a, Result<LlmStream>> {
        Box::pin(async move {
            let base = config.base_url.trim().trim_end_matches('/');
            if base.is_empty() {
                return Err(anyhow!("chat base_url is not configured"));
            }
            if config.model.trim().is_empty() {
                return Err(anyhow!("chat model is not configured"));
            }

            match config.provider {
                ChatProviderKind::OpenAiCompatible => {
                    stream_openai(&self.http, config, base, messages, tools).await
                }
                ChatProviderKind::Anthropic => {
                    stream_anthropic(&self.http, config, base, messages, tools).await
                }
            }
        })
    }
}

/// `reqwest`-backed OpenAI-compatible embedding client.
#[derive(Clone)]
pub struct ReqwestEmbeddingClient {
    http: reqwest::Client,
}

impl Default for ReqwestEmbeddingClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ReqwestEmbeddingClient {
    pub fn new() -> Self {
        Self {
            http: build_http_client(Duration::from_secs(60)),
        }
    }
}

impl EmbeddingClient for ReqwestEmbeddingClient {
    fn embed<'a>(
        &'a self,
        config: &'a EmbeddingProviderConfig,
        inputs: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<Vec<f32>>>> {
        Box::pin(async move {
            if config.provider == EmbeddingProviderKind::None || inputs.is_empty() {
                return Ok(Vec::new());
            }
            let base = config.base_url.trim().trim_end_matches('/');
            if base.is_empty() || config.model.trim().is_empty() {
                return Err(anyhow!("embedding base_url or model is not configured"));
            }

            let url = format!("{base}/embeddings");
            let mut req = self.http.post(&url).json(&json!({
                "model": config.model,
                "input": inputs,
            }));
            if let Some(ref key) = config.api_key {
                if !key.trim().is_empty() {
                    req = req.bearer_auth(key.trim());
                }
            }

            let resp = req.send().await.context("embedding request failed")?;
            let status = resp.status();
            if !status.is_success() {
                let body = resp.text().await.unwrap_or_default();
                return Err(anyhow!(
                    "embedding provider returned HTTP {}: {}",
                    status.as_u16(),
                    truncate_err(&body)
                ));
            }

            #[derive(Deserialize)]
            struct EmbItem {
                index: usize,
                embedding: Vec<f32>,
            }
            #[derive(Deserialize)]
            struct EmbResp {
                data: Vec<EmbItem>,
            }

            let mut parsed: EmbResp = resp.json().await.context("invalid embedding response")?;
            parsed.data.sort_by_key(|item| item.index);
            Ok(parsed.data.into_iter().map(|i| i.embedding).collect())
        })
    }
}

#[derive(Default)]
struct PendingToolCall {
    id: String,
    name: String,
    args_json: String,
    extra_content: Option<Value>,
}

fn build_openai_messages(messages: &[Message]) -> Vec<Value> {
    messages
        .iter()
        .map(|m| match m.role {
            Role::System => json!({ "role": "system", "content": m.content }),
            Role::User => json!({ "role": "user", "content": m.content }),
            Role::Assistant => {
                if m.tool_calls.is_empty() {
                    json!({ "role": "assistant", "content": m.content })
                } else {
                    let tcs: Vec<Value> = m
                        .tool_calls
                        .iter()
                        .map(|tc| {
                            let mut obj = json!({
                                "id": tc.id,
                                "type": "function",
                                "function": {
                                    "name": tc.name,
                                    "arguments": serde_json::to_string(&tc.arguments).unwrap_or_else(|_| "{}".to_string()),
                                }
                            });
                            if let Some(ref ec) = tc.extra_content {
                                obj["extra_content"] = ec.clone();
                            }
                            obj
                        })
                        .collect();
                    let content_val = if m.content.is_empty() {
                        Value::Null
                    } else {
                        Value::String(m.content.clone())
                    };
                    json!({
                        "role": "assistant",
                        "content": content_val,
                        "tool_calls": tcs,
                    })
                }
            }
            Role::Tool => json!({
                "role": "tool",
                "tool_call_id": m.tool_call_id.as_deref().unwrap_or(""),
                "content": m.content,
            }),
        })
        .collect()
}

async fn stream_openai(
    http: &reqwest::Client,
    config: &ChatProviderConfig,
    base: &str,
    messages: &[Message],
    tools: &[ToolDef],
) -> Result<LlmStream> {
    let url = format!("{base}/chat/completions");
    let mapped_msgs = build_openai_messages(messages);

    let mut body = json!({
        "model": config.model,
        "messages": mapped_msgs,
        "stream": true,
    });
    if !tools.is_empty() {
        let mapped_tools: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters,
                    }
                })
            })
            .collect();
        body["tools"] = Value::Array(mapped_tools);
    }

    let mut req = http.post(&url).json(&body);
    if let Some(ref key) = config.api_key {
        if !key.trim().is_empty() {
            req = req.bearer_auth(key.trim());
        }
    }

    let resp = req.send().await.context("chat request failed")?;
    let status = resp.status();
    if !status.is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        return Err(anyhow!(
            "chat provider returned HTTP {}: {}",
            status.as_u16(),
            truncate_err(&err_body)
        ));
    }

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<StreamChunk>>(64);
    tokio::spawn(async move {
        if let Err(err) = pump_openai_sse(resp, &tx).await {
            let _ = tx.send(Err(err)).await;
        }
    });

    Ok(Box::pin(futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    })))
}

async fn pump_openai_sse(
    mut resp: reqwest::Response,
    tx: &tokio::sync::mpsc::Sender<Result<StreamChunk>>,
) -> Result<()> {
    let mut buf = String::new();
    let mut pending_tools: BTreeMap<usize, PendingToolCall> = BTreeMap::new();
    let mut done_sent = false;

    while let Some(chunk) = resp.chunk().await.context("failed reading SSE chunk")? {
        let text = String::from_utf8_lossy(&chunk);
        buf.push_str(&text);

        while let Some(nl) = buf.find('\n') {
            let line = buf[..nl].trim_end_matches('\r').to_string();
            buf.drain(..=nl);
            if process_openai_line(&line, &mut pending_tools, tx, &mut done_sent).await? {
                return Ok(());
            }
        }
    }

    if !buf.trim().is_empty() {
        let line = buf.trim_end_matches('\r').to_string();
        let _ = process_openai_line(&line, &mut pending_tools, tx, &mut done_sent).await?;
    }

    if !done_sent {
        flush_pending_tools(&mut pending_tools, tx).await;
        let _ = tx.send(Ok(StreamChunk::Done)).await;
    }
    Ok(())
}

async fn process_openai_line(
    line: &str,
    pending_tools: &mut BTreeMap<usize, PendingToolCall>,
    tx: &tokio::sync::mpsc::Sender<Result<StreamChunk>>,
    done_sent: &mut bool,
) -> Result<bool> {
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(false);
    };
    let payload = data.trim();
    if payload.is_empty() {
        return Ok(false);
    }
    if payload == "[DONE]" {
        flush_pending_tools(pending_tools, tx).await;
        let _ = tx.send(Ok(StreamChunk::Done)).await;
        *done_sent = true;
        return Ok(true);
    }

    let val: Value = match serde_json::from_str(payload) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };

    if let Some(err) = val.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()) {
        return Err(anyhow!("provider stream error: {err}"));
    }

    let Some(choice) = val.get("choices").and_then(|c| c.get(0)) else {
        return Ok(false);
    };

    if let Some(delta) = choice.get("delta") {
        if let Some(text) = delta.get("content").and_then(|c| c.as_str()) {
            if !text.is_empty() {
                let _ = tx.send(Ok(StreamChunk::Delta(text.to_string()))).await;
            }
        }
        if let Some(tcs) = delta.get("tool_calls").and_then(|t| t.as_array()) {
            for tc in tcs {
                let idx = tc.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
                let entry = pending_tools.entry(idx).or_default();
                if let Some(id) = tc.get("id").and_then(|i| i.as_str()) {
                    entry.id = id.to_string();
                }
                if let Some(ec) = tc.get("extra_content") {
                    if !ec.is_null() {
                        entry.extra_content = Some(ec.clone());
                    }
                }
                if let Some(func) = tc.get("function") {
                    if let Some(name) = func.get("name").and_then(|n| n.as_str()) {
                        entry.name.push_str(name);
                    }
                    if let Some(args) = func.get("arguments").and_then(|a| a.as_str()) {
                        entry.args_json.push_str(args);
                    }
                }
            }
        }
    }

    Ok(false)
}

async fn flush_pending_tools(
    pending_tools: &mut BTreeMap<usize, PendingToolCall>,
    tx: &tokio::sync::mpsc::Sender<Result<StreamChunk>>,
) {
    let items = std::mem::take(pending_tools);
    for (idx, tc) in items {
        if tc.name.is_empty() {
            continue;
        }
        let id = if tc.id.is_empty() {
            format!("call_{idx}")
        } else {
            tc.id
        };
        let arguments = if tc.args_json.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&tc.args_json).unwrap_or_else(|_| json!({ "raw": tc.args_json }))
        };
        let _ = tx
            .send(Ok(StreamChunk::ToolCall(ToolCall {
                id,
                name: tc.name,
                arguments,
                extra_content: tc.extra_content,
            })))
            .await;
    }
}

async fn stream_anthropic(
    http: &reqwest::Client,
    config: &ChatProviderConfig,
    base: &str,
    messages: &[Message],
    tools: &[ToolDef],
) -> Result<LlmStream> {
    let api_key = config
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Anthropic API key is required in settings"))?;

    let mut system_parts = Vec::new();
    let mut mapped_msgs: Vec<Value> = Vec::new();
    let mut pending_tool_results: Vec<Value> = Vec::new();

    for m in messages {
        if m.role != Role::Tool && !pending_tool_results.is_empty() {
            mapped_msgs.push(json!({
                "role": "user",
                "content": std::mem::take(&mut pending_tool_results),
            }));
        }

        match m.role {
            Role::System => system_parts.push(m.content.clone()),
            Role::User => mapped_msgs.push(json!({ "role": "user", "content": m.content })),
            Role::Assistant => {
                if m.tool_calls.is_empty() {
                    mapped_msgs.push(json!({ "role": "assistant", "content": m.content }));
                } else {
                    let mut blocks = Vec::new();
                    if !m.content.is_empty() {
                        blocks.push(json!({ "type": "text", "text": m.content }));
                    }
                    for tc in &m.tool_calls {
                        blocks.push(json!({
                            "type": "tool_use",
                            "id": tc.id,
                            "name": tc.name,
                            "input": tc.arguments,
                        }));
                    }
                    mapped_msgs.push(json!({ "role": "assistant", "content": blocks }));
                }
            }
            Role::Tool => {
                pending_tool_results.push(json!({
                    "type": "tool_result",
                    "tool_use_id": m.tool_call_id.as_deref().unwrap_or(""),
                    "content": m.content,
                }));
            }
        }
    }
    if !pending_tool_results.is_empty() {
        mapped_msgs.push(json!({
            "role": "user",
            "content": pending_tool_results,
        }));
    }

    let url = if base.ends_with("/v1") {
        format!("{base}/messages")
    } else {
        format!("{base}/v1/messages")
    };

    let mut body = json!({
        "model": config.model,
        "max_tokens": 4096,
        "system": system_parts.join("\n\n"),
        "messages": mapped_msgs,
        "stream": true,
    });
    if !tools.is_empty() {
        let mapped_tools: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters,
                })
            })
            .collect();
        body["tools"] = Value::Array(mapped_tools);
    }

    let resp = http
        .post(&url)
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&body)
        .send()
        .await
        .context("Anthropic request failed")?;

    let status = resp.status();
    if !status.is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        return Err(anyhow!(
            "Anthropic returned HTTP {}: {}",
            status.as_u16(),
            truncate_err(&err_body)
        ));
    }

    let (tx, rx) = tokio::sync::mpsc::channel::<Result<StreamChunk>>(64);
    tokio::spawn(async move {
        if let Err(err) = pump_anthropic_sse(resp, &tx).await {
            let _ = tx.send(Err(err)).await;
        }
    });

    Ok(Box::pin(futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    })))
}

async fn pump_anthropic_sse(
    mut resp: reqwest::Response,
    tx: &tokio::sync::mpsc::Sender<Result<StreamChunk>>,
) -> Result<()> {
    let mut buf = String::new();
    let mut pending_tools: BTreeMap<usize, PendingToolCall> = BTreeMap::new();
    let mut done_sent = false;

    while let Some(chunk) = resp.chunk().await.context("failed reading Anthropic SSE")? {
        buf.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(nl) = buf.find('\n') {
            let line = buf[..nl].trim_end_matches('\r').to_string();
            buf.drain(..=nl);
            if process_anthropic_line(&line, &mut pending_tools, tx, &mut done_sent).await? {
                return Ok(());
            }
        }
    }

    if !done_sent {
        flush_pending_tools(&mut pending_tools, tx).await;
        let _ = tx.send(Ok(StreamChunk::Done)).await;
    }
    Ok(())
}

async fn process_anthropic_line(
    line: &str,
    pending_tools: &mut BTreeMap<usize, PendingToolCall>,
    tx: &tokio::sync::mpsc::Sender<Result<StreamChunk>>,
    done_sent: &mut bool,
) -> Result<bool> {
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(false);
    };
    let payload = data.trim();
    if payload.is_empty() {
        return Ok(false);
    }

    let val: Value = match serde_json::from_str(payload) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };

    let event_type = val.get("type").and_then(|t| t.as_str()).unwrap_or("");
    match event_type {
        "content_block_start" => {
            let idx = val.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
            if let Some(block) = val.get("content_block") {
                if block.get("type").and_then(|t| t.as_str()) == Some("tool_use") {
                    let id = block
                        .get("id")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .to_string();
                    let name = block
                        .get("name")
                        .and_then(|s| s.as_str())
                        .unwrap_or("")
                        .to_string();
                    pending_tools.insert(
                        idx,
                        PendingToolCall {
                            id,
                            name,
                            args_json: String::new(),
                            extra_content: None,
                        },
                    );
                }
            }
        }
        "content_block_delta" => {
            let idx = val.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
            if let Some(delta) = val.get("delta") {
                match delta.get("type").and_then(|t| t.as_str()) {
                    Some("text_delta") => {
                        if let Some(text) = delta.get("text").and_then(|s| s.as_str()) {
                            if !text.is_empty() {
                                let _ = tx.send(Ok(StreamChunk::Delta(text.to_string()))).await;
                            }
                        }
                    }
                    Some("input_json_delta") => {
                        if let Some(part) = delta.get("partial_json").and_then(|s| s.as_str()) {
                            if let Some(entry) = pending_tools.get_mut(&idx) {
                                entry.args_json.push_str(part);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        "content_block_stop" => {
            let idx = val.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as usize;
            if let Some(tc) = pending_tools.remove(&idx) {
                let arguments = if tc.args_json.trim().is_empty() {
                    json!({})
                } else {
                    serde_json::from_str(&tc.args_json)
                        .unwrap_or_else(|_| json!({ "raw": tc.args_json }))
                };
                let _ = tx
                    .send(Ok(StreamChunk::ToolCall(ToolCall {
                        id: tc.id,
                        name: tc.name,
                        arguments,
                        extra_content: tc.extra_content,
                    })))
                    .await;
            }
        }
        "message_stop" => {
            flush_pending_tools(pending_tools, tx).await;
            let _ = tx.send(Ok(StreamChunk::Done)).await;
            *done_sent = true;
            return Ok(true);
        }
        "error" => {
            let msg = val
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .unwrap_or("unknown Anthropic error");
            return Err(anyhow!("Anthropic error: {msg}"));
        }
        _ => {}
    }

    Ok(false)
}

fn truncate_err(body: &str) -> String {
    let trimmed = body.trim();
    let mut s: String = trimmed.chars().take(300).collect();
    if trimmed.chars().count() > 300 {
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn preserves_gemini_extra_content_thought_signature_roundtrip() {
        let mut pending = BTreeMap::new();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let mut done_sent = false;

        let line1 = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_g1","type":"function","function":{"name":"search_notes","arguments":"{\"query\":"},"extra_content":{"google":{"thought_signature":"sig_abc_123"}}}]}}]}"#;
        let line2 = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"rust\"}"}}]}}]}"#;
        let line3 = "data: [DONE]";

        assert!(!process_openai_line(line1, &mut pending, &tx, &mut done_sent).await.unwrap());
        assert!(!process_openai_line(line2, &mut pending, &tx, &mut done_sent).await.unwrap());
        assert!(process_openai_line(line3, &mut pending, &tx, &mut done_sent).await.unwrap());

        let chunk = rx.recv().await.unwrap().unwrap();
        let StreamChunk::ToolCall(tc) = chunk else {
            panic!("expected ToolCall");
        };
        assert_eq!(tc.id, "call_g1");
        assert_eq!(tc.name, "search_notes");
        assert_eq!(tc.arguments, json!({ "query": "rust" }));
        assert_eq!(
            tc.extra_content,
            Some(json!({ "google": { "thought_signature": "sig_abc_123" } }))
        );

        let plain_tc = ToolCall {
            id: "call_plain".to_string(),
            name: "read_note".to_string(),
            arguments: json!({ "id": "a.md" }),
            extra_content: None,
        };
        let msgs = build_openai_messages(&[Message::assistant("", vec![tc, plain_tc])]);
        let serialized_tcs = msgs[0]["tool_calls"].as_array().unwrap();
        assert_eq!(
            serialized_tcs[0]["extra_content"]["google"]["thought_signature"],
            "sig_abc_123"
        );
        assert!(serialized_tcs[1].get("extra_content").is_none());
    }
}
