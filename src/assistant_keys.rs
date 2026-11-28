//! Where the AI Assistant keeps things between runs.
//!
//! * API keys are kept as environment variables with the names AI tools share
//!   (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`…): on Windows in your user's
//!   environment (`HKEY_CURRENT_USER\Environment`), so a key stays after AniCraft closes and the
//!   computer restarts, until you press Remove key. A key already set there by you or another tool
//!   is used as it is. Where a user environment can't be written for good (macOS, Linux), the key
//!   goes to the system's credential store instead. AniCraft never writes a key to a document,
//!   the preferences or a log, and sends it only to the service it belongs to.
//! * Which service and model you picked (nothing secret) go to `assistant.json` in the settings
//!   folder.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The credential store's name for AniCraft's entries (macOS and Linux; on Windows only read,
/// for keys an earlier build kept there).
// i18n-exempt: the credential's name in the system's store, not shown by AniCraft
const STORE: &str = "AniCraft AI Assistant";
/// The settings file, in the settings folder.
const FILE: &str = "assistant.json";

/// The environment variable a service's key is kept in.
pub fn env_name(provider: &str) -> &'static str {
    match provider {
        "openai" => "OPENAI_API_KEY",
        "anthropic" => "ANTHROPIC_API_KEY",
        "gemini" => "GEMINI_API_KEY",
        "nvidia" => "NVIDIA_API_KEY",
        "openrouter" => "OPENROUTER_API_KEY",
        "groq" => "GROQ_API_KEY",
        _ => "ANICRAFT_CUSTOM_API_KEY",
    }
}

/// Where a service's key is kept, in the person's words (shown beside the key field).
pub fn where_kept(provider: &str) -> String {
    if cfg!(windows) {
        tr!("your Windows user environment variable {name}", name = env_name(provider))
    } else if cfg!(target_os = "macos") {
        tr!("the macOS Keychain").into()
    } else {
        tr!("the system keyring").into()
    }
}

fn entry(provider: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(STORE, provider).map_err(|e| e.to_string())
}

fn from_store(provider: &str) -> Result<Option<String>, String> {
    match entry(provider)?.get_password() {
        Ok(k) => Ok(Some(k)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// The user's environment as saved (not this run's copy, which misses a key saved since it
/// started).
#[cfg(windows)]
fn user_environment(write: bool) -> Result<winreg::RegKey, String> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let access = if write { KEY_READ | KEY_WRITE } else { KEY_READ };
    // i18n-exempt: the registry key's name
    hkcu.create_subkey_with_flags("Environment", access).map(|(k, _)| k).map_err(|e| e.to_string())
}

fn nonempty(k: String) -> Option<String> {
    let k = k.trim().to_string();
    (!k.is_empty()).then_some(k)
}

/// The key for a service, if there is one: the user's environment as saved, this run's
/// environment, then the credential store.
pub fn load(provider: &str) -> Result<Option<String>, String> {
    // Tests never read the person's keys.
    if cfg!(test) {
        return Ok(None);
    }
    let name = env_name(provider);
    #[cfg(windows)]
    if let Some(k) = user_environment(false).ok().and_then(|env| env.get_value::<String, _>(name).ok()).and_then(nonempty) {
        return Ok(Some(k));
    }
    if let Some(k) = std::env::var(name).ok().and_then(nonempty) {
        return Ok(Some(k));
    }
    from_store(provider)
}

/// Keeps a key for a service, replacing any before it.
pub fn save(provider: &str, key: &str) -> Result<(), String> {
    let key = key.trim();
    #[cfg(windows)]
    {
        user_environment(true)?.set_value(env_name(provider), &key.to_string()).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        entry(provider)?.set_password(key).map_err(|e| e.to_string())
    }
}

/// Removes a service's key from everywhere AniCraft keeps one (nothing to remove is fine). A
/// variable set for this run only, outside AniCraft, can't be removed from here.
pub fn forget(provider: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        let env = user_environment(true)?;
        match env.delete_value(env_name(provider)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    match entry(provider)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// The choices kept in `assistant.json`. Never a key.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// The service's id (`anicraft_engine::assistant::PROVIDERS`).
    pub provider: String,
    /// The model picked for each service.
    pub models: BTreeMap<String, String>,
    /// The address of an "Other (OpenAI-compatible)" service.
    pub custom_url: String,
    /// Where the floating button was dragged to: its centre, from the window's bottom-right
    /// corner (so it stays put as the window is resized). `None`: the stage's bottom-right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<[f32; 2]>,
}

impl Settings {
    pub fn load() -> Settings {
        // Tests start from the defaults, whatever the person has chosen.
        if cfg!(test) {
            return Settings::default();
        }
        crate::platform::config_dir()
            .and_then(|d| std::fs::read_to_string(d.join(FILE)).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Saves the choices; a failure only means they are asked again next time.
    pub fn save(&self) -> Result<(), String> {
        let dir = crate::platform::config_dir().ok_or_else(|| tr!("there is no settings folder").to_string())?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        crate::platform::write_private_file(&dir.join(FILE), text.as_bytes()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;

    /// The settings file holds the choices only: nothing in it could be a key.
    #[test]
    fn settings_hold_no_key() {
        let mut s = Settings { provider: "openai".into(), custom_url: "http://localhost:1234/v1".into(), ..Default::default() };
        s.models.insert("openai".into(), "gpt-4o".into());
        let text = serde_json::to_string(&s).unwrap();
        assert!(!text.to_lowercase().contains("key"));
        assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), s);
        // A file from a newer build with more in it still loads what this one knows.
        let newer: Settings = serde_json::from_str(r#"{"provider":"gemini","later":1}"#).unwrap();
        assert_eq!(newer.provider, "gemini");
    }
}
