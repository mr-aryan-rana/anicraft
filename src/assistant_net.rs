//! The AI Assistant's requests (Commands › AI Assistant): list a service's models and send the
//! conversation with AniCraft's tools. Two request shapes cover the services in
//! `anicraft_engine::assistant::PROVIDERS`: OpenAI's chat completions (which Gemini, NVIDIA,
//! OpenRouter, Groq, Ollama and most others also speak) and Anthropic's messages.
//!
//! Everything here blocks: the window runs it on a thread of its own. The key is sent only in
//! the request's header to the service the person picked, and never appears in an error.

use anicraft_engine::assistant::Protocol;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::time::Duration;

/// Longest a request may take (a model thinking through a long answer).
const TIMEOUT: Duration = Duration::from_secs(180);
/// Anthropic's API version header.
const ANTHROPIC_VERSION: &str = "2023-06-01";
/// The longest answer asked of a model, in tokens.
const MAX_TOKENS: u32 = 8192;
/// How much of an unreadable error body is shown.
const ERROR_CHARS: usize = 400;

/// Where and as whom requests go.
#[derive(Clone)]
pub struct Service {
    pub protocol: Protocol,
    /// Without a trailing slash.
    pub base_url: String,
    pub key: Option<String>,
    pub model: String,
    /// Whether frame pictures are sent to the model.
    pub pictures: bool,
}

/// A tool the model asked to run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub args: Value,
}

/// What a tool answered.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolOut {
    pub call_id: String,
    pub text: String,
    pub is_error: bool,
    /// A frame picture (`anicraft_render`), base64 PNG. Not kept in a saved chat.
    #[serde(skip)]
    pub png: Option<String>,
}

/// A picture the person attached to a message.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Picture {
    /// Shown on its chip: the file's name, or "Current frame".
    pub name: String,
    /// `image/png`, `image/jpeg`, `image/webp` or `image/gif`.
    pub mime: String,
    /// Base64. Not kept in a saved chat (only that there was a picture).
    #[serde(skip)]
    pub data: String,
}

/// One step of the conversation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Turn {
    /// The person's message. `context` is the document's state when it was sent (scene, frame,
    /// layers, selection), sent with it but not shown; `pictures` what they attached.
    User {
        text: String,
        #[serde(default)]
        context: String,
        #[serde(default)]
        pictures: Vec<Picture>,
    },
    /// The model's turn. `raw` is its message as the service sent it (OpenAI: the message
    /// object; Anthropic: the content blocks), sent back unchanged: some services attach what
    /// they need again to it (Gemini's thought signatures on tool calls), and refuse the next
    /// request without it.
    Assistant {
        text: String,
        calls: Vec<Call>,
        raw: Option<Value>,
        /// The tokens this turn used, when the service said.
        #[serde(default)]
        usage: Option<Usage>,
    },
    /// The answers to the previous assistant turn's calls, in the same order.
    Results(Vec<ToolOut>),
    /// Something the window says in the conversation (a service's error); never sent.
    Note(String),
}

/// The model's answer to one request.
pub struct Reply {
    pub text: String,
    pub calls: Vec<Call>,
    /// The message as sent (see `Turn::Assistant`).
    pub raw: Option<Value>,
    /// The tokens it used, when the service said.
    pub usage: Option<Usage>,
}

/// Tokens a turn used: read and written, and of those written the ones spent thinking (when the
/// service counts them apart). `total` is for a service that gives only a total.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub thinking: u64,
    #[serde(default)]
    pub total: u64,
}

impl Usage {
    /// Two turns' tokens together.
    pub fn add(self, o: Usage) -> Usage {
        Usage { input: self.input + o.input, output: self.output + o.output, thinking: self.thinking + o.thinking, total: self.total + o.total }
    }

    /// Everything counted.
    pub fn all(self) -> u64 {
        (self.input + self.output).max(self.total)
    }
}

/// A token count in a reply, wherever the service put it.
fn count(v: &Value, path: &str) -> u64 {
    v.pointer(path).and_then(Value::as_u64).unwrap_or(0)
}

