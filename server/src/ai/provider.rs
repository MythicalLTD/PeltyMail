//! Talking to the models. Messages are kept as each API wants them back: Anthropic refuses a
//! conversation whose earlier parts were changed.

use std::time::Duration;

use futures::future::BoxFuture;
use serde_json::{Value, json};

use super::Active;
use crate::error::{AppError, AppResult};

const MAX_TOKENS: u32 = 16_000;
/// More than any answer; a broken server must not fill the memory.
const MAX_ANSWER: usize = 8 * 1024 * 1024;

#[derive(Debug)]
pub struct Failure {
    pub status: u16,
    pub message: String,
}

impl Failure {
    fn new(message: impl Into<String>) -> Self {
        Self { status: 0, message: message.into() }
    }

    /// Many small local models have no tools.
    pub fn no_tools(&self) -> bool {
        let m = self.message.to_lowercase();
        matches!(self.status, 400 | 404 | 422 | 500 | 501)
            && (m.contains("tool") || m.contains("function call"))
            && (m.contains("support") || m.contains("--jinja") || m.contains("not enabled") || m.contains("requires"))
    }
}

impl From<Failure> for AppError {
    fn from(f: Failure) -> Self {
        AppError::upstream(f.message)
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Call {
    pub id: String,
    pub name: String,
    /// `None` when the model wrote something that is not JSON.
    pub args: Option<Value>,
}

#[derive(Debug, Default)]
pub struct Reply {
    /// To be sent back with the next request, unchanged.
    pub message: Value,
    pub text: String,
    pub calls: Vec<Call>,
    pub stop: String,
}

pub struct Outcome {
    pub id: String,
    pub content: String,
    pub ok: bool,
}

async fn client(a: &Active, url: &str) -> Result<reqwest::Client, Failure> {
    crate::automation::safe_builder(url, a.private_ok)
        .await
        .map_err(|e| {
            Failure::new(if e.contains("private network") {
                "This address is on a private network. An administrator can allow that under Settings → Assistant & spelling.".into()
            } else {
                e
            })
        })?
        .connect_timeout(Duration::from_secs(15))
        // a local model may have to be loaded from disk first
        .read_timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| Failure::new(e.to_string()))
}

fn sign(req: reqwest::RequestBuilder, anthropic: bool, key: &str) -> reqwest::RequestBuilder {
    match (anthropic, key.is_empty()) {
        (true, _) => req.header("x-api-key", key).header("anthropic-version", "2023-06-01"),
        (false, false) => req.bearer_auth(key),
        (false, true) => req,
    }
}

fn unreachable(e: reqwest::Error) -> Failure {
    let e = e.without_url();
    Failure::new(if e.is_connect() {
        "Cannot reach the AI server. Is it running, and is the address right?".to_string()
    } else if e.is_timeout() {
        "The AI server took too long to answer.".into()
    } else {
        format!("The connection to the AI server failed: {e}")
    })
}

async fn read_all(mut res: reqwest::Response) -> Result<Vec<u8>, Failure> {
    let mut out = Vec::new();
    while let Some(c) = res.chunk().await.map_err(unreachable)? {
        out.extend_from_slice(&c);
        if out.len() > 4 * MAX_ANSWER {
            return Err(Failure::new("The AI server's answer is too large."));
        }
    }
    Ok(out)
}

fn error_text(v: &Value) -> Option<String> {
    let e = v.get("error")?;
    let text = e.get("message").and_then(Value::as_str).or(e.as_str()).map(str::to_string);
    Some(text.unwrap_or_else(|| e.to_string()))
}

async fn checked(res: reqwest::Response) -> Result<reqwest::Response, Failure> {
    let status = res.status();
    if status.is_success() {
        return Ok(res);
    }
    let body = read_all(res).await.unwrap_or_default();
    let detail = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|v| error_text(&v))
        .unwrap_or_else(|| String::from_utf8_lossy(&body).trim().to_string());
    let detail = super::cut(&detail, 400);
    let message = match status.as_u16() {
        401 | 403 => format!("The AI provider refused the key. {detail}"),
        429 => format!("The AI provider's limit is reached. {detail}"),
        s => format!("The AI provider answered with an error ({s}). {detail}"),
    };
    Err(Failure { status: status.as_u16(), message: message.trim().into() })
}

