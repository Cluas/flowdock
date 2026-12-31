use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flowdock_domain::FlowDockError;
use serde_json::{json, Value};
use tokio::sync::{broadcast, oneshot};

use crate::cdp_pipe::{CdpError, CdpEvent, CdpPipe};

pub const NAV_REPLY_MS: u64 = 15_000;
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// CDP modifier bits.
pub mod modifiers {
    pub const ALT: u8 = 1;
    pub const CTRL: u8 = 2;
    pub const META: u8 = 4;
    pub const SHIFT: u8 = 8;
}

/// A POST request the page sent, with body and wire headers (lower-case names, memory only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentRequest {
    pub url: String,
    pub body: String,
    pub headers: HashMap<String, String>,
}

/// An HTTP response observed from Chrome's Network domain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedResponse {
    pub url: String,
    pub status: u16,
    pub body: String,
}

#[derive(Debug, Clone, Default)]
pub struct NetStats {
    pub bodies: usize,
    pub body_errors: usize,
    pub failed: usize,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct BehaviorProfile {
    pub mouse_speed: f64,
    pub mouse_smoothness: f64,
    pub overshoot_chance: f64,
    pub typing_cps_min: f64,
    pub typing_cps_max: f64,
    pub thinking_pause_chance: f64,
    pub thinking_pause_ms_min: u64,
    pub thinking_pause_ms_max: u64,
}

impl Default for BehaviorProfile {
    fn default() -> Self {
        Self {
            mouse_speed: 1.0,
            mouse_smoothness: 1.0,
            overshoot_chance: 0.15,
            typing_cps_min: 7.0,
            typing_cps_max: 14.0,
            thinking_pause_chance: 0.12,
            thinking_pause_ms_min: 180,
            thinking_pause_ms_max: 550,
        }
    }
}

/// Channel bound to one Chrome tab session (allows mocking in unit tests).
#[derive(Clone)]
pub struct TabChannel {
    pub target_id: String,
    pub session_id: String,
    pipe: CdpPipe,
    closed_flag: Arc<AtomicBool>,
}

impl TabChannel {
    pub fn new(
        target_id: String,
        session_id: String,
        pipe: CdpPipe,
        closed_flag: Arc<AtomicBool>,
    ) -> Self {
        Self {
            target_id,
            session_id,
            pipe,
            closed_flag,
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed_flag.load(Ordering::SeqCst) || self.pipe.is_closed()
    }

    pub fn mark_closed(&self) {
        self.closed_flag.store(true, Ordering::SeqCst);
    }

    pub async fn send(
        &self,
        method: &str,
        params: Value,
        timeout_ms: Option<u64>,
    ) -> Result<Value, CdpError> {
        self.pipe
            .send(method, params, Some(&self.session_id), timeout_ms)
            .await
    }

    pub async fn send_browser(
        &self,
        method: &str,
        params: Value,
        timeout_ms: Option<u64>,
    ) -> Result<Value, CdpError> {
        self.pipe.send(method, params, None, timeout_ms).await
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CdpEvent> {
        self.pipe.subscribe()
    }
}

/// Minimal RFC 4648 base64 decoder (zero external dependency in `flowdock-chrome`).
pub fn decode_base64(input: &str) -> Result<Vec<u8>, FlowDockError> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return Err(FlowDockError::chrome("Invalid base64 payload from Chrome")),
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}

struct PendingResponse {
    url: String,
    status: u16,
    chunks: Option<Vec<Vec<u8>>>,
    early: Vec<Vec<u8>>,
    size: usize,
}

#[derive(Default)]
struct DetailPartial {
    url: Option<String>,
    body: Option<String>,
    headers: HashMap<String, String>,
    extra: Option<HashMap<String, String>>,
}

struct WatcherState {
    pending: HashMap<String, PendingResponse>,
    details: HashMap<String, DetailPartial>,
    net: NetStats,
    chooser: Option<(Vec<String>, oneshot::Sender<Result<(), FlowDockError>>)>,
}

/// Drives one Chrome tab for Flow automation: isolated-world DOM probes,
/// real input events, network observation, and native file chooser interception.
pub struct TabControl {
    ch: TabChannel,
    world: Arc<Mutex<Option<i64>>>,
    net_on: Arc<AtomicBool>,
    disposed: Arc<AtomicBool>,
    behavior: Arc<Mutex<BehaviorProfile>>,
    last_mouse: Arc<Mutex<Option<(f64, f64)>>>,
    watchers: Arc<Mutex<WatcherState>>,
    resp_tx: broadcast::Sender<ObservedResponse>,
    req_tx: broadcast::Sender<String>,
    sent_tx: broadcast::Sender<SentRequest>,
}

impl TabControl {
    pub fn new(ch: TabChannel) -> Self {
        let (resp_tx, _) = broadcast::channel(256);
        let (req_tx, _) = broadcast::channel(256);
        let (sent_tx, _) = broadcast::channel(128);
        let watchers = Arc::new(Mutex::new(WatcherState {
            pending: HashMap::new(),
            details: HashMap::new(),
            net: NetStats::default(),
            chooser: None,
        }));
        let disposed = Arc::new(AtomicBool::new(false));

        let ctrl = Self {
            ch: ch.clone(),
            world: Arc::new(Mutex::new(None)),
            net_on: Arc::new(AtomicBool::new(false)),
            disposed: disposed.clone(),
            behavior: Arc::new(Mutex::new(BehaviorProfile::default())),
            last_mouse: Arc::new(Mutex::new(None)),
            watchers: watchers.clone(),
            resp_tx: resp_tx.clone(),
            req_tx: req_tx.clone(),
            sent_tx: sent_tx.clone(),
        };

        let mut rx = ch.subscribe();
        let session_id = ch.session_id.clone();
        tokio::spawn(async move {
            loop {
                if disposed.load(Ordering::SeqCst) || ch.is_closed() {
                    break;
                }
                match rx.recv().await {
                    Ok(ev) => {
                        if ev.session_id.as_deref() != Some(session_id.as_str()) {
                            continue;
                        }
                        handle_tab_event(
                            &ch,
                            &watchers,
                            &resp_tx,
                            &req_tx,
                            &sent_tx,
                            ev,
                        )
                        .await;
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        ctrl
    }

    pub fn target_id(&self) -> &str {
        &self.ch.target_id
    }

    pub fn is_closed(&self) -> bool {
        self.disposed.load(Ordering::SeqCst) || self.ch.is_closed()
    }

    fn ensure_alive(&self) -> Result<(), FlowDockError> {
        if self.is_closed() {
            Err(FlowDockError::chrome("Flow tab is closed"))
        } else {
            Ok(())
        }
    }

    pub fn set_behavior(&self, profile: BehaviorProfile) {
        *self.behavior.lock().expect("behavior poisoned") = profile;
    }

    pub fn net_stats(&self) -> NetStats {
        self.watchers.lock().expect("watchers poisoned").net.clone()
    }

    pub fn subscribe_responses(&self) -> broadcast::Receiver<ObservedResponse> {
        self.resp_tx.subscribe()
    }

    pub fn subscribe_requests(&self) -> broadcast::Receiver<String> {
        self.req_tx.subscribe()
    }

    pub fn subscribe_sent_requests(&self) -> broadcast::Receiver<SentRequest> {
        self.sent_tx.subscribe()
    }

    pub async fn enable_network(&self) -> Result<(), FlowDockError> {
        self.ensure_alive()?;
        if self.net_on.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.ch
            .send(
                "Network.enable",
                json!({
                    "maxTotalBufferSize": 64 * 1024 * 1024,
                    "maxResourceBufferSize": MAX_BODY_BYTES,
                }),
                None,
            )
            .await?;
        self.net_on.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub async fn disable_network(&self) -> Result<(), FlowDockError> {
        if !self.net_on.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        self.watchers
            .lock()
            .expect("watchers poisoned")
            .pending
            .clear();
        if !self.ch.is_closed() {
            let _ = self.ch.send("Network.disable", json!({}), Some(4_000)).await;
        }
        Ok(())
    }

    /// Evaluates JS in an isolated world (never touches page world, never calls `Runtime.enable`).
    pub async fn evaluate(&self, expression: &str) -> Result<Value, FlowDockError> {
        self.ensure_alive()?;
        for attempt in 0..2 {
            let ctx_id = {
                let cached = *self.world.lock().expect("world poisoned");
                match cached {
                    Some(id) => id,
                    None => {
                        let r = self
                            .ch
                            .send(
                                "Page.createIsolatedWorld",
                                json!({
                                    "frameId": self.ch.target_id,
                                    "worldName": "fs-flow-driver",
                                    "grantUniveralAccess": false,
                                }),
                                Some(8_000),
                            )
                            .await?;
                        let id = r
                            .get("executionContextId")
                            .and_then(Value::as_i64)
                            .ok_or_else(|| {
                                FlowDockError::chrome("Missing executionContextId from Chrome")
                            })?;
                        *self.world.lock().expect("world poisoned") = Some(id);
                        id
                    }
                }
            };

            match self
                .ch
                .send(
                    "Runtime.evaluate",
                    json!({
                        "expression": expression,
                        "contextId": ctx_id,
                        "returnByValue": true,
                        "awaitPromise": true,
                        "silent": true,
                    }),
                    Some(15_000),
                )
                .await
            {
                Ok(resp) => {
                    if let Some(exc) = resp.get("exceptionDetails") {
                        let msg = exc
                            .get("exception")
                            .and_then(|e| e.get("description"))
                            .and_then(Value::as_str)
                            .or_else(|| exc.get("text").and_then(Value::as_str))
                            .unwrap_or("isolated script error");
                        *self.world.lock().expect("world poisoned") = None;
                        if attempt == 0 && msg.to_ascii_lowercase().contains("context") {
                            continue;
                        }
                        return Err(FlowDockError::chrome(msg));
                    }
                    return Ok(resp
                        .get("result")
                        .and_then(|r| r.get("value"))
                        .cloned()
                        .unwrap_or(Value::Null));
                }
                Err(e) => {
                    *self.world.lock().expect("world poisoned") = None;
                    let low = e.message.to_ascii_lowercase();
                    if attempt == 0
                        && (low.contains("context")
                            || low.contains("cannot find")
                            || low.contains("destroyed"))
                    {
                        continue;
                    }
                    return Err(e.into());
                }
            }
        }
        Err(FlowDockError::chrome("Isolated world evaluation failed"))
    }

    pub async fn navigate(&self, url: &str, reply_ms: u64) -> Result<(), FlowDockError> {
        self.ensure_alive()?;
        *self.world.lock().expect("world poisoned") = None;
        let fut = self
            .ch
            .send("Page.navigate", json!({ "url": url }), Some(reply_ms + 60_000));
        match tokio::time::timeout(Duration::from_millis(reply_ms), fut).await {
            Ok(Ok(val)) => {
                if let Some(err_text) = val.get("errorText").and_then(Value::as_str) {
                    if !err_text.is_empty() {
                        return Err(FlowDockError::chrome(format!(
                            "Failed to open {url} ({err_text})"
                        )));
                    }
                }
                Ok(())
            }
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Ok(()),
        }
    }

    pub async fn activate(&self) -> Result<(), FlowDockError> {
        self.ensure_alive()?;
        self.ch
            .send_browser(
                "Target.activateTarget",
                json!({ "targetId": self.ch.target_id }),
                None,
            )
            .await?;
        Ok(())
    }

    pub async fn ensure_window_shown(&self) -> Result<(), FlowDockError> {
        self.ensure_alive()?;
        let r = self
            .ch
            .send_browser(
                "Browser.getWindowForTarget",
                json!({ "targetId": self.ch.target_id }),
                None,
            )
            .await?;
        let state = r
            .get("bounds")
            .and_then(|b| b.get("windowState"))
            .and_then(Value::as_str);
        if state == Some("minimized") {
            if let Some(window_id) = r.get("windowId").and_then(Value::as_i64) {
                self.ch
                    .send_browser(
                        "Browser.setWindowBounds",
                        json!({ "windowId": window_id, "bounds": { "windowState": "normal" } }),
                        None,
                    )
                    .await?;
            }
        }
        Ok(())
    }

    pub async fn move_mouse(&self, x: f64, y: f64) -> Result<(), FlowDockError> {
        self.ensure_alive()?;
        let from = self
            .last_mouse
            .lock()
            .expect("mouse poisoned")
            .unwrap_or((x - 180.0, y - 90.0));
        let dist = ((x - from.0).powi(2) + (y - from.1).powi(2)).sqrt();
        if dist < 3.0 {
            *self.last_mouse.lock().expect("mouse poisoned") = Some((x, y));
            return Ok(());
        }
        let b = *self.behavior.lock().expect("behavior poisoned");
        let steps = ((dist / 18.0) * b.mouse_smoothness.max(0.5))
            .round()
            .clamp(4.0, 24.0) as usize;
        let perp_x = -(y - from.1) / dist;
        let perp_y = (x - from.0) / dist;
        let cx = (from.0 + x) / 2.0 + perp_x * dist * 0.12;
        let cy = (from.1 + y) / 2.0 + perp_y * dist * 0.12;

        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let ease = if t < 0.5 {
                2.0 * t * t
            } else {
                -1.0 + (4.0 - 2.0 * t) * t
            };
            let bx = ((1.0 - ease).powi(2) * from.0
                + 2.0 * (1.0 - ease) * ease * cx
                + ease.powi(2) * x)
                .round();
            let by = ((1.0 - ease).powi(2) * from.1
                + 2.0 * (1.0 - ease) * ease * cy
                + ease.powi(2) * y)
                .round();
            self.ch
                .send(
                    "Input.dispatchMouseEvent",
                    json!({ "type": "mouseMoved", "x": bx, "y": by }),
                    None,
                )
                .await?;
            tokio::time::sleep(Duration::from_millis((8.0 / b.mouse_speed.max(0.3)) as u64)).await;
        }
        *self.last_mouse.lock().expect("mouse poisoned") = Some((x, y));
        Ok(())
    }

    pub async fn click(&self, x: f64, y: f64) -> Result<(), FlowDockError> {
        self.ensure_alive()?;
        self.move_mouse(x, y).await?;
        tokio::time::sleep(Duration::from_millis(45)).await;
        self.ch
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mousePressed", "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1 }),
                None,
            )
            .await?;
        tokio::time::sleep(Duration::from_millis(70)).await;
        self.ch
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseReleased", "x": x, "y": y, "button": "left", "buttons": 0, "clickCount": 1 }),
                None,
            )
            .await?;
        Ok(())
    }

    pub async fn hover(&self, x: f64, y: f64) -> Result<(), FlowDockError> {
        self.ensure_alive()?;
        self.ch
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseMoved", "x": x, "y": y }),
                None,
            )
            .await?;
        Ok(())
    }