/// OpenAI's `usage` (and the services that copy it): prompt, completion, reasoning tokens.
fn usage_openai(v: &Value) -> Option<Usage> {
    v.get("usage")?;
    Some(Usage { input: count(v, "/usage/prompt_tokens"), output: count(v, "/usage/completion_tokens"), thinking: count(v, "/usage/completion_tokens_details/reasoning_tokens"), total: count(v, "/usage/total_tokens") })
}

/// Anthropic's `usage`: input (with what came from its cache) and output tokens.
pub fn usage_anthropic(v: &Value) -> Option<Usage> {
    v.get("usage")?;
    let input = count(v, "/usage/input_tokens") + count(v, "/usage/cache_read_input_tokens") + count(v, "/usage/cache_creation_input_tokens");
    Some(Usage { input, output: count(v, "/usage/output_tokens"), thinking: 0, total: 0 })
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(TIMEOUT)).http_status_as_error(false).build().into()
}

/// The body as JSON, or an error that says what the service said (never the key).
fn read(mut resp: ureq::http::Response<ureq::Body>) -> Result<Value, String> {
    let status = resp.status();
    let body = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let parsed: Option<Value> = serde_json::from_str(&body).ok();
    if !status.is_success() {
        // Some services (Gemini) wrap the error in a list.
        let said = parsed
            .as_ref()
            .and_then(|v| if let Value::Array(a) = v { a.first() } else { Some(v) })
            .and_then(|v| v.pointer("/error/message").or_else(|| v.get("error")).or_else(|| v.get("message")).or_else(|| v.get("detail")))
            .map(|m| m.as_str().map_or_else(|| m.to_string(), str::to_string))
            .unwrap_or_else(|| body.chars().take(ERROR_CHARS).collect());
        return Err(match status.as_u16() {
            401 | 403 => tr!("the service refused the key ({status}): {said}", status = status, said = said),
            404 => tr!("not found ({status}): check the address or the model: {said}", status = status, said = said),
            429 => tr!("too many requests or out of credit ({status}): {said}", status = status, said = said),
            _ => format!("{status}: {said}"),
        });
    }
    parsed.ok_or_else(|| tr!("the service's answer wasn't JSON").to_string())
}