fn request(a: &Active, system: &str, tools: &[Value], messages: &[Value]) -> (String, Value) {
    let p = &a.provider;
    if p.anthropic() {
        let mut body = json!({
            "model": p.model,
            "max_tokens": MAX_TOKENS,
            "stream": true,
            "system": [{"type": "text", "text": system, "cache_control": {"type": "ephemeral"}}],
            "messages": messages,
        });
        if !tools.is_empty() {
            body["tools"] = tools
                .iter()
                .map(|t| json!({"name": t["name"], "description": t["description"], "input_schema": t["parameters"]}))
                .collect();
        }
        return (format!("{}/v1/messages", p.base()), body);
    }
    let mut all = vec![json!({"role": "system", "content": system})];
    all.extend_from_slice(messages);
    let mut body = json!({"model": p.model, "stream": true, "messages": all});
    if !tools.is_empty() {
        body["tools"] = tools.iter().map(|t| json!({"type": "function", "function": t})).collect();
    }
    (format!("{}/chat/completions", p.base()), body)
}

/// Asks the model and hands on the text as it comes.
pub async fn stream(
    a: &Active,
    system: &str,
    tools: &[Value],
    messages: &[Value],
    mut on_text: impl FnMut(&str) + Send,
) -> Result<Reply, Failure> {
    let (url, body) = request(a, system, tools, messages);
    let anthropic = a.provider.anthropic();
    let req = sign(client(a, &url).await?.post(&url), anthropic, &a.provider.api_key).json(&body);
    let mut res = checked(req.send().await.map_err(unreachable)?).await?;

    let mut parts = Parts::new(anthropic);
    let sse = res
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|c| c.to_str().ok())
        .is_none_or(|c| !c.contains("application/json"));
    if !sse {
        // servers that cannot stream answer at once
        let v: Value = serde_json::from_slice(&read_all(res).await?).map_err(|_| Failure::new("The AI server's answer is not valid."))?;
        if anthropic {
            return Err(Failure::new(error_text(&v).unwrap_or_else(|| "The AI server's answer is not valid.".into())));
        }
        if let Some(e) = error_text(&v) {
            return Err(Failure::new(e));
        }
        parts.openai(&json!({"choices": [{"delta": v["choices"][0]["message"], "finish_reason": v["choices"][0]["finish_reason"]}]}), &mut on_text);
        return parts.finish();
    }
    let (mut buf, mut total) = (Vec::<u8>::new(), 0);
    while let Some(chunk) = res.chunk().await.map_err(unreachable)? {
        total += chunk.len();
        if total > 4 * MAX_ANSWER {
            return Err(Failure::new("The AI server's answer is too large."));
        }
        buf.extend_from_slice(&chunk);
        let Some(end) = buf.iter().rposition(|b| *b == b'\n') else { continue };
        let lines: Vec<u8> = buf.drain(..=end).collect();
        for line in String::from_utf8_lossy(&lines).lines() {
            let Some(data) = line.strip_prefix("data:").map(str::trim) else { continue };
            if data == "[DONE]" {
                return parts.finish();
            }
            let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
            if let Some(e) = error_text(&v) {
                return Err(Failure::new(format!("The AI provider stopped: {}", super::cut(&e, 400))));
            }
            if anthropic {
                parts.anthropic(&v, &mut on_text);
                if v["type"] == "message_stop" {
                    return parts.finish();
                }
            } else {
                parts.openai(&v, &mut on_text);
            }
        }
    }
    if parts.stop.is_empty() {
        return Err(Failure::new("The connection to the AI server broke off."));
    }
    parts.finish()
}

/// An answer being put together from its pieces.
struct Parts {
    anthropic: bool,
    text: String,
    /// Anthropic: content blocks. OpenAI: tool calls.
    blocks: Vec<Value>,
    /// Arguments of each of them, as text.
    args: Vec<String>,
    reasoning: String,
    stop: String,
}

fn append(v: &mut Value, more: &Value) {
    let more = more.as_str().unwrap_or("");
    match v {
        Value::String(s) => s.push_str(more),
        _ => *v = more.into(),
    }
}

