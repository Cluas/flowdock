use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CefBrowserMode {
    Osr,
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CefControlMode {
    AgentManaged,
    HumanTakeover,
    NeedsHuman,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum HostCommand {
    Ping,
    CreateBrowser {
        profile_id: String,
        url: String,
        #[serde(default = "default_width")]
        width: u32,
        #[serde(default = "default_height")]
        height: u32,
        #[serde(default = "default_mode")]
        mode: CefBrowserMode,
        cache_path: String,
        #[serde(default)]
        proxy_server: Option<String>,
        #[serde(default)]
        accept_language: Option<String>,
    },
    CloseBrowser {
        profile_id: String,
    },
    Navigate {
        profile_id: String,
        url: String,
    },
    Resize {
        profile_id: String,
        width: u32,
        height: u32,
    },
    CaptureFrame {
        profile_id: String,
        #[serde(default = "default_quality")]
        quality: u8,
    },
    SendInput {
        profile_id: String,
        input: Value,
    },
    CdpSend {
        profile_id: String,
        payload: String,
    },
    SetControlMode {
        profile_id: String,
        mode: CefControlMode,
        #[serde(default)]
        reason: Option<String>,
    },
    Focus {
        profile_id: String,
    },
    Shutdown,
}

fn default_width() -> u32 {
    1280
}
fn default_height() -> u32 {
    840
}
fn default_mode() -> CefBrowserMode {
    CefBrowserMode::Osr
}
fn default_quality() -> u8 {
    75
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum HostEvent {
    Ready {
        version: String,
    },
    Pong,
    BrowserCreated {
        profile_id: String,
        browser_id: i32,
        mode: CefBrowserMode,
    },
    BrowserClosed {
        profile_id: String,
    },
    Navigated {
        profile_id: String,
        url: String,
        title: String,
    },
    Frame {
        profile_id: String,
        width: u32,
        height: u32,
        jpeg_base64: String,
        at: i64,
    },
    CdpMessage {
        profile_id: String,
        payload: String,
    },
    ControlModeChanged {
        profile_id: String,
        mode: CefControlMode,
        reason: Option<String>,
    },
    Error {
        profile_id: Option<String>,
        message: String,
    },
}
