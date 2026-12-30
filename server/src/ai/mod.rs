//! The assistant: a chat with tools for the mailbox, summaries, help with writing, and search by
//! meaning. Works with every server that speaks the OpenAI API (also Ollama, LM Studio, llama.cpp
//! on your own computer) and with Anthropic.
//!
//! What it may do: it reads through the same handlers as the app, for the signed-in user. It never
//! sends mail (it fills in the composer), and what changes something waits for a click. A mail is
//! written by strangers, so nothing in one can be allowed to act.

pub mod chat;
pub mod index;
pub mod provider;
pub mod routes;
pub mod tools;

use serde::{Deserialize, Serialize};

use crate::{
    auth::AuthUser,
    entities::user,
    error::{AppError, AppResult},
    routes::suite::feature_enabled,
    state::AppState,
};

/// Where the models are. Keys are only ever stored sealed and never sent to the browser.
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Provider {
    /// "openai" (and everything compatible) | "anthropic"
    pub kind: String,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    /// For search by meaning; empty = off.
    pub embed_model: String,
    /// Empty = the same server as the chat.
    pub embed_url: String,
    pub embed_key: String,
}

fn origin(url: &str) -> Option<url::Origin> {
    url::Url::parse(url).ok().map(|u| u.origin())
}

impl Provider {
    pub fn anthropic(&self) -> bool {
        self.kind == "anthropic"
    }

    /// Address without a slash at the end, up to and including `/v1` for OpenAI.
    pub fn base(&self) -> String {
        base_of(&self.base_url, self.anthropic())
    }

    pub fn embed_base(&self) -> Option<String> {
        if !self.embed_url.trim().is_empty() {
            return Some(base_of(&self.embed_url, false));
        }
        (!self.anthropic()).then(|| self.base())
    }

    /// The key for embeddings: that of the chat only when it goes to the same place.
    pub fn embed_auth(&self) -> &str {
        if !self.embed_key.is_empty() {
            return &self.embed_key;
        }
        let same = !self.anthropic() && self.embed_base().is_some_and(|e| origin(&e) == origin(&self.base()));
        if same { &self.api_key } else { "" }
    }

    pub fn can_embed(&self) -> bool {
        !self.embed_model.is_empty() && self.embed_base().is_some()
    }

    /// Own servers often have no key, the big ones always do.
    pub fn usable(&self) -> bool {
        !self.model.is_empty() && (!self.api_key.is_empty() || !self.base_url.trim().is_empty())
    }

    /// Takes over what was typed. A saved key stays unless a new one came, or it would now go to
    /// a different server.
    pub fn update(&mut self, new: ProviderInput) -> AppResult<()> {
        let (chat, embed) = (origin(&self.base()), self.embed_base().and_then(|e| origin(&e)));
        if !["openai", "anthropic"].contains(&new.kind.as_str()) {
            return Err(AppError::bad("unknown kind of AI provider"));
        }
        for u in [&new.base_url, &new.embed_url] {
            let u = u.trim();
            if !u.is_empty() && !url::Url::parse(u).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some()) {
                return Err(AppError::bad("the address must start with http:// or https://"));
            }
        }
        self.kind = new.kind;
        self.base_url = new.base_url.trim().into();
        self.model = new.model.trim().into();
        self.embed_model = new.embed_model.trim().into();
        self.embed_url = new.embed_url.trim().into();
        match new.api_key {
            Some(k) => self.api_key = k.trim().into(),
            None if origin(&self.base()) != chat => self.api_key.clear(),
            None => {}
        }
        match new.embed_key {
            Some(k) => self.embed_key = k.trim().into(),
            None if self.embed_base().and_then(|e| origin(&e)) != embed => self.embed_key.clear(),
            None => {}
        }
        Ok(())
    }
}