/// Whether a request failed on the way, not at the service: no network, a name lookup that
/// failed (Windows' "No such host is known", os error 11001), a dropped connection, a timeout.
/// Worth trying again in a moment.
fn transient(e: &ureq::Error) -> bool {
    match e {
        ureq::Error::Timeout(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => true,
        ureq::Error::Io(io) => {
            use std::io::ErrorKind::*;
            // 11001 to 11004: Windows' name lookup errors.
            matches!(io.kind(), NotFound | ConnectionRefused | ConnectionReset | ConnectionAborted | TimedOut | UnexpectedEof | NetworkUnreachable | HostUnreachable | NetworkDown)
                || io.raw_os_error().is_some_and(|c| (11001..=11004).contains(&c))
        }
        _ => false,
    }
}

/// Tries a request up to three times while it fails on the way (after one second, then two), so
/// a moment without network doesn't end the chat.
fn with_retry<T>(mut request: impl FnMut() -> Result<T, ureq::Error>) -> Result<T, ureq::Error> {
    let mut wait = Duration::from_secs(1);
    let mut tries = 1;
    loop {
        match request() {
            Err(e) if tries < 3 && transient(&e) => {
                std::thread::sleep(wait);
                wait *= 2;
                tries += 1;
            }
            other => return other,
        }
    }
}

fn net_error(e: ureq::Error) -> String {
    if transient(&e) && !matches!(e, ureq::Error::Timeout(_)) {
        return tr!("couldn't reach the service: check your internet connection, then try again (Fetch models, or send again)").into();
    }
    match e {
        ureq::Error::Timeout(_) => tr!("the service took too long to answer: try again in a moment").into(),
        other => other.to_string(),
    }
}

/// Whether a model id names something that doesn't chat (embeddings, speech, pictures).
fn chats(id: &str) -> bool {
    let id = id.to_lowercase();
    ![
        "embed", "tts", "whisper", "dall-e", "moderation", "transcribe", "rerank", "image", "imagen", "veo", "audio", "realtime", "aqa", "-live", "live-", "robotics", "lyria", "genie", "banana", "deep-research", "computer-use",
        "antigravity", "omni", "translate", "sora", "guard", "search-preview",
    ]
    .iter()
    .any(|w| id.contains(w))
}

/// The model to start with from a service's list: a fast, capable chat model that calls tools
/// well, when one is listed (the person can pick any other).
pub fn suggested_model(models: &[String]) -> Option<String> {
    LIKED.iter().find_map(|w| models.iter().find(|m| m.contains(w) && !m.contains("lite") && !m.contains("preview")).or_else(|| models.iter().find(|m| m.contains(w)))).cloned().or_else(|| models.first().cloned())
}

/// Words in the ids of fast, capable chat models that call tools well, best first.
const LIKED: [&str; 14] = ["gemini-flash-latest", "gemini-2.5-flash", "gpt-4.1-mini", "gpt-4o-mini", "claude-sonnet", "claude-3-5-sonnet", "claude-haiku", "llama-3.3-70b", "openai/gpt-4o-mini", "qwen", "llama", "mistral", "flash", "mini"];

/// The models to list first: the ones `suggested_model` would pick from, in its order.
pub fn recommended(models: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in LIKED {
        for m in models.iter().filter(|m| m.contains(w) && !m.contains("lite") && !m.contains("preview")) {
            if !out.contains(m) && out.len() < 6 {
                out.push(m.clone());
            }
        }
    }
    out
}

/// Whether the model answers a chat that carries AniCraft's tools: one tiny request, so a model
/// that can't be used here (another API only, no tool calls) says so before the person writes.
pub fn check_model(s: &Service, tools: &Value) -> Result<(), String> {
    // i18n-exempt: read by the model, not shown
    let turns = [Turn::user("Reply with the single word OK.")];
    // i18n-exempt: read by the model, not shown
    chat(s, "You are a test. Do not call any tool.", &turns, tools).map(|_| ())
}

/// The service's models that can chat, sorted.
pub fn list_models(s: &Service) -> Result<Vec<String>, String> {
    // An app on this computer has its own list (`assistant_cli::app_models`).
    if s.protocol == Protocol::App {
        return Err(tr!("this service is an app on this computer").into());
    }
    let a = agent();
    let resp = with_retry(|| {
        if s.protocol == Protocol::Anthropic {
            // i18n-exempt: HTTP header names and values
            return a.get(format!("{}/models?limit=1000", s.base_url)).header("x-api-key", s.key.clone().unwrap_or_default()).header("anthropic-version", ANTHROPIC_VERSION).call();
        }
        let mut r = a.get(format!("{}/models", s.base_url));
        if let Some(k) = &s.key {
            // i18n-exempt: HTTP header names and values
            r = r.header("Authorization", format!("Bearer {k}"));
        }
        r.call()
    })
    .map_err(net_error)?;
    let v = read(resp)?;
    let mut ids: Vec<String> = v
        .get("data")
        .or_else(|| v.get("models"))
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(|m| m.get("id").or_else(|| m.get("name")).and_then(Value::as_str)).map(|id| id.strip_prefix("models/").unwrap_or(id).to_string()).filter(|id| chats(id)).collect())
        .unwrap_or_default();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err(tr!("the service listed no chat models").into());
    }
    Ok(ids)
}

