//! The AI services the desktop app's assistant window can talk to (Commands › AI Assistant).
//!
//! This is data only: the engine never makes a network request. The shell's assistant
//! (`src/assistant*.rs`) fetches a service's models, sends the conversation and runs the tools
//! the model asks for through the same tools as `anicraft-cli mcp`. Keys are kept in the
//! system's credential store by the shell, never in a document, the preferences or a log.

use serde_json::{Value, json};

/// How a service's chat requests are shaped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    /// `POST {base}/chat/completions` with `tools`, `GET {base}/models`, a Bearer key. OpenAI,
    /// Gemini's compatible endpoint, NVIDIA, OpenRouter, Groq, Ollama and most others.
    OpenAi,
    /// `POST {base}/messages` and `GET {base}/models` with `x-api-key` (Anthropic's Claude).
    Anthropic,
    /// An AI coding app installed on this computer, signed in with the person's own subscription
    /// (Claude Code, Codex, Gemini CLI). The shell runs it with the message on its standard input;
    /// it answers with words and a block of AniCraft steps, which the shell runs itself
    /// (`src/assistant_cli.rs`). `base_url` is the program's name.
    App,
}

/// One service.
#[derive(Clone, Copy, Debug)]
pub struct Provider {
    /// Machine name, kept in the assistant's settings and as the credential's user name.
    pub id: &'static str,
    /// Its name as people know it.
    pub name: &'static str,
    /// A short name, for a chat's tab.
    pub short: &'static str,
    /// Where its API is, without a trailing slash; empty when the person gives it.
    pub base_url: &'static str,
    pub protocol: Protocol,
    /// Whether it needs a key (a local server doesn't).
    pub needs_key: bool,
    /// Whether its models are sent frame pictures from `anicraft_render`.
    pub pictures: bool,
    /// Where to get a key, shown beside the key field.
    pub key_page: &'static str,
}

/// The services, in the order the window lists them.
pub const PROVIDERS: &[Provider] = &[
    Provider { id: "openai", name: "OpenAI (ChatGPT)", short: "OpenAI", base_url: "https://api.openai.com/v1", protocol: Protocol::OpenAi, needs_key: true, pictures: true, key_page: "https://platform.openai.com/api-keys" },
    Provider { id: "anthropic", name: "Anthropic (Claude)", short: "Claude", base_url: "https://api.anthropic.com/v1", protocol: Protocol::Anthropic, needs_key: true, pictures: true, key_page: "https://console.anthropic.com/settings/keys" },
    Provider { id: "gemini", name: "Google Gemini", short: "Gemini", base_url: "https://generativelanguage.googleapis.com/v1beta/openai", protocol: Protocol::OpenAi, needs_key: true, pictures: true, key_page: "https://aistudio.google.com/apikey" },
    Provider { id: "nvidia", name: "NVIDIA", short: "NVIDIA", base_url: "https://integrate.api.nvidia.com/v1", protocol: Protocol::OpenAi, needs_key: true, pictures: false, key_page: "https://build.nvidia.com" },
    Provider { id: "openrouter", name: "OpenRouter", short: "OpenRouter", base_url: "https://openrouter.ai/api/v1", protocol: Protocol::OpenAi, needs_key: true, pictures: true, key_page: "https://openrouter.ai/keys" },
    Provider { id: "groq", name: "Groq", short: "Groq", base_url: "https://api.groq.com/openai/v1", protocol: Protocol::OpenAi, needs_key: true, pictures: false, key_page: "https://console.groq.com/keys" },
    Provider { id: "ollama", name: "Ollama (on this computer)", short: "Ollama", base_url: "http://localhost:11434/v1", protocol: Protocol::OpenAi, needs_key: false, pictures: false, key_page: "https://ollama.com/download" },
    Provider { id: "custom", name: "Other (OpenAI-compatible)", short: "Other", base_url: "", protocol: Protocol::OpenAi, needs_key: true, pictures: false, key_page: "" },
    // Your own subscription, through the company's own app (signed in there, never here).
    Provider { id: "claude-code", name: "Claude Code (your Claude plan)", short: "Claude Code", base_url: "claude", protocol: Protocol::App, needs_key: false, pictures: false, key_page: "https://code.claude.com/docs/en/setup" },
    Provider { id: "codex", name: "Codex (your ChatGPT plan)", short: "Codex", base_url: "codex", protocol: Protocol::App, needs_key: false, pictures: false, key_page: "https://developers.openai.com/codex/cli" },
    // Google's own agent, signed in with the person's Google account (Gemini without a key).
    Provider { id: "antigravity", name: "Antigravity (your Google account)", short: "Gemini", base_url: "agy", protocol: Protocol::App, needs_key: false, pictures: false, key_page: "https://antigravity.google" },
];

/// The service with this id.
pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// What `view.assistant` returns: the services (the app also opens its chat window).
pub fn providers_json() -> Value {
    let list: Vec<Value> = PROVIDERS
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.name,
                "base_url": p.base_url,
                "protocol": match p.protocol { Protocol::OpenAi => "openai", Protocol::Anthropic => "anthropic", Protocol::App => "app" },
                "needs_key": p.needs_key,
            })
        })
        .collect();
    json!({"providers": list})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The id is a settings key and a credential name: two services must never share one.
    #[test]
    fn provider_ids_are_unique_and_found() {
        for (i, p) in PROVIDERS.iter().enumerate() {
            assert!(PROVIDERS[i + 1..].iter().all(|q| q.id != p.id), "{} twice", p.id);
            assert!(provider(p.id).is_some());
            assert!(!p.base_url.ends_with('/'), "{}: requests add their own path", p.id);
            // An app is found by its program's name, and never takes a key here.
            assert!(p.protocol != Protocol::App || (!p.base_url.is_empty() && !p.needs_key), "{}", p.id);
        }
        assert!(provider("nope").is_none());
    }
}
