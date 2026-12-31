use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use unicode_normalization::UnicodeNormalization;

use crate::network::NetworkPrefs;
use crate::proxy::ProxyView;

pub const PROFILE_NAME_MAX: usize = 60;
pub const PROFILE_NOTE_MAX: usize = 200;
pub const AVATAR_COUNT: u8 = 8;
pub const MAX_RUNNING_LIMIT: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChromeState {
    Stopped,
    Starting,
    Running,
    Stopping,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChromeMode {
    Control,
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BrowserEngine {
    #[default]
    Auto,
    Cef,
    Chrome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ControlMode {
    #[default]
    AgentManaged,
    HumanTakeover,
    NeedsHuman,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    SignedIn,
    SignedOut,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabInfo {
    pub id: String,
    pub title: String,
    pub url: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChromeView {
    pub state: ChromeState,
    pub mode: Option<ChromeMode>,
    pub started_at: Option<i64>,
    pub error: Option<String>,
    pub tabs: Vec<TabInfo>,
    pub parked: bool,
    #[serde(default)]
    pub resting: bool,
    #[serde(default)]
    pub engine: Option<BrowserEngine>,
    #[serde(default)]
    pub control_mode: ControlMode,
    #[serde(default)]
    pub takeover_reason: Option<String>,
}

impl Default for ChromeView {
    fn default() -> Self {
        Self {
            state: ChromeState::Stopped,
            mode: None,
            started_at: None,
            error: None,
            tabs: Vec::new(),
            parked: false,
            resting: false,
            engine: None,
            control_mode: ControlMode::AgentManaged,
            takeover_reason: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedNetwork {
    pub timezone: Option<String>,
    pub languages: Option<Vec<String>>,
    pub at: i64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub country_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub machine_clock: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub wanted_timezone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetworkView {
    pub prefs: NetworkPrefs,
    pub applied: Option<AppliedNetwork>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub state: SessionState,
    pub checked_at: Option<i64>,
}

impl Default for SessionView {
    fn default() -> Self {
        Self {
            state: SessionState::Unknown,
            checked_at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FlowAccountView {
    pub credits: Option<i64>,
    pub credits_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub avatar: u8,
    pub note: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_opened_at: Option<i64>,
    pub proxy: Option<ProxyView>,
    pub chrome: ChromeView,
    pub session: SessionView,
    pub network: NetworkView,
    pub flow: FlowAccountView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ProxyChange {
    Keep,
    None,
    Set { raw: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileInput {
    pub name: String,
    pub avatar: u8,
    pub note: String,
    pub proxy: ProxyChange,
    #[serde(default)]
    pub network: Option<NetworkPrefs>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidProfileFields {
    pub name: String,
    pub note: String,
    pub avatar: u8,
}

pub fn normalize_profile_name(name: &str) -> String {
    let nfc: String = name.nfc().collect();
    nfc.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn validate_profile_fields(
    name: &str,
    note: &str,
    avatar: u8,
    other_names: &[String],
) -> std::result::Result<ValidProfileFields, BTreeMap<String, String>> {
    let mut errors = BTreeMap::new();
    let clean_name = normalize_profile_name(name);
    let clean_note: String = note.nfc().collect::<String>().trim().to_string();

    if clean_name.is_empty() {
        errors.insert("name".to_string(), "Profile name is required".to_string());
    } else if clean_name.chars().count() > PROFILE_NAME_MAX {
        errors.insert(
            "name".to_string(),
            format!("Profile name must be at most {PROFILE_NAME_MAX} characters"),
        );
    } else if clean_name.chars().any(|c| c.is_control()) {
        errors.insert(
            "name".to_string(),
            "Profile name contains invalid control characters".to_string(),
        );
    } else if other_names
        .iter()
        .any(|other| normalize_profile_name(other).to_lowercase() == clean_name.to_lowercase())
    {
        errors.insert(
            "name".to_string(),
            "A profile with this name already exists".to_string(),
        );
    }

    if clean_note.chars().count() > PROFILE_NOTE_MAX {
        errors.insert(
            "note".to_string(),
            format!("Note must be at most {PROFILE_NOTE_MAX} characters"),
        );
    }
    if avatar >= AVATAR_COUNT {
        errors.insert("avatar".to_string(), "Select a valid avatar".to_string());
    }

    if errors.is_empty() {
        Ok(ValidProfileFields {
            name: clean_name,
            note: clean_note,
            avatar,
        })
    } else {
        Err(errors)
    }
}

pub fn can_start_chrome(state: ChromeState) -> bool {
    matches!(state, ChromeState::Stopped | ChromeState::Error)
}

pub fn can_stop_chrome(state: ChromeState) -> bool {
    matches!(state, ChromeState::Starting | ChromeState::Running)
}

pub fn can_delete_profile(state: ChromeState) -> bool {
    matches!(state, ChromeState::Stopped | ChromeState::Error)
}

pub fn can_transition_chrome(from: ChromeState, to: ChromeState) -> bool {
    matches!(
        (from, to),
        (ChromeState::Stopped, ChromeState::Starting)
            | (
                ChromeState::Starting,
                ChromeState::Running
                    | ChromeState::Stopping
                    | ChromeState::Error
                    | ChromeState::Stopped
            )
            | (
                ChromeState::Running,
                ChromeState::Stopping | ChromeState::Stopped | ChromeState::Error
            )
            | (ChromeState::Stopping, ChromeState::Stopped | ChromeState::Error)
            | (ChromeState::Error, ChromeState::Starting | ChromeState::Stopped)
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieLike {
    pub name: String,
    pub domain: String,
}

/// Conservative session check using only cookie host + name (never decrypts cookie values).
pub fn infer_session_from_cookies(cookies: Option<&[CookieLike]>) -> SessionState {
    let Some(list) = cookies else {
        return SessionState::Unknown;
    };
    let signed_in = list.iter().any(|c| {
        let d = c.domain.trim_start_matches('.').to_ascii_lowercase();
        let is_google = d == "google.com" || d.ends_with(".google.com");
        is_google && (c.name == "SID" || c.name == "__Secure-1PSID")
    });
    if signed_in {
        SessionState::SignedIn
    } else {
        SessionState::SignedOut
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_google_session_conservatively() {
        assert_eq!(infer_session_from_cookies(None), SessionState::Unknown);
        assert_eq!(
            infer_session_from_cookies(Some(&[CookieLike {
                name: "PREF".into(),
                domain: ".google.com".into()
            }])),
            SessionState::SignedOut
        );
        assert_eq!(
            infer_session_from_cookies(Some(&[CookieLike {
                name: "__Secure-1PSID".into(),
                domain: ".google.com".into()
            }])),
            SessionState::SignedIn
        );
    }
}