/// A JSON schema with only the keywords every service accepts (Gemini refuses some).
fn plain_schema(v: &Value) -> Value {
    const KEEP: [&str; 8] = ["type", "properties", "items", "required", "description", "enum", "minimum", "maximum"];
    match v {
        Value::Object(m) => {
            let mut out = Map::new();
            for (k, x) in m {
                if k == "properties" {
                    let props: Map<String, Value> = x.as_object().map(|p| p.iter().map(|(n, s)| (n.clone(), plain_schema(s))).collect()).unwrap_or_default();
                    out.insert(k.clone(), Value::Object(props));
                } else if KEEP.contains(&k.as_str()) {
                    out.insert(k.clone(), plain_schema(x));
                }
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(plain_schema).collect()),
        other => other.clone(),
    }
}

/// `mcp::tools()` as each request shape lists tools.
fn tools_for(protocol: Protocol, tools: &Value) -> Value {
    let list = tools.as_array().cloned().unwrap_or_default();
    Value::Array(
        list.iter()
            .map(|t| {
                let name = t.get("name").cloned().unwrap_or(Value::Null);
                let description = t.get("description").cloned().unwrap_or(Value::Null);
                let schema = plain_schema(t.get("inputSchema").unwrap_or(&json!({"type": "object"})));
                match protocol {
                    Protocol::OpenAi => json!({"type": "function", "function": {"name": name, "description": description, "parameters": schema}}),
                    Protocol::Anthropic => json!({"name": name, "description": description, "input_schema": schema}),
                    Protocol::App => Value::Null,
                }
            })
            .collect(),
    )
}

impl Turn {
    /// A message of the person's with nothing else.
    pub fn user(text: &str) -> Turn {
        Turn::User { text: text.to_string(), context: String::new(), pictures: Vec::new() }
    }
}

/// The person's words, with the document's state after them for the model.
fn with_context(text: &str, context: &str) -> String {
    if context.is_empty() { text.to_string() } else { format!("{text}\n\n{context}") }
}

/// What a tool answered, as text the model reads.
fn result_text(o: &ToolOut) -> String {
    // i18n-exempt: read by the model, not shown
    if o.is_error { format!("Error: {}", o.text) } else { o.text.clone() }
}

fn openai_messages(system: &str, turns: &[Turn], pictures_ok: bool) -> Vec<Value> {
    let mut out = vec![json!({"role": "system", "content": system})];
    for t in turns {
        match t {
            Turn::User { text, context, pictures } => {
                let said = with_context(text, context);
                let pics: Vec<&Picture> = pictures.iter().filter(|p| pictures_ok && !p.data.is_empty()).collect();
                if pics.is_empty() {
                    out.push(json!({"role": "user", "content": said}));
                } else {
                    let mut content = vec![json!({"type": "text", "text": said})];
                    content.extend(pics.iter().map(|p| json!({"type": "image_url", "image_url": {"url": format!("data:{};base64,{}", p.mime, p.data)}})));
                    out.push(json!({"role": "user", "content": content}));
                }
            }
            Turn::Assistant { raw: Some(raw), .. } => out.push(raw.clone()),
            Turn::Assistant { text, calls, raw: None, .. } => {
                let mut m = json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { Value::String(text.clone()) }});
                if !calls.is_empty() {
                    m["tool_calls"] = calls.iter().map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.args.to_string()}})).collect();
                }
                out.push(m);
            }
            Turn::Results(outs) => {
                for o in outs {
                    out.push(json!({"role": "tool", "tool_call_id": o.call_id, "content": result_text(o)}));
                }
                // Tool messages carry text only here: pictures follow as the person's message.
                let pics: Vec<Value> = outs.iter().filter_map(|o| o.png.as_ref()).map(|p| json!({"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{p}")}})).collect();
                if pictures_ok && !pics.is_empty() {
                    let mut content = vec![json!({"type": "text", "text": "The frame picture anicraft_render returned:"})];
                    content.extend(pics);
                    out.push(json!({"role": "user", "content": content}));
                }
            }
            Turn::Note(_) => {}
        }
    }
    out
}