impl Parts {
    fn new(anthropic: bool) -> Self {
        Self { anthropic, text: String::new(), blocks: vec![], args: vec![], reasoning: String::new(), stop: String::new() }
    }

    fn anthropic(&mut self, v: &Value, on_text: &mut impl FnMut(&str)) {
        match v["type"].as_str().unwrap_or("") {
            "content_block_start" => {
                self.blocks.push(v["content_block"].clone());
                self.args.push(String::new());
            }
            "content_block_delta" => {
                let i = v["index"].as_u64().unwrap_or(0) as usize;
                let (Some(block), Some(args)) = (self.blocks.get_mut(i), self.args.get_mut(i)) else { return };
                let d = &v["delta"];
                match d["type"].as_str().unwrap_or("") {
                    "text_delta" => {
                        append(&mut block["text"], &d["text"]);
                        let t = d["text"].as_str().unwrap_or("");
                        self.text.push_str(t);
                        on_text(t);
                    }
                    "thinking_delta" if block["type"] == "thinking" => append(&mut block["thinking"], &d["thinking"]),
                    "signature_delta" => append(&mut block["signature"], &d["signature"]),
                    "input_json_delta" => args.push_str(d["partial_json"].as_str().unwrap_or("")),
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(s) = v["delta"]["stop_reason"].as_str() {
                    self.stop = s.into();
                }
            }
            _ => {}
        }
    }

    fn openai(&mut self, v: &Value, on_text: &mut impl FnMut(&str)) {
        let choice = &v["choices"][0];
        let d = &choice["delta"];
        if let Some(t) = d["content"].as_str().filter(|t| !t.is_empty()) {
            self.text.push_str(t);
            on_text(t);
        }
        if let Some(t) = d["reasoning_content"].as_str() {
            self.reasoning.push_str(t);
        }
        for c in d["tool_calls"].as_array().into_iter().flatten() {
            let id = c["id"].as_str().filter(|s| !s.is_empty());
            // some servers leave the index out, or always say 0
            let at = match (c["index"].as_u64(), id) {
                (_, Some(id)) if self.blocks.iter().any(|b| b["id"] == id) => self.blocks.iter().position(|b| b["id"] == id),
                (Some(i), None) => Some(i as usize).filter(|i| *i < self.blocks.len()),
                (None, None) if c["function"]["name"].is_null() => self.blocks.len().checked_sub(1),
                _ => None,
            };
            let at = at.unwrap_or_else(|| {
                let mut b = c.clone();
                if let Some(o) = b.as_object_mut() {
                    o.remove("index");
                }
                b["id"] = id.map_or_else(|| format!("call_{}", uuid::Uuid::new_v4().simple()), str::to_string).into();
                b["type"] = "function".into();
                self.blocks.push(b);
                self.args.push(String::new());
                self.blocks.len() - 1
            });
            match &c["function"]["arguments"] {
                Value::String(s) => self.args[at].push_str(s),
                Value::Null => {}
                other => self.args[at] = other.to_string(),
            }
        }
        if let Some(s) = choice["finish_reason"].as_str() {
            self.stop = s.into();
        }
    }

    fn finish(mut self) -> Result<Reply, Failure> {
        let parse = |s: &str| if s.trim().is_empty() { Some(json!({})) } else { serde_json::from_str::<Value>(s).ok().filter(Value::is_object) };
        let mut calls = vec![];
        let message = if self.anthropic {
            for (b, args) in self.blocks.iter_mut().zip(&self.args) {
                if b["type"] == "tool_use" {
                    let args = parse(args);
                    b["input"] = args.clone().unwrap_or_else(|| json!({}));
                    calls.push(Call { id: b["id"].as_str().unwrap_or("").into(), name: b["name"].as_str().unwrap_or("").into(), args });
                }
            }
            // an empty text is refused when it is sent back
            self.blocks.retain(|b| b["type"] != "text" || b["text"].as_str().is_some_and(|t| !t.is_empty()));
            json!({"role": "assistant", "content": self.blocks})
        } else {
            for (b, args) in self.blocks.iter_mut().zip(&self.args) {
                let parsed = parse(args);
                b["function"]["arguments"] = parsed.clone().unwrap_or_else(|| json!({})).to_string().into();
                calls.push(Call { id: b["id"].as_str().unwrap_or("").into(), name: b["function"]["name"].as_str().unwrap_or("").into(), args: parsed });
            }
            let mut m = json!({"role": "assistant", "content": self.text});
            if !calls.is_empty() {
                if self.text.is_empty() {
                    m["content"] = Value::Null;
                }
                m["tool_calls"] = self.blocks.into();
                if !self.reasoning.is_empty() {
                    // DeepSeek wants it back while it works with tools
                    m["reasoning_content"] = self.reasoning.into();
                }
            }
            m
        };
        if calls.is_empty() && self.text.trim().is_empty() {
            return Err(Failure::new(match self.stop.as_str() {
                "refusal" | "content_filter" => "The AI declined to answer this.",
                "max_tokens" | "length" => "The AI used up its space before it answered.",
                _ => "The AI gave an empty answer.",
            }));
        }
        Ok(Reply { message, text: self.text, calls, stop: self.stop })
    }
}

/// The results of tools, as the next messages.
pub fn results(anthropic: bool, done: &[Outcome]) -> Vec<Value> {
    if anthropic {
        let blocks: Vec<Value> = done
            .iter()
            .map(|o| json!({"type": "tool_result", "tool_use_id": o.id, "content": o.content, "is_error": !o.ok}))
            .collect();
        return vec![json!({"role": "user", "content": blocks})];
    }
    done.iter().map(|o| json!({"role": "tool", "tool_call_id": o.id, "content": o.content})).collect()
}

/// One question, one answer.
pub async fn ask(a: &Active, system: &str, text: &str) -> AppResult<String> {
    let r = stream(a, system, &[], &[json!({"role": "user", "content": text})], |_| {}).await?;
    let answer = super::without_thoughts(&r.text);
    if answer.is_empty() {
        return Err(AppError::upstream("The AI gave an empty answer."));
    }
    Ok(answer.to_string())
}

pub async fn models(a: &Active) -> AppResult<Vec<String>> {
    let anthropic = a.provider.anthropic();
    let url = if anthropic { format!("{}/v1/models?limit=100", a.provider.base()) } else { format!("{}/models", a.provider.base()) };
    let req = sign(client(a, &url).await?.get(&url), anthropic, &a.provider.api_key).timeout(Duration::from_secs(20));
    let body = read_all(checked(req.send().await.map_err(unreachable)?).await?).await?;
    let v: Value = serde_json::from_slice(&body).map_err(|_| AppError::upstream("This address does not answer like an AI server."))?;
    let mut list: Vec<String> = v["data"]
        .as_array()
        .ok_or_else(|| AppError::upstream("This address does not answer like an AI server."))?
        .iter()
        .filter_map(|m| m["id"].as_str().map(str::to_string))
        .collect();
    if !anthropic {
        list.sort();
    }
    Ok(list)
}

/// Vectors for texts, in the same order.
pub fn embed<'a>(a: &'a Active, texts: &'a [String]) -> BoxFuture<'a, AppResult<Vec<Vec<f32>>>> {
    Box::pin(async move {
        let base = a.provider.embed_base().ok_or_else(|| AppError::bad("no server for embeddings"))?;
        let url = format!("{base}/embeddings");
        let req = sign(client(a, &url).await?.post(&url), false, a.provider.embed_auth())
            .timeout(Duration::from_secs(300))
            .json(&json!({"model": a.provider.embed_model, "input": texts}));
        let body = read_all(checked(req.send().await.map_err(unreachable)?).await?).await?;
        let v: Value = serde_json::from_slice(&body).map_err(|_| AppError::upstream("The embedding server's answer is not valid."))?;
        let mut rows: Vec<(u64, Vec<f32>)> = v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, d)| {
                let vec = d["embedding"].as_array().into_iter().flatten().filter_map(|x| x.as_f64().map(|x| x as f32)).collect();
                (d["index"].as_u64().unwrap_or(i as u64), vec)
            })
            .collect();
        rows.sort_by_key(|(i, _)| *i);
        if rows.len() != texts.len() || rows.iter().any(|(_, v)| v.is_empty()) {
            return Err(AppError::upstream("The embedding server's answer is not valid."));
        }
        Ok(rows.into_iter().map(|(_, v)| v).collect())
    })
}