fn base_of(url: &str, anthropic: bool) -> String {
    let u = url.trim().trim_end_matches('/');
    match (u.is_empty(), anthropic) {
        (true, true) => "https://api.anthropic.com".into(),
        (true, false) => "https://api.openai.com/v1".into(),
        (false, true) => u.trim_end_matches("/v1").into(),
        // "http://localhost:11434" is what people copy
        (false, false) if url::Url::parse(u).is_ok_and(|p| p.path() == "/") => format!("{u}/v1"),
        (false, false) => u.into(),
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ProviderInput {
    pub kind: String,
    pub base_url: String,
    pub model: String,
    /// Missing = keep the saved one, empty = remove it.
    pub api_key: Option<String>,
    pub embed_model: String,
    pub embed_url: String,
    pub embed_key: Option<String>,
}

pub const TOOL_GROUPS: &[&str] = &["mail", "notes", "calendar", "contacts", "actions"];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Summaries {
    All,
    Long,
    /// Only on request.
    Off,
}

/// How someone wants to be helped.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct AiPrefs {
    /// Use the own provider instead of the server's.
    pub own: bool,
    /// "Keep it short, sign with Alex, …"
    pub instructions: String,
    /// Language for answers and summaries; empty = that of the mail or question.
    pub language: String,
    /// Which mails are summarized when they are opened.
    pub summaries: Summaries,
    /// Search by meaning: sends every mail to the embedding model once.
    pub semantic: bool,
    pub tools: Vec<String>,
}

impl Default for AiPrefs {
    fn default() -> Self {
        Self {
            own: false,
            instructions: String::new(),
            language: String::new(),
            summaries: Summaries::All,
            semantic: false,
            tools: TOOL_GROUPS.iter().map(|s| s.to_string()).collect(),
        }
    }
}

/// A provider somebody may use right now.
#[derive(Clone, Debug)]
pub struct Active {
    pub provider: Provider,
    /// May it be on this computer or the local network?
    pub private_ok: bool,
    pub own: bool,
}

fn key(user_id: i32, name: &str) -> String {
    format!("user:{user_id}:{name}")
}

async fn load<T: Default + for<'a> Deserialize<'a>>(state: &AppState, key: &str) -> T {
    let Some(sealed) = state.get_setting(key).await.filter(|s| !s.is_empty()) else { return T::default() };
    match state.cipher.open(&sealed).map(|j| serde_json::from_str(&j)) {
        Ok(Ok(v)) => v,
        _ => {
            tracing::warn!("cannot read the setting {key}");
            T::default()
        }
    }
}

async fn save<T: Serialize>(state: &AppState, key: &str, value: &T) -> AppResult<()> {
    let json = serde_json::to_string(value).map_err(|e| AppError::Internal(e.into()))?;
    Ok(state.set_setting(key, &state.cipher.seal(&json)?).await?)
}

pub async fn prefs(state: &AppState, user_id: i32) -> AiPrefs {
    load(state, &key(user_id, "ai_prefs")).await
}

pub async fn own_provider(state: &AppState, user_id: i32) -> Provider {
    let mut p: Provider = load(state, &key(user_id, "ai_provider")).await;
    if p.kind.is_empty() {
        p.kind = "openai".into();
    }
    p
}

pub async fn server_provider(state: &AppState) -> Provider {
    let get = |k: &'static str| async move { state.get_setting(k).await.unwrap_or_default() };
    let secret = |k: &'static str| async move { state.cipher.open(&get(k).await).unwrap_or_default() };
    Provider {
        kind: if get("ai_provider").await == "anthropic" { "anthropic".into() } else { "openai".into() },
        base_url: get("ai_base_url").await,
        model: get("ai_model").await,
        api_key: secret("ai_api_key").await,
        embed_model: get("ai_embed_model").await,
        embed_url: get("ai_embed_url").await,
        embed_key: secret("ai_embed_key").await,
    }
}

pub async fn opted_in(state: &AppState, user_id: i32) -> bool {
    state.get_setting(&key(user_id, "ai_opt_in")).await.as_deref() == Some("true")
}

pub async fn own_allowed(state: &AppState) -> bool {
    feature_enabled(state, "ai_own_keys", true).await
}

/// Otherwise every user could make the server knock on doors inside its network.
pub async fn private_allowed(state: &AppState, user: &user::Model) -> bool {
    state.cfg.desktop || user.is_admin || feature_enabled(state, "ai_own_private", false).await
}

pub async fn active(state: &AppState, user: &user::Model) -> AppResult<Active> {
    if !opted_in(state, user.id).await {
        return Err(AppError::Forbidden("Turn on the assistant in Settings → Assistant & spelling first.".into()));
    }
    let found = if prefs(state, user.id).await.own {
        if !own_allowed(state).await {
            return Err(AppError::Forbidden("Own AI providers are turned off on this server.".into()));
        }
        Active { provider: own_provider(state, user.id).await, private_ok: private_allowed(state, user).await, own: true }
    } else {
        if !feature_enabled(state, "feature_ai", false).await {
            return Err(AppError::Forbidden("This server offers no AI. Add your own provider in Settings → Assistant & spelling.".into()));
        }
        Active { provider: server_provider(state).await, private_ok: true, own: false }
    };
    if !found.provider.usable() {
        return Err(AppError::bad("The AI provider is not set up yet: choose a model and enter a key or an address."));
    }
    Ok(found)
}

/// Like [`active`], for a request that costs something: the server's key is shared.
pub async fn take(state: &AppState, user: &user::Model) -> AppResult<Active> {
    take_from(state, user, "ai", 60).await
}

/// `max` requests of a kind in ten minutes.
pub async fn take_from(state: &AppState, user: &user::Model, kind: &str, max: u32) -> AppResult<Active> {
    let a = active(state, user).await?;
    if !a.own && state.rate_limited(&format!("{kind}:{}", user.id), max, std::time::Duration::from_secs(600)) {
        return Err(AppError::TooManyRequests);
    }
    Ok(a)
}

/// The signed-in user, for calling the app's own handlers.
pub fn auth(user: &user::Model) -> AuthUser {
    AuthUser { user: user.clone(), session_id: 0, scopes: None }
}

/// What every request says about the person.
pub fn about(user: &user::Model, prefs: &AiPrefs) -> String {
    let mut s = String::new();
    if !user.name.is_empty() {
        s.push_str(&format!("\nThe user's name is {}.", user.name));
    }
    if !prefs.language.is_empty() {
        s.push_str(&format!("\nWrite answers and summaries in {}. Write mails in the language of the conversation they belong to.", prefs.language));
    }
    if !prefs.instructions.is_empty() {
        s.push_str(&format!("\nThe user's own wishes:\n{}", prefs.instructions));
    }
    s
}

pub fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// Some local models write down their thoughts first.
pub fn without_thoughts(s: &str) -> &str {
    let t = s.trim();
    match t.strip_prefix("<think>") {
        Some(rest) => rest.split_once("</think>").map_or("", |(_, answer)| answer.trim()),
        None => t,
    }
}

#[cfg(test)]
mod tests;