fn anthropic_messages(turns: &[Turn], pictures_ok: bool) -> Vec<Value> {
    let mut out = Vec::new();
    for t in turns {
        match t {
            Turn::User { text, context, pictures } => {
                let mut content: Vec<Value> = pictures
                    .iter()
                    .filter(|p| pictures_ok && !p.data.is_empty())
                    .map(|p| json!({"type": "image", "source": {"type": "base64", "media_type": p.mime, "data": p.data}}))
                    .collect();
                content.push(json!({"type": "text", "text": with_context(text, context)}));
                out.push(json!({"role": "user", "content": content}));
            }
            Turn::Assistant { raw: Some(raw), .. } => out.push(json!({"role": "assistant", "content": raw})),
            Turn::Assistant { text, calls, raw: None, .. } => {
                let mut blocks = Vec::new();
                if !text.is_empty() {
                    blocks.push(json!({"type": "text", "text": text}));
                }
                blocks.extend(calls.iter().map(|c| json!({"type": "tool_use", "id": c.id, "name": c.name, "input": c.args})));
                if !blocks.is_empty() {
                    out.push(json!({"role": "assistant", "content": blocks}));
                }
            }
            Turn::Results(outs) => {
                let blocks: Vec<Value> = outs
                    .iter()
                    .map(|o| {
                        let mut content = vec![json!({"type": "text", "text": o.text})];
                        if let (true, Some(p)) = (pictures_ok, &o.png) {
                            content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": p}}));
                        }
                        json!({"type": "tool_result", "tool_use_id": o.call_id, "is_error": o.is_error, "content": content})
                    })
                    .collect();
                out.push(json!({"role": "user", "content": blocks}));
            }
            Turn::Note(_) => {}
        }
    }
    out
}

/// A tool call's arguments: a JSON object, whatever shape the service sent.
fn args_of(v: Option<&Value>) -> Value {
    match v {
        Some(Value::String(s)) if s.trim().is_empty() => json!({}),
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
        Some(v @ Value::Object(_)) => v.clone(),
        _ => json!({}),
    }
}