    pub async fn drag(
        &self,
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
        steps: usize,
    ) -> Result<(), FlowDockError> {
        self.ensure_alive()?;
        let steps = steps.max(4);
        self.move_mouse(from_x, from_y).await?;
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.ch
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mousePressed", "x": from_x, "y": from_y, "button": "left", "buttons": 1, "clickCount": 1 }),
                None,
            )
            .await?;
        tokio::time::sleep(Duration::from_millis(60)).await;
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let x = from_x + (to_x - from_x) * t;
            let y = from_y + (to_y - from_y) * t;
            self.ch
                .send(
                    "Input.dispatchMouseEvent",
                    json!({ "type": "mouseMoved", "x": x, "y": y, "button": "left", "buttons": 1 }),
                    None,
                )
                .await?;
            tokio::time::sleep(Duration::from_millis(24)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.ch
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseReleased", "x": to_x, "y": to_y, "button": "left", "buttons": 0, "clickCount": 1 }),
                None,
            )
            .await?;
        Ok(())
    }

    pub async fn key(&self, name: &str, mods: u8) -> Result<(), FlowDockError> {
        self.ensure_alive()?;
        let (key, code, vk, typed): (&str, &str, i32, Option<&str>) = match name {
            "Enter" => ("Enter", "Enter", 13, Some("\r")),
            "Escape" => ("Escape", "Escape", 27, None),
            "Tab" => ("Tab", "Tab", 9, None),
            "Backspace" => ("Backspace", "Backspace", 8, None),
            "Delete" => ("Delete", "Delete", 46, None),
            "End" => ("End", "End", 35, None),
            "ArrowLeft" => ("ArrowLeft", "ArrowLeft", 37, None),
            "ArrowRight" => ("ArrowRight", "ArrowRight", 39, None),
            "a" => ("a", "KeyA", 65, Some("a")),
            other => {
                return Err(FlowDockError::validation(format!("Unknown key: {other}")));
            }
        };
        let mut down = json!({
            "type": if typed.is_some() && mods == 0 { "keyDown" } else { "rawKeyDown" },
            "key": key,
            "code": code,
            "windowsVirtualKeyCode": vk,
            "modifiers": mods,
        });
        if name == "a" && (mods & (modifiers::CTRL | modifiers::META)) != 0 {
            down["commands"] = json!(["selectAll"]);
        }
        if let Some(t) = typed {
            if mods == 0 {
                down["text"] = Value::String(t.to_string());
            }
        }
        self.ch.send("Input.dispatchKeyEvent", down, None).await?;
        tokio::time::sleep(Duration::from_millis(45)).await;
        self.ch
            .send(
                "Input.dispatchKeyEvent",
                json!({
                    "type": "keyUp",
                    "key": key,
                    "code": code,
                    "windowsVirtualKeyCode": vk,
                    "modifiers": mods,
                }),
                None,
            )
            .await?;
        Ok(())
    }

