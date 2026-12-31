use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flowdock_domain::{ControlMode, CookieLike, FlowDockError, LiveInput, TabInfo};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::locate::ChromeInstall;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CefViewMode {
    Osr,
    Window,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CefFrame {
    pub profile_id: String,
    pub width: u32,
    pub height: u32,
    pub jpeg_base64: String,
    pub at: i64,
}

#[derive(Debug, Clone)]
pub enum CefHostNotification {
    Ready { version: String },
    BrowserCreated { profile_id: String, browser_id: i32 },
    BrowserClosed { profile_id: String },
    Navigated { profile_id: String, url: String, title: String },
    Frame(CefFrame),
    ControlModeChanged { profile_id: String, mode: ControlMode, reason: Option<String> },
    Error { profile_id: Option<String>, message: String },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum WireEvent {
    Ready { version: String },
    Pong,
    BrowserCreated { profile_id: String, browser_id: i32 },
    BrowserClosed { profile_id: String },
    Navigated { profile_id: String, url: String, title: String },
    Frame { profile_id: String, width: u32, height: u32, jpeg_base64: String, at: i64 },
    CdpMessage { profile_id: String, payload: String },
    ControlModeChanged { profile_id: String, mode: ControlMode, reason: Option<String> },
    Error { profile_id: Option<String>, message: String },
}

/// Locates the bundled `FlowDockBrowser.app` CEF sidecar executable on macOS.
pub fn locate_cef_browser(override_path: Option<&str>) -> ChromeInstall {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = override_path.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(PathBuf::from(p));
    }
    if let Ok(env_p) = std::env::var("FLOWDOCK_CEF_APP")
        && !env_p.trim().is_empty()
    {
        let p = PathBuf::from(env_p.trim());
        candidates.push(p.join("Contents/MacOS/flowdock-browser"));
        candidates.push(p);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(macos_dir) = exe.parent()
    {
        if let Some(contents) = macos_dir.parent() {
            candidates.push(contents.join("Helpers/FlowDockBrowser.app/Contents/MacOS/flowdock-browser"));
            candidates.push(contents.join("Resources/FlowDockBrowser.app/Contents/MacOS/flowdock-browser"));
        }
        candidates.push(macos_dir.join("flowdock-browser"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("dist/FlowDockBrowser.app/Contents/MacOS/flowdock-browser"));
        candidates.push(cwd.join("crates/flowdock-cef/target/release/flowdock-browser"));
    }
    candidates.push(PathBuf::from(
        "/Applications/FlowDockBrowser.app/Contents/MacOS/flowdock-browser",
    ));

    for cand in candidates {
        if cand.is_file() {
            return ChromeInstall {
                found: true,
                path: Some(cand.to_string_lossy().into_owned()),
                version: Some("CEF 158".into()),
            };
        }
    }

    ChromeInstall {
        found: false,
        path: None,
        version: None,
    }
}

struct CefSharedState {
    frames: HashMap<String, CefFrame>,
    nav: HashMap<String, (String, String)>,
    pending_cdp: HashMap<(String, u64), oneshot::Sender<Result<Value, FlowDockError>>>,
    created_waiters: HashMap<String, oneshot::Sender<Result<(), FlowDockError>>>,
    closed: bool,
}

/// Async Unix-socket client driving the `FlowDockBrowser.app` (`crates/flowdock-cef`) sidecar host.
pub struct CefHostClient {
    write_tx: mpsc::UnboundedSender<String>,
    state: Arc<Mutex<CefSharedState>>,
    events_tx: broadcast::Sender<CefHostNotification>,
    seq: AtomicU64,
    child: Mutex<Option<Child>>,
    socket_path: PathBuf,
}

impl CefHostClient {
    /// Connects to an already-running CEF host IPC socket (used by unit tests and external hosts).
    pub async fn connect(socket_path: PathBuf) -> Result<Arc<Self>, FlowDockError> {
        let stream = UnixStream::connect(&socket_path)
            .await
            .map_err(|e| FlowDockError::chrome(format!("Failed to connect to CEF host socket: {e}")))?;
        Ok(Self::from_stream(stream, socket_path, None))
    }

    /// Spawns `FlowDockBrowser.app`'s `flowdock-browser` executable and connects over a Unix socket.
    pub async fn spawn(
        cef_exe: &Path,
        root_cache_path: &Path,
        socket_path: PathBuf,
    ) -> Result<Arc<Self>, FlowDockError> {
        let _ = std::fs::remove_file(&socket_path);
        if let Some(parent) = socket_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::create_dir_all(root_cache_path);

        let mut cmd = Command::new(cef_exe);
        cmd.arg(format!("--ipc-socket={}", socket_path.display()))
            .arg(format!("--root-cache-path={}", root_cache_path.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let mut child = cmd
            .spawn()
            .map_err(|e| FlowDockError::chrome(format!("Failed to launch CEF host: {e}")))?;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
        let stream = loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(FlowDockError::chrome(format!(
                    "CEF browser host exited early with status {status}"
                )));
            }
            match UnixStream::connect(&socket_path).await {
                Ok(s) => break s,
                Err(_) if tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(80)).await;
                }
                Err(e) => {
                    let _ = child.kill().await;
                    return Err(FlowDockError::chrome(format!(
                        "Timed out connecting to CEF host socket: {e}"
                    )));
                }
            }
        };

        Ok(Self::from_stream(stream, socket_path, Some(child)))
    }

    fn from_stream(stream: UnixStream, socket_path: PathBuf, child: Option<Child>) -> Arc<Self> {
        let (read_half, mut write_half) = stream.into_split();
        let (write_tx, mut write_rx) = mpsc::unbounded_channel::<String>();
        let (events_tx, _) = broadcast::channel::<CefHostNotification>(256);

        let state = Arc::new(Mutex::new(CefSharedState {
            frames: HashMap::new(),
            nav: HashMap::new(),
            pending_cdp: HashMap::new(),
            created_waiters: HashMap::new(),
            closed: false,
        }));

        let client = Arc::new(Self {
            write_tx,
            state: state.clone(),
            events_tx: events_tx.clone(),
            seq: AtomicU64::new(1),
            child: Mutex::new(child),
            socket_path,
        });

        tokio::spawn(async move {
            while let Some(line) = write_rx.recv().await {
                if write_half.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                if write_half.write_all(b"\n").await.is_err() {
                    break;
                }
                if write_half.flush().await.is_err() {
                    break;
                }
            }
        });

        let state_r = state.clone();
        let events_r = events_tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(read_half).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(ev) = serde_json::from_str::<WireEvent>(&line) else {
                    continue;
                };
                match ev {
                    WireEvent::Ready { version } => {
                        let _ = events_r.send(CefHostNotification::Ready { version });
                    }
                    WireEvent::Pong => {}
                    WireEvent::BrowserCreated {
                        profile_id,
                        browser_id,
                    } => {
                        if let Some(tx) = state_r
                            .lock()
                            .unwrap()
                            .created_waiters
                            .remove(&profile_id)
                        {
                            let _ = tx.send(Ok(()));
                        }
                        let _ = events_r.send(CefHostNotification::BrowserCreated {
                            profile_id,
                            browser_id,
                        });
                    }
                    WireEvent::BrowserClosed { profile_id } => {
                        {
                            let mut st = state_r.lock().unwrap();
                            st.frames.remove(&profile_id);
                            st.nav.remove(&profile_id);
                            if let Some(tx) = st.created_waiters.remove(&profile_id) {
                                let _ = tx.send(Err(FlowDockError::chrome(
                                    "CEF browser closed during startup",
                                )));
                            }
                        }
                        let _ = events_r.send(CefHostNotification::BrowserClosed { profile_id });
                    }
                    WireEvent::Navigated {
                        profile_id,
                        url,
                        title,
                    } => {
                        state_r
                            .lock()
                            .unwrap()
                            .nav
                            .insert(profile_id.clone(), (url.clone(), title.clone()));
                        let _ = events_r.send(CefHostNotification::Navigated {
                            profile_id,
                            url,
                            title,
                        });
                    }
                    WireEvent::Frame {
                        profile_id,
                        width,
                        height,
                        jpeg_base64,
                        at,
                    } => {
                        let frame = CefFrame {
                            profile_id: profile_id.clone(),
                            width,
                            height,
                            jpeg_base64,
                            at,
                        };
                        state_r
                            .lock()
                            .unwrap()
                            .frames
                            .insert(profile_id, frame.clone());
                        let _ = events_r.send(CefHostNotification::Frame(frame));
                    }
                    WireEvent::CdpMessage {
                        profile_id,
                        payload,
                    } => {
                        if let Ok(val) = serde_json::from_str::<Value>(&payload)
                            && let Some(id) = val.get("id").and_then(Value::as_u64)
                            && let Some(tx) = state_r
                                .lock()
                                .unwrap()
                                .pending_cdp
                                .remove(&(profile_id, id))
                        {
                            if let Some(err) = val.get("error") {
                                let msg = err
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("CEF CDP error");
                                let _ = tx.send(Err(FlowDockError::chrome(msg)));
                            } else {
                                let _ = tx.send(Ok(val
                                    .get("result")
                                    .cloned()
                                    .unwrap_or_else(|| json!({}))));
                            }
                        }
                    }
                    WireEvent::ControlModeChanged {
                        profile_id,
                        mode,
                        reason,
                    } => {
                        let _ = events_r.send(CefHostNotification::ControlModeChanged {
                            profile_id,
                            mode,
                            reason,
                        });
                    }
                    WireEvent::Error {
                        profile_id,
                        message,
                    } => {
                        if let Some(pid) = &profile_id
                            && let Some(tx) = state_r.lock().unwrap().created_waiters.remove(pid)
                        {
                            let _ = tx.send(Err(FlowDockError::chrome(message.clone())));
                        }
                        let _ = events_r.send(CefHostNotification::Error {
                            profile_id,
                            message,
                        });
                    }
                }
            }

            let mut st = state_r.lock().unwrap();
            st.closed = true;
            for (_, tx) in st.pending_cdp.drain() {
                let _ = tx.send(Err(FlowDockError::chrome("CEF host disconnected")));
            }
            for (_, tx) in st.created_waiters.drain() {
                let _ = tx.send(Err(FlowDockError::chrome("CEF host disconnected")));
            }
        });

        client
    }

    pub fn is_closed(&self) -> bool {
        self.state.lock().unwrap().closed
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CefHostNotification> {
        self.events_tx.subscribe()
    }

    fn send_cmd(&self, cmd: Value) -> Result<(), FlowDockError> {
        if self.is_closed() {
            return Err(FlowDockError::chrome("CEF browser host is closed"));
        }
        let encoded = serde_json::to_string(&cmd)
            .map_err(|e| FlowDockError::internal(format!("Failed to encode CEF command: {e}")))?;
        self.write_tx
            .send(encoded)
            .map_err(|_| FlowDockError::chrome("CEF host channel closed"))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_browser(
        &self,
        profile_id: &str,
        url: &str,
        width: u32,
        height: u32,
        mode: CefViewMode,
        cache_path: &Path,
        proxy_server: Option<&str>,
        accept_language: Option<&str>,
    ) -> Result<(), FlowDockError> {
        let (tx, rx) = oneshot::channel();
        self.state
            .lock()
            .unwrap()
            .created_waiters
            .insert(profile_id.to_string(), tx);

        self.send_cmd(json!({
            "cmd": "create_browser",
            "profile_id": profile_id,
            "url": url,
            "width": width,
            "height": height,
            "mode": mode,
            "cache_path": cache_path.to_string_lossy(),
            "proxy_server": proxy_server,
            "accept_language": accept_language,
        }))?;

        tokio::time::timeout(Duration::from_secs(15), rx)
            .await
            .map_err(|_| FlowDockError::chrome("Timed out waiting for CEF browser creation"))?
            .map_err(|_| FlowDockError::chrome("CEF browser creation waiter dropped"))?
    }

    pub fn close_browser(&self, profile_id: &str) -> Result<(), FlowDockError> {
        self.send_cmd(json!({
            "cmd": "close_browser",
            "profile_id": profile_id,
        }))
    }

    pub fn navigate(&self, profile_id: &str, url: &str) -> Result<(), FlowDockError> {
        self.send_cmd(json!({
            "cmd": "navigate",
            "profile_id": profile_id,
            "url": url,
        }))
    }

    pub fn send_input(&self, profile_id: &str, input: &LiveInput) -> Result<(), FlowDockError> {
        self.send_cmd(json!({
            "cmd": "send_input",
            "profile_id": profile_id,
            "input": input,
        }))
    }

    pub fn set_control_mode(
        &self,
        profile_id: &str,
        mode: ControlMode,
        reason: Option<&str>,
    ) -> Result<(), FlowDockError> {
        self.send_cmd(json!({
            "cmd": "set_control_mode",
            "profile_id": profile_id,
            "mode": mode,
            "reason": reason,
        }))
    }

    pub fn focus(&self, profile_id: &str) -> Result<(), FlowDockError> {
        self.send_cmd(json!({
            "cmd": "focus",
            "profile_id": profile_id,
        }))
    }

    pub fn latest_frame(&self, profile_id: &str) -> Option<CefFrame> {
        self.state.lock().unwrap().frames.get(profile_id).cloned()
    }

    pub async fn capture_frame(&self, profile_id: &str, quality: u8) -> Option<CefFrame> {
        if let Some(frame) = self.latest_frame(profile_id) {
            let now = chrono::Utc::now().timestamp_millis();
            if now - frame.at < 800 {
                return Some(frame);
            }
        }
        let _ = self.send_cmd(json!({
            "cmd": "capture_frame",
            "profile_id": profile_id,
            "quality": quality,
        }));
        tokio::time::sleep(Duration::from_millis(120)).await;
        self.latest_frame(profile_id)
    }

    pub fn tabs(&self, profile_id: &str) -> Vec<TabInfo> {
        let st = self.state.lock().unwrap();
        let (url, title) = st
            .nav
            .get(profile_id)
            .cloned()
            .unwrap_or_else(|| ("https://flow.google.com/".into(), "FlowDock CEF".into()));
        vec![TabInfo {
            id: format!("cef-{profile_id}"),
            title: if title.is_empty() {
                crate::session::title_from_url(&url)
            } else {
                title
            },
            url,
            active: true,
        }]
    }

    pub async fn cdp_send(
        &self,
        profile_id: &str,
        method: &str,
        params: Value,
        timeout_ms: u64,
    ) -> Result<Value, FlowDockError> {
        let id = self.seq.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.state
            .lock()
            .unwrap()
            .pending_cdp
            .insert((profile_id.to_string(), id), tx);

        let payload = json!({
            "id": id,
            "method": method,
            "params": params,
        })
        .to_string();

        self.send_cmd(json!({
            "cmd": "cdp_send",
            "profile_id": profile_id,
            "payload": payload,
        }))?;

        tokio::time::timeout(Duration::from_millis(timeout_ms), rx)
            .await
            .map_err(|_| FlowDockError::chrome(format!("CEF CDP {method} timed out")))?
            .map_err(|_| FlowDockError::chrome("CEF CDP response channel dropped"))?
    }

    pub async fn cookie_names(&self, profile_id: &str) -> Result<Vec<CookieLike>, FlowDockError> {
        let r = self
            .cdp_send(profile_id, "Storage.getCookies", json!({}), 8_000)
            .await?;
        let list = r
            .get("cookies")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        Some(CookieLike {
                            name: c.get("name")?.as_str()?.to_string(),
                            domain: c.get("domain")?.as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(list)
    }

    pub async fn shutdown(&self) {
        let _ = self.send_cmd(json!({ "cmd": "shutdown" }));
        let child = self.child.lock().unwrap().take();
        if let Some(mut c) = child {
            let _ = tokio::time::timeout(Duration::from_secs(3), c.wait()).await;
            let _ = c.kill().await;
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    #[tokio::test]
    async fn cef_host_client_roundtrips_create_cdp_frame_and_control_mode() {
        let short_id = &uuid::Uuid::new_v4().simple().to_string()[..8];
        let sock = PathBuf::from(format!("/tmp/fd-cef-t-{short_id}.sock"));
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (r, mut w) = stream.into_split();
            let mut lines = BufReader::new(r).lines();
            w.write_all(b"{\"event\":\"ready\",\"version\":\"0.1.0\"}\n")
                .await
                .unwrap();

            while let Ok(Some(line)) = lines.next_line().await {
                let v: Value = serde_json::from_str(&line).unwrap();
                match v.get("cmd").and_then(Value::as_str).unwrap_or("") {
                    "create_browser" => {
                        let pid = v["profile_id"].as_str().unwrap();
                        let reply = json!({
                            "event": "browser_created",
                            "profile_id": pid,
                            "browser_id": 7
                        });
                        w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
                        let frame = json!({
                            "event": "frame",
                            "profile_id": pid,
                            "width": 640,
                            "height": 360,
                            "jpeg_base64": "AQID",
                            "at": chrono::Utc::now().timestamp_millis()
                        });
                        w.write_all(format!("{frame}\n").as_bytes()).await.unwrap();
                    }
                    "cdp_send" => {
                        let pid = v["profile_id"].as_str().unwrap();
                        let inner: Value = serde_json::from_str(v["payload"].as_str().unwrap()).unwrap();
                        let id = inner["id"].as_u64().unwrap();
                        let payload = json!({
                            "id": id,
                            "result": {
                                "cookies": [
                                    { "name": "__Secure-1PSID", "domain": ".google.com" }
                                ]
                            }
                        })
                        .to_string();
                        let reply = json!({
                            "event": "cdp_message",
                            "profile_id": pid,
                            "payload": payload
                        });
                        w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
                    }
                    "set_control_mode" => {
                        let reply = json!({
                            "event": "control_mode_changed",
                            "profile_id": v["profile_id"],
                            "mode": v["mode"],
                            "reason": v["reason"]
                        });
                        w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
                    }
                    "shutdown" => break,
                    _ => {}
                }
            }
        });

        let client = CefHostClient::connect(sock.clone()).await.unwrap();
        let mut rx = client.subscribe();
        client
            .create_browser(
                "p1",
                "https://flow.google.com/",
                1280,
                840,
                CefViewMode::Osr,
                Path::new("/tmp/p1"),
                None,
                None,
            )
            .await
            .unwrap();

        let frame = client.capture_frame("p1", 75).await.expect("frame");
        assert_eq!(frame.jpeg_base64, "AQID");

        let cookies = client.cookie_names("p1").await.unwrap();
        assert_eq!(cookies.len(), 1);
        assert_eq!(cookies[0].name, "__Secure-1PSID");

        client
            .set_control_mode("p1", ControlMode::HumanTakeover, Some("Manual review"))
            .unwrap();
        let mut saw_mode = false;
        for _ in 0..8 {
            if let Ok(Ok(CefHostNotification::ControlModeChanged { mode, .. })) =
                tokio::time::timeout(Duration::from_secs(1), rx.recv()).await
                && mode == ControlMode::HumanTakeover
            {
                saw_mode = true;
                break;
            }
        }
        assert!(saw_mode);

        client.shutdown().await;
        let _ = server.await;
    }
}
