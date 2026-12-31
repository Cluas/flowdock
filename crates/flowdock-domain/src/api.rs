use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

use crate::character::Character;
use crate::flow::Job;
use crate::lightwait::WaitMode;
use crate::profile::{BrowserEngine, Profile};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiScope {
    Read,
    Generate,
    Characters,
}

pub const API_PORT_DEFAULT: u16 = 47831;
pub const REMOTE_PORT_DEFAULT: u16 = 47832;
pub const API_RATE_PER_MIN: usize = 60;
pub const API_JSON_MAX_BYTES: usize = 256 * 1024;
pub const API_WAIT_MAX_SEC: u64 = 50;
pub const API_WAIT_DEFAULT_SEC: u64 = 30;
pub const REMOTE_LINK_TTL_SEC: u64 = 3600;
pub const API_GUIDE_URI: &str = "flowdock://guide";

pub static IDEMPOTENCY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\x21-\x7e]{1,200}$").unwrap());

pub const MCP_TOOL_NAMES: &[(&str, &str)] = &[
    ("flow_status", "Ready, held, and running profiles, queue depth, and remaining credits. 0 credits."),
    ("flow_models", "Supported Flow models, modes, options, and observed credit prices. 0 credits."),
    ("flow_upload_reference", "Stage a local image (<= 20 MB) or video (<= 1 GB) from path or base64. 0 credits."),
    ("flow_generate", "Create images or videos on Flow. Uses real credits; requires request_id."),
    ("flow_get_job", "Get status and outputs of a job owned by this key. 0 credits."),
    ("flow_wait_job", "Long-poll up to 50s for job completion. 0 credits."),
    ("flow_list_jobs", "List jobs owned by this key, newest first. 0 credits."),
    ("flow_cancel_job", "Cancel a queued or running job; spent Flow credits are not refunded."),
    ("flow_extend_video", "Extend a Veo or Omni 1.2 video by 4s with Omni 1.2 Flash; requires request_id."),
    ("flow_edit_video", "Edit a finished Flow video with a prompt; requires request_id."),
    ("flow_upscale", "Create a 1080p Veo or 720p Omni 360p copy; requires request_id."),
    ("flow_list_characters", "List shared local characters and voices. 0 credits."),
    ("flow_create_character", "Create a shared character from an uploaded portrait and voice. 0 credits."),
    ("flow_list_voices", "List Flow's 30 preset voices with descriptions. 0 credits."),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RemoteMode {
    #[default]
    Off,
    Quick,
    Named,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RemoteState {
    #[default]
    Off,
    WaitingApi,
    Downloading,
    Starting,
    Verifying,
    Online,
    Retrying,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteView {
    pub mode: RemoteMode,
    pub state: RemoteState,
    pub progress: Option<f64>,
    pub url: Option<String>,
    pub error: Option<String>,
    pub attempt: u32,
    pub since: Option<i64>,
    pub hostname: Option<String>,
    pub has_token: bool,
    pub token_hint: Option<String>,
    pub port: u16,
    pub vault_available: bool,
    pub tunnel_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthGrantView {
    pub id: String,
    pub client_name: String,
    pub redirect_host: String,
    pub key_id: String,
    pub key_name: String,
    pub scopes: Vec<ApiScope>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyDraft {
    pub name: String,
    pub scopes: Vec<ApiScope>,
    pub daily_cap: i64,
    #[serde(default)]
    pub remote: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyView {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub scopes: Vec<ApiScope>,
    pub daily_cap: i64,
    pub spent_today: i64,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub remote: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiView {
    pub enabled: bool,
    pub port: u16,
    pub listening: bool,
    pub error: Option<String>,
    pub keys: Vec<ApiKeyView>,
    pub remote: RemoteView,
    pub grants: Vec<OAuthGrantView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub thumb_interval_sec: u64,
    pub max_running: usize,
    pub chrome_path: Option<String>,
    pub sign_in_plain: bool,
    pub job_credit_cap: i64,
    pub daily_credit_cap: i64,
    pub auto_start_chrome: bool,
    pub pacing_sec: u64,
    pub max_concurrent: usize,
    pub jobs_per_profile: usize,
    pub work_items_limit: usize,
    pub library_dir: Option<String>,
    pub park_chrome: bool,
    pub wait_mode: WaitMode,
    pub agree_image_rights: bool,
    pub chrome_hold_sec: u64,
    pub chrome_idle_min: u64,
    pub remove_logo: bool,
    pub api_enabled: bool,
    pub api_port: u16,
    pub remote_mode: RemoteMode,
    pub remote_hostname: Option<String>,
    pub remote_port: u16,
    #[serde(default)]
    pub browser_engine: BrowserEngine,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            thumb_interval_sec: 5,
            max_running: 6,
            chrome_path: None,
            sign_in_plain: true,
            job_credit_cap: 50,
            daily_credit_cap: 0,
            auto_start_chrome: true,
            pacing_sec: 2,
            max_concurrent: 3,
            jobs_per_profile: 1,
            work_items_limit: 40,
            library_dir: None,
            park_chrome: true,
            wait_mode: WaitMode::Full,
            agree_image_rights: true,
            chrome_hold_sec: 15,
            chrome_idle_min: 10,
            remove_logo: true,
            api_enabled: false,
            api_port: API_PORT_DEFAULT,
            remote_mode: RemoteMode::Off,
            remote_hostname: None,
            remote_port: REMOTE_PORT_DEFAULT,
            browser_engine: BrowserEngine::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ChromeEnvInfo {
    pub found: bool,
    pub path: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub version: String,
    pub platform: String,
    pub chrome: ChromeEnvInfo,
    #[serde(default)]
    pub cef: ChromeEnvInfo,
    pub vault_available: bool,
    pub data_dir: String,
    pub library_dir: String,
    pub logo_engine: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct QueueView {
    pub paused: bool,
    pub active: std::collections::BTreeMap<String, String>,
    pub holds: std::collections::BTreeMap<String, String>,
    pub waiting: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioSnapshot {
    pub profiles: Vec<Profile>,
    pub settings: Settings,
    pub env: Environment,
    pub jobs: Vec<Job>,
    pub jobs_more: bool,
    pub queue: QueueView,
    pub characters: Vec<Character>,
    pub api: ApiView,
}