    pub async fn insert_text(&self, text: &str) -> Result<(), FlowDockError> {
        let chars: Vec<char> = text.chars().collect();
        for chunk in chars.chunks(120) {
            self.ensure_alive()?;
            let s: String = chunk.iter().collect();
            self.ch
                .send("Input.insertText", json!({ "text": s }), None)
                .await?;
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        Ok(())
    }

    pub async fn set_downloads(&self, behavior: &str) -> Result<(), FlowDockError> {
        self.ensure_alive()?;
        self.ch
            .send_browser(
                "Browser.setDownloadBehavior",
                json!({ "behavior": behavior }),
                Some(4_000),
            )
            .await?;
        Ok(())
    }

    /// Intercepts the next native file chooser opened by `open_fut` and supplies `files`.
    pub async fn with_file_chooser<F, Fut>(
        &self,
        files: Vec<String>,
        open_fut: F,
        timeout_ms: u64,
    ) -> Result<(), FlowDockError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<(), FlowDockError>>,
    {
        self.ensure_alive()?;
        self.ch.send("Page.enable", json!({}), None).await?;
        self.ch
            .send(
                "Page.setInterceptFileChooserDialog",
                json!({ "enabled": true }),
                None,
            )
            .await?;

        let (tx, rx) = oneshot::channel();
        self.watchers.lock().expect("watchers poisoned").chooser = Some((files, tx));

        let open_res = open_fut().await;
        let result = match open_res {
            Err(e) => Err(e),
            Ok(()) => match tokio::time::timeout(Duration::from_millis(timeout_ms), rx).await {
                Ok(Ok(r)) => r,
                Ok(Err(_)) => Err(FlowDockError::chrome("File chooser channel dropped")),
                Err(_) => Err(FlowDockError::chrome("Timed out waiting for file chooser")),
            },
        };

        self.watchers.lock().expect("watchers poisoned").chooser = None;
        if !self.ch.is_closed() {
            let _ = self
                .ch
                .send(
                    "Page.setInterceptFileChooserDialog",
                    json!({ "enabled": false }),
                    Some(4_000),
                )
                .await;
            let _ = self.ch.send("Page.disable", json!({}), Some(4_000)).await;
        }
        result
    }

    /// Fetches a URL using Chrome's own network stack (cookies + proxy + exit IP).
    pub async fn fetch_bytes(&self, url: &str) -> Result<(u16, Vec<u8>), FlowDockError> {
        self.ensure_alive()?;
        let r = self
            .ch
            .send(
                "Network.loadNetworkResource",
                json!({
                    "frameId": self.ch.target_id,
                    "url": url,
                    "options": { "disableCache": false, "includeCredentials": true },
                }),
                Some(30_000),
            )
            .await?;
        let res = r
            .get("resource")
            .ok_or_else(|| FlowDockError::chrome("Missing resource in loadNetworkResource"))?;
        let status = res
            .get("httpStatusCode")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u16;
        let success = res.get("success").and_then(Value::as_bool).unwrap_or(false);
        let Some(handle) = res.get("stream").and_then(Value::as_str) else {
            return Ok((status, Vec::new()));
        };
        if !success {
            return Ok((status, Vec::new()));
        }

        let mut out = Vec::new();
        loop {
            let chunk = self
                .ch
                .send(
                    "IO.read",
                    json!({ "handle": handle, "size": 1_048_576 }),
                    Some(30_000),
                )
                .await;
            match chunk {
                Ok(c) => {
                    if let Some(data) = c.get("data").and_then(Value::as_str) {
                        if !data.is_empty() {
                            if c.get("base64Encoded")
                                .and_then(Value::as_bool)
                                .unwrap_or(false)
                            {
                                out.extend_from_slice(&decode_base64(data)?);
                            } else {
                                out.extend_from_slice(data.as_bytes());
                            }
                        }
                    }
                    if c.get("eof").and_then(Value::as_bool).unwrap_or(false) {
                        break;
                    }
                }
                Err(e) => {
                    let _ = self
                        .ch
                        .send("IO.close", json!({ "handle": handle }), Some(5_000))
                        .await;
                    return Err(e.into());
                }
            }
        }
        let _ = self
            .ch
            .send("IO.close", json!({ "handle": handle }), Some(5_000))
            .await;
        Ok((if status == 0 { 200 } else { status }, out))
    }

    /// Captures the next download Chrome saves into `dir`.
    pub async fn capture_download<F, Fut>(
        &self,
        dir: &Path,
        start: F,
        timeout_ms: u64,
    ) -> Result<PathBuf, FlowDockError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<(), FlowDockError>>,
    {
        self.ensure_alive()?;
        std::fs::create_dir_all(dir)
            .map_err(|e| FlowDockError::chrome(format!("Failed to create export dir: {e}")))?;
        let before: HashSet<String> = std::fs::read_dir(dir)
            .map_err(|e| FlowDockError::chrome(format!("Failed to read export dir: {e}")))?
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();

        self.ch
            .send_browser(
                "Browser.setDownloadBehavior",
                json!({
                    "behavior": "allowAndName",
                    "downloadPath": dir.to_string_lossy(),
                    "eventsEnabled": false,
                }),
                Some(4_000),
            )
            .await?;

        let result = async {
            start().await?;
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            let mut last: Option<(String, u64, u32)> = None;
            loop {
                self.ensure_alive()?;
                let entries: Vec<String> = std::fs::read_dir(dir)
                    .map_err(|e| FlowDockError::chrome(e.to_string()))?
                    .filter_map(|e| e.ok())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| !before.contains(n))
                    .collect();
                let is_partial = |n: &str| {
                    let low = n.to_ascii_lowercase();
                    low.ends_with(".crdownload") || low.ends_with(".tmp") || low.ends_with(".part")
                };
                if !entries.iter().any(|n| is_partial(n)) {
                    if let Some(name) = entries.first() {
                        let path = dir.join(name);
                        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        if size > 0 {
                            match &mut last {
                                Some((prev_name, prev_size, same))
                                    if prev_name == name && *prev_size == size =>
                                {
                                    *same += 1;
                                    if *same >= 2 {
                                        return Ok(path);
                                    }
                                }
                                _ => last = Some((name.clone(), size, 0)),
                            }
                        }
                    }
                }
                if Instant::now() > deadline {
                    return Err(FlowDockError::chrome("Timed out waiting for Chrome export"));
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
        .await;

        if !self.ch.is_closed() {
            let _ = self
                .ch
                .send_browser(
                    "Browser.setDownloadBehavior",
                    json!({ "behavior": "default" }),
                    Some(4_000),
                )
                .await;
        }
        result
    }

    pub fn dispose(&self) {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut guard = self.watchers.lock().expect("watchers poisoned");
        guard.pending.clear();
        guard.details.clear();
        if let Some((_, tx)) = guard.chooser.take() {
            let _ = tx.send(Err(FlowDockError::chrome("Flow tab closed")));
        }
    }
}

async fn handle_tab_event(
    ch: &TabChannel,
    watchers: &Arc<Mutex<WatcherState>>,
    resp_tx: &broadcast::Sender<ObservedResponse>,
    req_tx: &broadcast::Sender<String>,
    sent_tx: &broadcast::Sender<SentRequest>,
    ev: CdpEvent,
) {
    match ev.method.as_str() {
        "Network.requestWillBeSent" => {
            let req = ev.params.get("request");
            if let Some(url) = req.and_then(|r| r.get("url")).and_then(Value::as_str) {
                let _ = req_tx.send(url.to_string());
                let method = req
                    .and_then(|r| r.get("method"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let post_data = req.and_then(|r| r.get("postData")).and_then(Value::as_str);
                let req_id = ev.params.get("requestId").and_then(Value::as_str);
                if method == "POST" {
                    if let (Some(id), Some(body)) = (req_id, post_data) {
                        let mut headers = HashMap::new();
                        if let Some(obj) = req
                            .and_then(|r| r.get("headers"))
                            .and_then(Value::as_object)
                        {
                            for (k, v) in obj {
                                if let Some(s) = v.as_str() {
                                    headers.insert(k.to_ascii_lowercase(), s.to_string());
                                }
                            }
                        }
                        let ready = {
                            let mut guard = watchers.lock().expect("watchers poisoned");
                            let entry = guard.details.entry(id.to_string()).or_default();
                            entry.url = Some(url.to_string());
                            entry.body = Some(body.to_string());
                            entry.headers.extend(headers);
                            if entry.extra.is_some() {
                                guard.details.remove(id)
                            } else {
                                if guard.details.len() > 64 {
                                    if let Some(first_key) = guard.details.keys().next().cloned() {
                                        guard.details.remove(&first_key);
                                    }
                                }
                                None
                            }
                        };
                        if let Some(done) = ready {
                            emit_sent_request(sent_tx, done);
                        }
                    }
                }
            }
        }
        "Network.requestWillBeSentExtraInfo" => {
            let req_id = ev.params.get("requestId").and_then(Value::as_str);
            let headers_obj = ev.params.get("headers").and_then(Value::as_object);
            if let (Some(id), Some(obj)) = (req_id, headers_obj) {
                let mut extra = HashMap::new();
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        extra.insert(k.to_ascii_lowercase(), s.to_string());
                    }
                }
                let ready = {
                    let mut guard = watchers.lock().expect("watchers poisoned");
                    let entry = guard.details.entry(id.to_string()).or_default();
                    entry.extra = Some(extra);
                    if entry.url.is_some() && entry.body.is_some() {
                        guard.details.remove(id)
                    } else {
                        if guard.details.len() > 64 {
                            if let Some(first_key) = guard.details.keys().next().cloned() {
                                guard.details.remove(&first_key);
                            }
                        }
                        None
                    }
                };
                if let Some(done) = ready {
                    emit_sent_request(sent_tx, done);
                }
            }
        }
        "Network.responseReceived" => {
            let req_id = ev.params.get("requestId").and_then(Value::as_str);
            let resp = ev.params.get("response");
            let url = resp.and_then(|r| r.get("url")).and_then(Value::as_str);
            let status = resp
                .and_then(|r| r.get("status"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as u16;
            if let (Some(id), Some(url)) = (req_id, url) {
                if resp_tx.receiver_count() == 0 {
                    return;
                }
                {
                    let mut guard = watchers.lock().expect("watchers poisoned");
                    guard.pending.insert(
                        id.to_string(),
                        PendingResponse {
                            url: url.to_string(),
                            status,
                            chunks: None,
                            early: Vec::new(),
                            size: 0,
                        },
                    );
                }
                let ch_clone = ch.clone();
                let watchers_clone = watchers.clone();
                let id_owned = id.to_string();
                tokio::spawn(async move {
                    if let Ok(r) = ch_clone
                        .send(
                            "Network.streamResourceContent",
                            json!({ "requestId": id_owned }),
                            Some(5_000),
                        )
                        .await
                    {
                        let head = r
                            .get("bufferedData")
                            .and_then(Value::as_str)
                            .and_then(|b64| decode_base64(b64).ok())
                            .unwrap_or_default();
                        let mut guard = watchers_clone.lock().expect("watchers poisoned");
                        if let Some(entry) = guard.pending.get_mut(&id_owned) {
                            let mut chunks = Vec::with_capacity(entry.early.len() + 1);
                            entry.size += head.len();
                            chunks.push(head);
                            chunks.append(&mut entry.early);
                            entry.chunks = Some(chunks);
                        }
                    }
                });
            }
        }
        "Network.dataReceived" => {
            let req_id = ev.params.get("requestId").and_then(Value::as_str);
            let data = ev.params.get("data").and_then(Value::as_str);
            if let (Some(id), Some(b64)) = (req_id, data) {
                if let Ok(bytes) = decode_base64(b64) {
                    let mut guard = watchers.lock().expect("watchers poisoned");
                    if let Some(entry) = guard.pending.get_mut(id) {
                        entry.size += bytes.len();
                        if let Some(chunks) = &mut entry.chunks {
                            chunks.push(bytes);
                        } else {
                            entry.early.push(bytes);
                        }
                    }
                }
            }
        }
        "Network.loadingFinished" => {
            let Some(id) = ev.params.get("requestId").and_then(Value::as_str) else {
                return;
            };
            let entry = watchers
                .lock()
                .expect("watchers poisoned")
                .pending
                .remove(id);
            let Some(entry) = entry else {
                return;
            };
            if let Some(chunks) = entry.chunks {
                if entry.size > 0 && entry.size <= MAX_BODY_BYTES {
                    let mut combined = Vec::with_capacity(entry.size);
                    for c in chunks {
                        combined.extend_from_slice(&c);
                    }
                    let body = String::from_utf8_lossy(&combined).into_owned();
                    watchers.lock().expect("watchers poisoned").net.bodies += 1;
                    let _ = resp_tx.send(ObservedResponse {
                        url: entry.url,
                        status: entry.status,
                        body,
                    });
                    return;
                }
            }
            let encoded_len = ev
                .params
                .get("encodedDataLength")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            if encoded_len > MAX_BODY_BYTES {
                watchers.lock().expect("watchers poisoned").net.last_error =
                    Some("body too large".into());
                return;
            }
            match ch
                .send(
                    "Network.getResponseBody",
                    json!({ "requestId": id }),
                    Some(10_000),
                )
                .await
            {
                Ok(r) => {
                    let raw_body = r.get("body").and_then(Value::as_str).unwrap_or("");
                    let body = if r
                        .get("base64Encoded")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    {
                        decode_base64(raw_body)
                            .map(|b| String::from_utf8_lossy(&b).into_owned())
                            .unwrap_or_default()
                    } else {
                        raw_body.to_string()
                    };
                    if body.len() <= MAX_BODY_BYTES {
                        watchers.lock().expect("watchers poisoned").net.bodies += 1;
                        let _ = resp_tx.send(ObservedResponse {
                            url: entry.url,
                            status: entry.status,
                            body,
                        });
                    }
                }
                Err(e) => {
                    let mut guard = watchers.lock().expect("watchers poisoned");
                    guard.net.body_errors += 1;
                    guard.net.last_error = Some(e.message);
                }
            }
        }
        "Network.loadingFailed" => {
            let Some(id) = ev.params.get("requestId").and_then(Value::as_str) else {
                return;
            };
            let entry = watchers
                .lock()
                .expect("watchers poisoned")
                .pending
                .remove(id);
            if let Some(entry) = entry {
                if let Some(chunks) = entry.chunks {
                    if entry.size > 0 && entry.size <= MAX_BODY_BYTES {
                        let mut combined = Vec::with_capacity(entry.size);
                        for c in chunks {
                            combined.extend_from_slice(&c);
                        }
                        let body = String::from_utf8_lossy(&combined).into_owned();
                        watchers.lock().expect("watchers poisoned").net.bodies += 1;
                        let _ = resp_tx.send(ObservedResponse {
                            url: entry.url,
                            status: entry.status,
                            body,
                        });
                        return;
                    }
                }
                let mut guard = watchers.lock().expect("watchers poisoned");
                guard.net.failed += 1;
                guard.net.last_error = ev
                    .params
                    .get("errorText")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
            }
        }
        "Page.fileChooserOpened" => {
            let chooser = watchers
                .lock()
                .expect("watchers poisoned")
                .chooser
                .take();
            if let Some((files, tx)) = chooser {
                if let Some(backend_node_id) = ev.params.get("backendNodeId").and_then(Value::as_i64)
                {
                    let res = ch
                        .send(
                            "DOM.setFileInputFiles",
                            json!({ "files": files, "backendNodeId": backend_node_id }),
                            Some(10_000),
                        )
                        .await
                        .map(|_| ())
                        .map_err(FlowDockError::from);
                    let _ = tx.send(res);
                } else {
                    let _ = tx.send(Err(FlowDockError::chrome(
                        "Missing backendNodeId in Page.fileChooserOpened",
                    )));
                }
            }
        }
        _ => {}
    }
}

fn emit_sent_request(sent_tx: &broadcast::Sender<SentRequest>, done: DetailPartial) {
    let (Some(url), Some(body), Some(extra)) = (done.url, done.body, done.extra) else {
        return;
    };
    let mut headers = done.headers;
    headers.extend(extra);
    let _ = sent_tx.send(SentRequest { url, body, headers });
}