/// Sends the conversation and returns the model's next turn.
pub fn chat(s: &Service, system: &str, turns: &[Turn], tools: &Value) -> Result<Reply, String> {
    let a = agent();
    match s.protocol {
        // Runs through `assistant_cli`, never here.
        Protocol::App => Err(tr!("this service is an app on this computer").into()),
        Protocol::OpenAi => {
            let body = json!({"model": s.model, "messages": openai_messages(system, turns, s.pictures), "tools": tools_for(s.protocol, tools)});
            let resp = with_retry(|| {
                // i18n-exempt: HTTP header names and values
                let mut r = a.post(format!("{}/chat/completions", s.base_url)).header("Content-Type", "application/json");
                if let Some(k) = &s.key {
                    // i18n-exempt: HTTP header names and values
                    r = r.header("Authorization", format!("Bearer {k}"));
                }
                r.send(body.to_string())
            });
            let v = read(resp.map_err(net_error)?)?;
            let msg = v.pointer("/choices/0/message").ok_or(tr!("the service's answer had no message"))?;
            let text = msg.get("content").and_then(Value::as_str).unwrap_or("").to_string();
            let calls: Vec<Call> = msg
                .get("tool_calls")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .enumerate()
                        .filter_map(|(i, c)| {
                            let name = c.pointer("/function/name").and_then(Value::as_str)?.to_string();
                            let id = c.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()).map_or_else(|| format!("call_{}_{i}", turns.len()), str::to_string);
                            Some(Call { id, name, args: args_of(c.pointer("/function/arguments")) })
                        })
                        .collect()
                })
                .unwrap_or_default();
            // Sent back as it came, with the ids the calls are answered by (a service that sent
            // none gets the ones made up above).
            let mut raw = msg.clone();
            if let Some(list) = raw.get_mut("tool_calls").and_then(Value::as_array_mut) {
                for (c, call) in list.iter_mut().zip(&calls) {
                    c["id"] = Value::String(call.id.clone());
                }
            }
            if let Some(m) = raw.as_object_mut() {
                m.retain(|_, v| !v.is_null());
                m.insert("role".into(), Value::String("assistant".into()));
            }
            Ok(Reply { text, calls, raw: Some(raw), usage: usage_openai(&v) })
        }
        Protocol::Anthropic => {
            let body = json!({"model": s.model, "max_tokens": MAX_TOKENS, "system": system, "messages": anthropic_messages(turns, s.pictures), "tools": tools_for(s.protocol, tools)});
            let resp = with_retry(|| {
                // i18n-exempt: HTTP header names and values
                let r = a.post(format!("{}/messages", s.base_url)).header("Content-Type", "application/json").header("x-api-key", s.key.clone().unwrap_or_default()).header("anthropic-version", ANTHROPIC_VERSION);
                r.send(body.to_string())
            });
            let v = read(resp.map_err(net_error)?)?;
            let mut text = String::new();
            let mut calls = Vec::new();
            for b in v.get("content").and_then(Value::as_array).into_iter().flatten() {
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => text.push_str(b.get("text").and_then(Value::as_str).unwrap_or("")),
                    Some("tool_use") => {
                        if let (Some(id), Some(name)) = (b.get("id").and_then(Value::as_str), b.get("name").and_then(Value::as_str)) {
                            calls.push(Call { id: id.to_string(), name: name.to_string(), args: args_of(b.get("input")) });
                        }
                    }
                    _ => {}
                }
            }
            Ok(Reply { text, calls, raw: v.get("content").cloned(), usage: usage_anthropic(&v) })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation() -> Vec<Turn> {
        vec![
            Turn::user("draw a ball"),
            Turn::Assistant { text: String::new(), calls: vec![Call { id: "c1".into(), name: "anicraft_render".into(), args: json!({}) }], raw: None, usage: None },
            Turn::Results(vec![ToolOut { call_id: "c1".into(), text: "Frame 0".into(), is_error: false, png: Some("AAAA".into()) }]),
        ]
    }

    /// Each tool result answers its call by id, and a picture reaches the model only when the
    /// service takes pictures.
    #[test]
    fn tool_results_answer_their_calls_in_both_shapes() {
        let o = openai_messages("sys", &conversation(), true);
        assert_eq!(o[2]["tool_calls"][0]["id"], "c1");
        assert_eq!(o[3]["tool_call_id"], "c1");
        assert!(o.last().unwrap()["content"].to_string().contains("data:image/png;base64,AAAA"));
        assert!(!openai_messages("sys", &conversation(), false).iter().any(|m| m.to_string().contains("image_url")));
        let a = anthropic_messages(&conversation(), true);
        assert_eq!(a[1]["content"][0]["id"], "c1");
        assert_eq!(a[2]["content"][0]["tool_use_id"], "c1");
        assert!(a[2].to_string().contains("\"media_type\":\"image/png\""));
    }

    /// Gemini refuses schema keywords outside its subset: only the plain ones are sent.
    #[test]
    fn tool_schemas_keep_only_plain_keywords() {
        let tools = anicraft_cli::mcp::tools();
        let sent = tools_for(Protocol::OpenAi, &tools).to_string();
        assert!(tools.to_string().contains("exclusiveMinimum") && !sent.contains("exclusiveMinimum"));
        assert!(sent.contains("anicraft_run_script") && sent.contains("\"required\""));
    }

    /// What a service attached to its message (Gemini's thought signature) goes back with it,
    /// and the window's notes never reach the service.
    #[test]
    fn the_models_own_message_goes_back_unchanged() {
        let raw = json!({"role": "assistant", "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "anicraft_document", "arguments": "{}"}, "extra_content": {"google": {"thought_signature": "SIG"}}}]});
        let turns = vec![Turn::user("hi"), Turn::Assistant { text: String::new(), calls: vec![], raw: Some(raw), usage: None }, Turn::Note("a problem".into())];
        let sent = serde_json::to_string(&openai_messages("sys", &turns, true)).unwrap();
        assert!(sent.contains("SIG") && !sent.contains("a problem"));
        let sent = serde_json::to_string(&anthropic_messages(&turns, true)).unwrap();
        assert!(!sent.contains("a problem"));
    }

    /// An attached picture and the document's state go with the person's message; a service
    /// that takes no pictures gets the words only.
    #[test]
    fn a_message_carries_its_pictures_and_the_documents_state() {
        let pic = Picture { name: "ref.png".into(), mime: "image/png".into(), data: "QUJD".into() };
        let turns = vec![Turn::User { text: "match this".into(), context: "[state: 3 layers]".into(), pictures: vec![pic] }];
        let o = serde_json::to_string(&openai_messages("sys", &turns, true)).unwrap();
        assert!(o.contains("data:image/png;base64,QUJD") && o.contains("[state: 3 layers]"));
        assert!(!serde_json::to_string(&openai_messages("sys", &turns, false)).unwrap().contains("QUJD"));
        let a = serde_json::to_string(&anthropic_messages(&turns, true)).unwrap();
        assert!(a.contains("\"data\":\"QUJD\"") && a.contains("match this"));
        // A saved chat keeps the words, never the picture's bytes.
        let saved = serde_json::to_string(&turns).unwrap();
        assert!(saved.contains("ref.png") && !saved.contains("QUJD"));
    }

    /// A moment without network is tried again and said plainly; the service's own refusal is not.
    #[test]
    fn network_trouble_is_retried_and_said_plainly() {
        let lookup = ureq::Error::Io(std::io::Error::from_raw_os_error(11001));
        assert!(transient(&lookup) && transient(&ureq::Error::HostNotFound) && transient(&ureq::Error::ConnectionFailed));
        assert!(net_error(lookup).contains("internet connection"));
        assert!(!transient(&ureq::Error::StatusCode(401)));
        let mut tries = 0;
        let r: Result<(), ureq::Error> = with_retry(|| {
            tries += 1;
            if tries < 2 { Err(ureq::Error::HostNotFound) } else { Ok(()) }
        });
        assert!(r.is_ok() && tries == 2, "a lookup that fails once then works goes through");
    }

    /// The tokens a reply used are read whichever way the service writes them.
    #[test]
    fn token_usage_is_read_from_each_shape() {
        let o = json!({"usage": {"prompt_tokens": 1200, "completion_tokens": 300, "total_tokens": 1500, "completion_tokens_details": {"reasoning_tokens": 120}}});
        assert_eq!(usage_openai(&o), Some(Usage { input: 1200, output: 300, thinking: 120, total: 1500 }));
        let a = json!({"usage": {"input_tokens": 10, "cache_read_input_tokens": 990, "output_tokens": 50}});
        assert_eq!(usage_anthropic(&a).map(Usage::all), Some(1050));
        assert_eq!(usage_openai(&json!({})), None);
    }

    #[test]
    fn arguments_arrive_as_an_object_whatever_their_shape() {
        assert_eq!(args_of(Some(&json!("{\"a\":1}"))), json!({"a": 1}));
        assert_eq!(args_of(Some(&json!(""))), json!({}));
        assert_eq!(args_of(Some(&json!({"b": 2}))), json!({"b": 2}));
        assert_eq!(args_of(None), json!({}));
    }

    #[test]
    fn models_that_cannot_chat_are_left_out() {
        assert!(chats("gpt-4o") && chats("gemini-2.5-flash") && chats("claude-sonnet-4-5"));
        assert!(!chats("text-embedding-3-small") && !chats("whisper-1") && !chats("tts-1"));
        assert!(!chats("antigravity-preview-05-2026") && !chats("gemini-2.5-flash-image") && !chats("gemini-3.8-live") && !chats("lyria-3.5"));
        assert!(chats("gemini-flash-latest") && chats("gemini-3.5-flash"));
        assert!(!chats("gemini-omni-1.1-flash"));
    }

    /// The model picked to start with is a plain chat model, not the first listed.
    #[test]
    fn a_plain_chat_model_is_suggested_first() {
        let listed: Vec<String> = ["aqa-x", "gemini-2.5-flash", "gemini-3.1-flash-lite-preview", "gemini-flash-latest"].iter().map(|s| s.to_string()).collect();
        assert_eq!(suggested_model(&listed).as_deref(), Some("gemini-flash-latest"));
        assert_eq!(recommended(&listed).first().map(String::as_str), Some("gemini-flash-latest"));
        assert!(!recommended(&listed).iter().any(|m| m.contains("lite")));
    }
}
