use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flowdock_domain::{
    to_viewport, CookieLike, FlowDockError, LiveButton, LiveInput, MouseAction, TabInfo,
};
use serde_json::{json, Value};
use tokio::io::AsyncReadExt;
use tokio::sync::{broadcast, watch};

use crate::cdp_pipe::{spawn_with_cdp_pipe, CdpError, CdpEvent, CdpPipe, DEFAULT_TIMEOUT_MS};
use crate::layout::Rect;
use crate::plain::ChromeExit;
use crate::tab::{modifiers, TabChannel};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Emulation {
    pub timezone_id: String,
}

#[derive(Debug, Clone)]
pub struct ChromeSessionOptions {
    pub chrome_path: PathBuf,
    pub args: Vec<String>,
    pub start_timeout_ms: u64,
    pub emulation: Option<Emulation>,
    pub initial_url: Option<String>,
    pub env: Option<HashMap<String, String>>,
}

impl Default for ChromeSessionOptions {
    fn default() -> Self {
        Self {
            chrome_path: PathBuf::new(),
            args: Vec::new(),
            start_timeout_ms: 30_000,
            emulation: None,
            initial_url: None,
            env: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedFrame {
    pub tab_id: String,
    /// Base64-encoded JPEG image.
    pub data: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChooserRequest {
    pub tab_id: String,
    pub backend_node_id: i64,
    pub multiple: bool,
}

#[derive(Debug, Clone)]
struct TargetInfo {
    target_id: String,
    target_type: String,
    title: String,
    url: String,
}

impl TargetInfo {
    fn from_value(v: &Value) -> Option<Self> {
        Some(Self {
            target_id: v.get("targetId")?.as_str()?.to_string(),
            target_type: v.get("type")?.as_str()?.to_string(),
            title: v
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            url: v
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        })
    }

    fn is_tab(&self) -> bool {
        self.target_type == "page"
            && !self.url.starts_with("devtools:")
            && !self.url.starts_with("chrome-extension:")
            && !self.url.starts_with("chrome-untrusted:")
    }
}

fn is_emulated_target_type(t: &str) -> bool {
    matches!(
        t,
        "page" | "iframe" | "worker" | "shared_worker" | "service_worker"
    )
}

fn auto_attach_params() -> Value {
    json!({
        "autoAttach": true,
        "waitForDebuggerOnStart": true,
        "flatten": true,
    })
}

pub fn title_from_url(url: &str) -> String {
    if url.starts_with("chrome://newtab") {
        return "New Tab".to_string();
    }
    if let Some(after) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    {
        let host = after.split('/').next().unwrap_or(after);
        if !host.is_empty() {
            return host.to_string();
        }
    }
    url.to_string()
}

fn live_key_spec(key: &str) -> Option<(&'static str, i32, &'static str)> {
    Some(match key {
        "Enter" => ("Enter", 13, "\r"),
        "Backspace" => ("Backspace", 8, ""),
        "Delete" => ("Delete", 46, ""),
        "Tab" => ("Tab", 9, ""),
        "Escape" => ("Escape", 27, ""),
        "ArrowUp" => ("ArrowUp", 38, ""),
        "ArrowDown" => ("ArrowDown", 40, ""),
        "ArrowLeft" => ("ArrowLeft", 37, ""),
        "ArrowRight" => ("ArrowRight", 39, ""),
        "Home" => ("Home", 36, ""),
        "End" => ("End", 35, ""),
        "PageUp" => ("PageUp", 33, ""),
        "PageDown" => ("PageDown", 34, ""),
        "a" => ("KeyA", 65, ""),
        "c" => ("KeyC", 67, ""),
        "x" => ("KeyX", 88, ""),
        "v" => ("KeyV", 86, ""),
        "z" => ("KeyZ", 90, ""),
        "y" => ("KeyY", 89, ""),
        _ => return None,
    })
}

fn edit_command(key: &str, mods: u8) -> Option<&'static str> {
    if (mods & (modifiers::CTRL | modifiers::META)) == 0 {
        return None;
    }
    let shift = (mods & modifiers::SHIFT) != 0;
    match key {
        "a" => Some("selectAll"),
        "c" => Some("copy"),
        "x" => Some("cut"),
        "z" => Some(if shift { "redo" } else { "undo" }),
        "y" => Some("redo"),
        _ => None,
    }
}

struct SessionInner {
    tabs: HashMap<String, TargetInfo>,
    order: Vec<String>,
    active_id: Option<String>,
    sessions: HashMap<String, String>,
    worlds: HashMap<String, i64>,
    emulation: Option<Emulation>,
    attached_sessions: HashMap<String, String>,
    emulated_tabs: HashSet<String>,
    emulation_errors: HashMap<String, String>,
    viewports: HashMap<String, (f64, f64)>,
    choosers: HashMap<String, String>,
    tab_closed_flags: HashMap<String, Arc<AtomicBool>>,
    reapply_pending: bool,
}

impl SessionInner {
    fn new(emulation: Option<Emulation>) -> Self {
        Self {
            tabs: HashMap::new(),
            order: Vec::new(),
            active_id: None,
            sessions: HashMap::new(),
            worlds: HashMap::new(),
            emulation,
            attached_sessions: HashMap::new(),
            emulated_tabs: HashSet::new(),
            emulation_errors: HashMap::new(),
            viewports: HashMap::new(),
            choosers: HashMap::new(),
            tab_closed_flags: HashMap::new(),
            reapply_pending: false,
        }
    }

    fn upsert(&mut self, info: TargetInfo) {
        if !self.tabs.contains_key(&info.target_id) {
            self.order.push(info.target_id.clone());
        }
        self.tabs.insert(info.target_id.clone(), info);
    }

    fn drop_tab(&mut self, id: &str) {
        self.tabs.remove(id);
        self.viewports.remove(id);
        self.choosers.retain(|_, tid| tid != id);
        self.emulated_tabs.remove(id);
        self.emulation_errors.remove(id);
        self.order.retain(|x| x != id);
        self.sessions.remove(id);
        self.worlds.remove(id);
        if let Some(flag) = self.tab_closed_flags.remove(id) {
            flag.store(true, Ordering::SeqCst);
        }
        if self.active_id.as_deref() == Some(id) {
            self.active_id = self.order.last().cloned();
        }
    }
}

/// One running Chrome instance controlled over POSIX FD 3/4 `--remote-debugging-pipe`.
///
/// Light-touch CDP:
/// - NEVER calls `Runtime.enable`.
/// - Uses `Target.setAutoAttach(waitForDebuggerOnStart: true)` + `Emulation.setTimezoneOverride`
///   for pages/iframes/workers, re-applying across tab lifecycle changes.
/// - Uses isolated worlds (`Page.createIsolatedWorld`) for DOM inspection.
pub struct ChromeSession {
    opts: ChromeSessionOptions,
    pid: Option<u32>,
    cdp: Option<CdpPipe>,
    inner: Arc<Mutex<SessionInner>>,
    stop_requested: Arc<AtomicBool>,
    stderr_tail: Arc<Mutex<String>>,
    reapplies: Arc<AtomicUsize>,
    emulation_misses: Arc<AtomicUsize>,
    exit_rx: Option<watch::Receiver<Option<ChromeExit>>>,
    kill_tx: Option<tokio::sync::oneshot::Sender<()>>,
    tabs_tx: broadcast::Sender<Vec<TabInfo>>,
    chooser_tx: broadcast::Sender<FileChooserRequest>,
}

impl ChromeSession {
    pub fn new(opts: ChromeSessionOptions) -> Self {
        let em = opts
            .emulation
            .clone()
            .filter(|e| !e.timezone_id.trim().is_empty());
        let (tabs_tx, _) = broadcast::channel(64);
        let (chooser_tx, _) = broadcast::channel(32);
        Self {
            opts,
            pid: None,
            cdp: None,
            inner: Arc::new(Mutex::new(SessionInner::new(em))),
            stop_requested: Arc::new(AtomicBool::new(false)),
            stderr_tail: Arc::new(Mutex::new(String::new())),
            reapplies: Arc::new(AtomicUsize::new(0)),
            emulation_misses: Arc::new(AtomicUsize::new(0)),
            exit_rx: None,
            kill_tx: None,
            tabs_tx,
            chooser_tx,
        }
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn has_exited(&self) -> bool {
        self.exit_rx
            .as_ref()
            .is_some_and(|rx| rx.borrow().is_some())
    }

    pub fn diagnostics(&self) -> String {
        self.stderr_tail
            .lock()
            .expect("stderr mutex poisoned")
            .clone()
    }

    pub fn reapply_count(&self) -> usize {
        self.reapplies.load(Ordering::Relaxed)
    }

    pub fn emulation_miss_count(&self) -> usize {
        self.emulation_misses.load(Ordering::Relaxed)
    }

    pub fn subscribe_tabs(&self) -> broadcast::Receiver<Vec<TabInfo>> {
        self.tabs_tx.subscribe()
    }

    pub fn subscribe_file_chooser(&self) -> broadcast::Receiver<FileChooserRequest> {
        self.chooser_tx.subscribe()
    }

    pub fn exit_receiver(&self) -> Option<watch::Receiver<Option<ChromeExit>>> {
        self.exit_rx.clone()
    }

    pub fn cdp_pipe(&self) -> Option<CdpPipe> {
        self.cdp.clone()
    }

    pub async fn start(&mut self) -> Result<(), FlowDockError> {
        let (mut child, cdp) = spawn_with_cdp_pipe(
            &self.opts.chrome_path,
            &self.opts.args,
            self.opts.env.as_ref(),
            DEFAULT_TIMEOUT_MS,
        )?;
        self.pid = child.id();
        self.cdp = Some(cdp.clone());

        if let Some(mut stderr) = child.stderr.take() {
            let tail = self.stderr_tail.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                loop {
                    match stderr.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let s = String::from_utf8_lossy(&buf[..n]);
                            let mut guard = tail.lock().expect("stderr mutex poisoned");
                            guard.push_str(&s);
                            if guard.len() > 4000 {
                                let start = guard.len() - 4000;
                                let split = guard.ceil_char_boundary(start);
                                guard.drain(..split);
                            }
                        }
                    }
                }
            });
        }

        let (exit_tx, mut exit_rx) = watch::channel::<Option<ChromeExit>>(None);
        let (kill_tx, mut kill_rx) = tokio::sync::oneshot::channel::<()>();
        let stop_flag = self.stop_requested.clone();
        let cdp_for_exit = cdp.clone();
        let inner_for_exit = self.inner.clone();

        tokio::spawn(async move {
            let status = tokio::select! {
                res = child.wait() => res.ok(),
                _ = &mut kill_rx => {
                    let _ = child.kill().await;
                    child.wait().await.ok()
                }
            };
            #[cfg(unix)]
            let signal = {
                use std::os::unix::process::ExitStatusExt;
                status.and_then(|s| s.signal())
            };
            #[cfg(not(unix))]
            let signal = None;
            let exit = ChromeExit {
                code: status.and_then(|s| s.code()),
                signal,
                requested: stop_flag.load(Ordering::SeqCst),
            };
            cdp_for_exit.dispose(CdpError::new("Chrome exited"));
            {
                let mut guard = inner_for_exit.lock().expect("session inner poisoned");
                for (_, flag) in guard.tab_closed_flags.drain() {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            let _ = exit_tx.send(Some(exit));
        });

        self.exit_rx = Some(exit_rx.clone());
        self.kill_tx = Some(kill_tx);

        // Start background CDP event handler before enabling Target discovery/auto-attach.
        self.spawn_event_loop(cdp.clone());

        let timeout = self.opts.start_timeout_ms;
        let has_emulation = self
            .inner
            .lock()
            .expect("session inner poisoned")
            .emulation
            .is_some();

        let startup = async {
            cdp.send("Browser.getVersion", json!({}), None, Some(timeout))
                .await?;
            if has_emulation {
                cdp.send("Target.setAutoAttach", auto_attach_params(), None, Some(timeout))
                    .await?;
            }
            cdp.send(
                "Target.setDiscoverTargets",
                json!({ "discover": true }),
                None,
                Some(timeout),
            )
            .await?;

            let targets = cdp
                .send("Target.getTargets", json!({}), None, Some(timeout))
                .await?;
            if let Some(arr) = targets.get("targetInfos").and_then(Value::as_array) {
                let mut guard = self.inner.lock().expect("session inner poisoned");
                for v in arr {
                    if let Some(info) = TargetInfo::from_value(v) {
                        if info.is_tab() {
                            guard.upsert(info);
                        }
                    }
                }
                guard.active_id = guard.order.first().cloned();
            }

            if has_emulation {
                self.emulate_existing_tabs().await?;
            }
            if let Some(url) = self.opts.initial_url.clone() {
                self.open_initial(&url).await?;
            }
            Ok::<(), FlowDockError>(())
        };

        let result = tokio::select! {
            r = startup => r,
            _ = exit_rx.changed() => {
                let e = exit_rx.borrow().clone();
                Err(FlowDockError::chrome(format!(
                    "Chrome exited immediately on launch (code={:?}, signal={:?})",
                    e.as_ref().and_then(|x| x.code),
                    e.as_ref().and_then(|x| x.signal),
                )))
            }
        };

        if let Err(err) = result {
            if let Some(tx) = self.kill_tx.take() {
                let _ = tx.send(());
            }
            return Err(err);
        }

        self.emit_tabs();
        Ok(())
    }

    fn spawn_event_loop(&self, cdp: CdpPipe) {
        let mut rx = cdp.subscribe();
        let inner = self.inner.clone();
        let tabs_tx = self.tabs_tx.clone();
        let chooser_tx = self.chooser_tx.clone();
        let reapplies = self.reapplies.clone();
        let emulation_misses = self.emulation_misses.clone();

        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        handle_session_event(
                            &cdp,
                            &inner,
                            &tabs_tx,
                            &chooser_tx,
                            &reapplies,
                            &emulation_misses,
                            ev,
                        );
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    async fn emulate_existing_tabs(&self) -> Result<(), FlowDockError> {
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        let order: Vec<String> = {
            let guard = self.inner.lock().expect("session inner poisoned");
            guard.order.clone()
        };

        for id in &order {
            let already = self
                .inner
                .lock()
                .expect("session inner poisoned")
                .emulated_tabs
                .contains(id);
            if already {
                continue;
            }
            let Ok(session_id) = self.attach(id).await else {
                continue;
            };
            if let Some(err) = apply_emulation(cdp, &self.inner, &session_id).await {
                self.inner
                    .lock()
                    .expect("session inner poisoned")
                    .emulation_errors
                    .insert(id.clone(), err);
            } else {
                self.inner
                    .lock()
                    .expect("session inner poisoned")
                    .emulated_tabs
                    .insert(id.clone());
            }
        }

        let failed = self
            .inner
            .lock()
            .expect("session inner poisoned")
            .emulation_errors
            .values()
            .next()
            .cloned();
        if let Some(err) = failed {
            return Err(FlowDockError::chrome(format!(
                "Chrome rejected timezone override ({err}) — aborted to prevent leaking host clock"
            )));
        }

        // Reload restored http(s) tabs so their scripts restart with the applied timezone.
        let reload_ids: Vec<String> = {
            let guard = self.inner.lock().expect("session inner poisoned");
            guard
                .order
                .iter()
                .filter(|id| {
                    guard
                        .tabs
                        .get(*id)
                        .is_some_and(|t| t.url.starts_with("http://") || t.url.starts_with("https://"))
                })
                .cloned()
                .collect()
        };
        for id in reload_ids {
            if let Ok(session_id) = self.attach(&id).await {
                let _ = cdp
                    .send("Page.reload", json!({}), Some(&session_id), Some(8_000))
                    .await;
            }
        }
        Ok(())
    }

    async fn open_initial(&self, url: &str) -> Result<(), FlowDockError> {
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        let first = {
            let guard = self.inner.lock().expect("session inner poisoned");
            guard
                .order
                .iter()
                .find(|id| guard.tabs.get(*id).is_some_and(|t| t.url == "about:blank"))
                .or_else(|| guard.order.first())
                .cloned()
        };
        match first {
            None => {
                let r = cdp
                    .send("Target.createTarget", json!({ "url": url }), None, None)
                    .await?;
                if let Some(tid) = r.get("targetId").and_then(Value::as_str) {
                    self.inner.lock().expect("session inner poisoned").active_id =
                        Some(tid.to_string());
                }
            }
            Some(tid) => {
                let sid = self.attach(&tid).await?;
                cdp.send("Page.navigate", json!({ "url": url }), Some(&sid), None)
                    .await?;
                self.inner.lock().expect("session inner poisoned").active_id = Some(tid);
            }
        }
        Ok(())
    }

    /// Updates the timezone override on all live attached sessions.
    pub async fn set_emulation(&self, next: Emulation) -> usize {
        let Some(cdp) = self.cdp.as_ref() else {
            return 0;
        };
        let targets: Vec<String> = {
            let mut guard = self.inner.lock().expect("session inner poisoned");
            if guard.emulation.is_none() {
                return 0;
            }
            guard.emulation = Some(next);
            guard
                .attached_sessions
                .iter()
                .filter(|(_, ty)| is_emulated_target_type(ty))
                .map(|(sid, _)| sid.clone())
                .collect()
        };
        let mut ok = 0;
        for sid in targets {
            if apply_emulation(cdp, &self.inner, &sid).await.is_none() {
                ok += 1;
            }
        }
        ok
    }

    pub fn list_tabs(&self) -> Vec<TabInfo> {
        let guard = self.inner.lock().expect("session inner poisoned");
        snapshot_tabs(&guard)
    }

    fn emit_tabs(&self) {
        let tabs = self.list_tabs();
        let _ = self.tabs_tx.send(tabs);
    }

    /// Evaluates JS in the given tab's isolated world (`Page.createIsolatedWorld`, no `Runtime.enable`).
    pub async fn evaluate_isolated(
        &self,
        target_id: &str,
        expression: &str,
    ) -> Result<Value, FlowDockError> {
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        let session_id = self.attach(target_id).await?;
        for attempt in 0..2 {
            let ctx = {
                let cached = self
                    .inner
                    .lock()
                    .expect("session inner poisoned")
                    .worlds
                    .get(target_id)
                    .copied();
                match cached {
                    Some(c) => c,
                    None => {
                        let r = cdp
                            .send(
                                "Page.createIsolatedWorld",
                                json!({
                                    "frameId": target_id,
                                    "worldName": "fs-observer",
                                    "grantUniveralAccess": false,
                                }),
                                Some(&session_id),
                                Some(4_000),
                            )
                            .await?;
                        let id = r
                            .get("executionContextId")
                            .and_then(Value::as_i64)
                            .ok_or_else(|| {
                                FlowDockError::chrome("Missing executionContextId")
                            })?;
                        self.inner
                            .lock()
                            .expect("session inner poisoned")
                            .worlds
                            .insert(target_id.to_string(), id);
                        id
                    }
                }
            };

            match cdp
                .send(
                    "Runtime.evaluate",
                    json!({
                        "expression": expression,
                        "contextId": ctx,
                        "returnByValue": true,
                        "awaitPromise": true,
                        "silent": true,
                    }),
                    Some(&session_id),
                    Some(8_000),
                )
                .await
            {
                Ok(r) => {
                    return Ok(r
                        .get("result")
                        .and_then(|res| res.get("value"))
                        .cloned()
                        .unwrap_or(Value::Null));
                }
                Err(e) => {
                    self.inner
                        .lock()
                        .expect("session inner poisoned")
                        .worlds
                        .remove(target_id);
                    if attempt == 0 {
                        continue;
                    }
                    return Err(e.into());
                }
            }
        }
        Ok(Value::Null)
    }

    pub async fn debug_evaluate(&self, expression: &str) -> Result<Value, FlowDockError> {
        let tid = {
            let guard = self.inner.lock().expect("session inner poisoned");
            guard.active_id.clone().or_else(|| guard.order.first().cloned())
        };
        match tid {
            Some(id) => self.evaluate_isolated(&id, expression).await,
            None => Ok(Value::Null),
        }
    }

    pub async fn refresh_active(&self) {
        let order = {
            let mut guard = self.inner.lock().expect("session inner poisoned");
            if guard.order.len() <= 1 {
                let only = guard.order.first().cloned();
                if only != guard.active_id {
                    guard.active_id = only;
                    drop(guard);
                    self.emit_tabs();
                }
                return;
            }
            guard.order.clone()
        };

        let mut visible = Vec::new();
        for id in order {
            if let Ok(Value::String(s)) = self
                .evaluate_isolated(&id, "document.visibilityState")
                .await
            {
                if s == "visible" {
                    visible.push(id);
                }
            }
        }
        if !visible.is_empty() {
            let mut changed = false;
            {
                let mut guard = self.inner.lock().expect("session inner poisoned");
                if guard
                    .active_id
                    .as_ref()
                    .is_none_or(|a| !visible.contains(a))
                {
                    guard.active_id = visible.first().cloned();
                    changed = true;
                }
            }
            if changed {
                self.emit_tabs();
            }
        }
    }

    /// Captures a JPEG screenshot of the active tab via `Page.captureScreenshot`.
    pub async fn capture(
        &self,
        max_width: u32,
        quality: u8,
    ) -> Result<Option<CapturedFrame>, FlowDockError> {
        let Some(cdp) = self.cdp.as_ref() else {
            return Ok(None);
        };
        let tab_id = {
            let guard = self.inner.lock().expect("session inner poisoned");
            guard.active_id.clone().or_else(|| guard.order.first().cloned())
        };
        let Some(tab_id) = tab_id else {
            return Ok(None);
        };
        let session_id = self.attach(&tab_id).await?;
        let metrics = cdp
            .send(
                "Page.getLayoutMetrics",
                json!({}),
                Some(&session_id),
                Some(8_000),
            )
            .await?;
        let Some(vv) = metrics.get("cssVisualViewport") else {
            return Ok(None);
        };
        let cw = vv.get("clientWidth").and_then(Value::as_f64).unwrap_or(0.0);
        let ch = vv.get("clientHeight").and_then(Value::as_f64).unwrap_or(0.0);
        if cw < 1.0 || ch < 1.0 {
            return Ok(None);
        }
        let page_x = vv.get("pageX").and_then(Value::as_f64).unwrap_or(0.0);
        let page_y = vv.get("pageY").and_then(Value::as_f64).unwrap_or(0.0);
        let scale = (max_width as f64 / cw).min(1.0);
        self.inner
            .lock()
            .expect("session inner poisoned")
            .viewports
            .insert(tab_id.clone(), (cw, ch));

        let shot = cdp
            .send(
                "Page.captureScreenshot",
                json!({
                    "format": "jpeg",
                    "quality": quality,
                    "optimizeForSpeed": true,
                    "captureBeyondViewport": false,
                    "fromSurface": true,
                    "clip": {
                        "x": page_x,
                        "y": page_y,
                        "width": cw,
                        "height": ch,
                        "scale": scale,
                    }
                }),
                Some(&session_id),
                Some(8_000),
            )
            .await?;
        let data = shot
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| FlowDockError::chrome("Missing screenshot data from Chrome"))?
            .to_string();

        Ok(Some(CapturedFrame {
            tab_id,
            data,
            width: (cw * scale).round() as u32,
            height: (ch * scale).round() as u32,
        }))
    }

    /// Forwards a `LiveInput` event into Chrome via the CDP `Input` domain.
    pub async fn input(&self, ev: &LiveInput) -> Result<(), FlowDockError> {
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        let tab_id = match ev {
            LiveInput::Mouse { tab_id, .. }
            | LiveInput::Wheel { tab_id, .. }
            | LiveInput::Key { tab_id, .. }
            | LiveInput::Text { tab_id, .. } => tab_id,
        };
        if !self
            .inner
            .lock()
            .expect("session inner poisoned")
            .tabs
            .contains_key(tab_id)
        {
            return Err(FlowDockError::not_found("Tab is closed"));
        }
        let session_id = self.attach(tab_id).await?;

        match ev {
            LiveInput::Text { text, .. } => {
                cdp.send(
                    "Input.insertText",
                    json!({ "text": text }),
                    Some(&session_id),
                    Some(5_000),
                )
                .await?;
                Ok(())
            }
            LiveInput::Key { key, modifiers: mods, .. } => {
                let (code, vk, typed) = live_key_spec(key)
                    .ok_or_else(|| FlowDockError::validation(format!("Unsupported live key: {key}")))?;
                let cmd = edit_command(key, *mods);
                let text = if !typed.is_empty()
                    && (*mods & (modifiers::CTRL | modifiers::META | modifiers::ALT)) == 0
                {
                    typed
                } else {
                    ""
                };
                let key_str = if key.len() == 1 && (*mods & modifiers::SHIFT) != 0 {
                    key.to_ascii_uppercase()
                } else {
                    key.clone()
                };
                let mut down = json!({
                    "type": if text.is_empty() { "rawKeyDown" } else { "keyDown" },
                    "key": key_str,
                    "code": code,
                    "windowsVirtualKeyCode": vk,
                    "nativeVirtualKeyCode": vk,
                    "modifiers": mods,
                });
                if !text.is_empty() {
                    down["text"] = Value::String(text.to_string());
                    down["unmodifiedText"] = Value::String(text.to_string());
                }
                if let Some(c) = cmd {
                    down["commands"] = json!([c]);
                }
                cdp.send("Input.dispatchKeyEvent", down, Some(&session_id), Some(5_000))
                    .await?;
                cdp.send(
                    "Input.dispatchKeyEvent",
                    json!({
                        "type": "keyUp",
                        "key": key_str,
                        "code": code,
                        "windowsVirtualKeyCode": vk,
                        "nativeVirtualKeyCode": vk,
                        "modifiers": mods,
                    }),
                    Some(&session_id),
                    Some(5_000),
                )
                .await?;
                Ok(())
            }
            LiveInput::Wheel {
                x,
                y,
                dx,
                dy,
                modifiers: mods,
                ..
            } => {
                let (vw, vh) = self.viewport_of(tab_id, &session_id).await?;
                let (px, py) = to_viewport(*x, *y, vw, vh);
                cdp.send(
                    "Input.dispatchMouseEvent",
                    json!({
                        "type": "mouseWheel",
                        "x": px,
                        "y": py,
                        "deltaX": dx.clamp(-2000.0, 2000.0),
                        "deltaY": dy.clamp(-2000.0, 2000.0),
                        "modifiers": mods,
                    }),
                    Some(&session_id),
                    Some(5_000),
                )
                .await?;
                Ok(())
            }
            LiveInput::Mouse {
                action,
                x,
                y,
                button,
                buttons,
                clicks,
                modifiers: mods,
                ..
            } => {
                let (vw, vh) = self.viewport_of(tab_id, &session_id).await?;
                let (px, py) = to_viewport(*x, *y, vw, vh);
                if *action == MouseAction::Down && *button == LiveButton::Left {
                    self.arm_chooser(tab_id, &session_id).await;
                }
                let ev_type = match action {
                    MouseAction::Move => "mouseMoved",
                    MouseAction::Down => "mousePressed",
                    MouseAction::Up => "mouseReleased",
                };
                let btn = if *action == MouseAction::Move && *buttons == 0 {
                    "none"
                } else {
                    match button {
                        LiveButton::Left => "left",
                        LiveButton::Middle => "middle",
                        LiveButton::Right => "right",
                    }
                };
                cdp.send(
                    "Input.dispatchMouseEvent",
                    json!({
                        "type": ev_type,
                        "x": px,
                        "y": py,
                        "button": btn,
                        "buttons": buttons,
                        "clickCount": clicks,
                        "modifiers": mods,
                    }),
                    Some(&session_id),
                    Some(5_000),
                )
                .await?;
                if *action == MouseAction::Up {
                    self.schedule_disarm_chooser(session_id);
                }
                Ok(())
            }
        }
    }

    pub async fn set_files(
        &self,
        req: &FileChooserRequest,
        files: &[String],
    ) -> Result<(), FlowDockError> {
        if files.is_empty() {
            return Ok(());
        }
        let Some(cdp) = self.cdp.as_ref() else {
            return Ok(());
        };
        if !self
            .inner
            .lock()
            .expect("session inner poisoned")
            .tabs
            .contains_key(&req.tab_id)
        {
            return Ok(());
        }
        let session_id = self.attach(&req.tab_id).await?;
        cdp.send(
            "DOM.setFileInputFiles",
            json!({ "files": files, "backendNodeId": req.backend_node_id }),
            Some(&session_id),
            Some(10_000),
        )
        .await?;
        Ok(())
    }

    /// Returns cookie names and domains only (values are never retained).
    pub async fn cookie_names(&self) -> Result<Vec<CookieLike>, FlowDockError> {
        let Some(cdp) = self.cdp.as_ref() else {
            return Ok(Vec::new());
        };
        // Chrome 159 rejects browser-level `Storage.getCookies` with
        // "Browser context management is not supported." when a page session is available.
        let tab_id = {
            let guard = self.inner.lock().expect("session inner poisoned");
            guard.active_id.clone().or_else(|| guard.order.first().cloned())
        };
        let r = if let Some(tid) = tab_id {
            match self.attach(&tid).await {
                Ok(sid) => {
                    match cdp
                        .send("Storage.getCookies", json!({}), Some(&sid), None)
                        .await
                    {
                        Ok(res) => res,
                        Err(_) => cdp.send("Storage.getCookies", json!({}), None, None).await?,
                    }
                }
                Err(_) => cdp.send("Storage.getCookies", json!({}), None, None).await?,
            }
        } else {
            cdp.send("Storage.getCookies", json!({}), None, None).await?
        };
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

    pub async fn activate_tab(&self, tab_id: &str) -> Result<(), FlowDockError> {
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        if !self
            .inner
            .lock()
            .expect("session inner poisoned")
            .tabs
            .contains_key(tab_id)
        {
            return Err(FlowDockError::not_found("Tab is no longer open"));
        }
        cdp.send("Target.activateTarget", json!({ "targetId": tab_id }), None, None)
            .await?;
        self.inner.lock().expect("session inner poisoned").active_id = Some(tab_id.to_string());
        self.emit_tabs();
        Ok(())
    }

    pub async fn close_tab(&self, tab_id: &str) -> Result<(), FlowDockError> {
        let Some(cdp) = self.cdp.as_ref() else {
            return Ok(());
        };
        if !self
            .inner
            .lock()
            .expect("session inner poisoned")
            .tabs
            .contains_key(tab_id)
        {
            return Ok(());
        }
        cdp.send("Target.closeTarget", json!({ "targetId": tab_id }), None, None)
            .await?;
        Ok(())
    }

    pub async fn open_url(&self, url: &str, new_tab: bool) -> Result<(), FlowDockError> {
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        let current = {
            let guard = self.inner.lock().expect("session inner poisoned");
            guard.active_id.clone().or_else(|| guard.order.first().cloned())
        };
        if new_tab || current.is_none() {
            let r = cdp
                .send("Target.createTarget", json!({ "url": url }), None, None)
                .await?;
            if let Some(tid) = r.get("targetId").and_then(Value::as_str) {
                self.inner.lock().expect("session inner poisoned").active_id =
                    Some(tid.to_string());
                self.emit_tabs();
            }
            return Ok(());
        }
        let target_id = current.unwrap();
        let sid = self.attach(&target_id).await?;
        cdp.send("Page.navigate", json!({ "url": url }), Some(&sid), None)
            .await?;
        cdp.send(
            "Target.activateTarget",
            json!({ "targetId": target_id }),
            None,
            None,
        )
        .await?;
        Ok(())
    }

    /// Finds an existing tab matching `matcher`, or opens a new tab at `url`, and returns its `TabChannel`.
    pub async fn work_tab<F>(&self, matcher: F, url: &str) -> Result<TabChannel, FlowDockError>
    where
        F: Fn(&str) -> bool,
    {
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        if self.has_exited() {
            return Err(FlowDockError::chrome("Chrome has exited"));
        }
        let existing = {
            let guard = self.inner.lock().expect("session inner poisoned");
            guard
                .order
                .iter()
                .find(|tid| guard.tabs.get(*tid).is_some_and(|t| matcher(&t.url)))
                .cloned()
        };
        let target_id = match existing {
            Some(id) => id,
            None => {
                let r = cdp
                    .send("Target.createTarget", json!({ "url": url }), None, None)
                    .await?;
                let id = r
                    .get("targetId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| FlowDockError::chrome("Missing targetId from createTarget"))?
                    .to_string();
                self.inner.lock().expect("session inner poisoned").active_id = Some(id.clone());
                self.emit_tabs();
                id
            }
        };
        let session_id = self.attach(&target_id).await?;
        let closed_flag = {
            let mut guard = self.inner.lock().expect("session inner poisoned");
            guard
                .tab_closed_flags
                .entry(target_id.clone())
                .or_insert_with(|| Arc::new(AtomicBool::new(false)))
                .clone()
        };
        Ok(TabChannel::new(
            target_id,
            session_id,
            cdp.clone(),
            closed_flag,
        ))
    }

    pub async fn window_bounds(&self) -> Result<Option<(Rect, String)>, FlowDockError> {
        let Some((_, _, bounds)) = self.window_of().await? else {
            return Ok(None);
        };
        let x = bounds.get("left").and_then(Value::as_i64).unwrap_or(0) as i32;
        let y = bounds.get("top").and_then(Value::as_i64).unwrap_or(0) as i32;
        let w = bounds.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        let h = bounds.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
        let state = bounds
            .get("windowState")
            .and_then(Value::as_str)
            .unwrap_or("normal")
            .to_string();
        Ok(Some((
            Rect {
                x,
                y,
                width: w,
                height: h,
            },
            state,
        )))
    }

    pub async fn set_bounds(&self, rect: Rect) -> Result<(), FlowDockError> {
        let Some((_, window_id, bounds)) = self.window_of().await? else {
            return Ok(());
        };
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        let state = bounds.get("windowState").and_then(Value::as_str);
        if state.is_some_and(|s| s != "normal") {
            cdp.send(
                "Browser.setWindowBounds",
                json!({ "windowId": window_id, "bounds": { "windowState": "normal" } }),
                None,
                None,
            )
            .await?;
        }
        cdp.send(
            "Browser.setWindowBounds",
            json!({
                "windowId": window_id,
                "bounds": {
                    "left": rect.x,
                    "top": rect.y,
                    "width": rect.width,
                    "height": rect.height,
                }
            }),
            None,
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn focus(&self) -> Result<(), FlowDockError> {
        if let Some((target_id, window_id, bounds)) = self.window_of().await? {
            if let Some(cdp) = self.cdp.as_ref() {
                let state = bounds.get("windowState").and_then(Value::as_str);
                let left = bounds.get("left").and_then(Value::as_i64).unwrap_or(0);
                let top = bounds.get("top").and_then(Value::as_i64).unwrap_or(0);
                if state == Some("minimized") {
                    let _ = cdp
                        .send(
                            "Browser.setWindowBounds",
                            json!({ "windowId": window_id, "bounds": { "windowState": "normal" } }),
                            None,
                            None,
                        )
                        .await;
                }
                if left < -10_000 || top < -10_000 {
                    let _ = cdp
                        .send(
                            "Browser.setWindowBounds",
                            json!({
                                "windowId": window_id,
                                "bounds": { "left": 80, "top": 80, "width": 1280, "height": 840 }
                            }),
                            None,
                            None,
                        )
                        .await;
                }
                let _ = cdp
                    .send(
                        "Target.activateTarget",
                        json!({ "targetId": target_id }),
                        None,
                        None,
                    )
                    .await;
            }
        }
        if let Some(pid) = self.pid {
            let _ = crate::plain::focus_pid_macos(pid).await;
        }
        Ok(())
    }

    pub async fn park(&self) -> Result<(), FlowDockError> {
        if let Some((_, window_id, _)) = self.window_of().await?
            && let Some(cdp) = self.cdp.as_ref()
        {
            let _ = cdp
                .send(
                    "Browser.setWindowBounds",
                    json!({ "windowId": window_id, "bounds": { "windowState": "minimized" } }),
                    None,
                    None,
                )
                .await;
        }
        Ok(())
    }

    /// Graceful close via `Browser.close`, escalating to `SIGKILL` after `grace_ms`.
    pub async fn stop(&mut self, grace_ms: u64) -> Result<ChromeExit, FlowDockError> {
        let Some(mut exit_rx) = self.exit_rx.clone() else {
            return Ok(ChromeExit {
                code: Some(0),
                signal: None,
                requested: true,
            });
        };
        if let Some(existing) = exit_rx.borrow().clone() {
            return Ok(existing);
        }
        self.stop_requested.store(true, Ordering::SeqCst);
        if let Some(cdp) = self.cdp.as_ref() {
            let _ = cdp
                .send("Browser.close", json!({}), None, Some(3_000))
                .await;
        }

        let wait_res = tokio::time::timeout(Duration::from_millis(grace_ms), async {
            while exit_rx.borrow().is_none() {
                if exit_rx.changed().await.is_err() {
                    break;
                }
            }
            exit_rx.borrow().clone()
        })
        .await;

        if let Ok(Some(exit)) = wait_res {
            return Ok(exit);
        }

        if let Some(tx) = self.kill_tx.take() {
            let _ = tx.send(());
        }
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            while exit_rx.borrow().is_none() {
                if exit_rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;

        Ok(exit_rx.borrow().clone().unwrap_or(ChromeExit {
            code: None,
            signal: Some(libc::SIGKILL),
            requested: true,
        }))
    }

    async fn attach(&self, target_id: &str) -> Result<String, FlowDockError> {
        if let Some(sid) = self
            .inner
            .lock()
            .expect("session inner poisoned")
            .sessions
            .get(target_id)
            .cloned()
        {
            return Ok(sid);
        }
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        let r = cdp
            .send(
                "Target.attachToTarget",
                json!({ "targetId": target_id, "flatten": true }),
                None,
                None,
            )
            .await?;
        let sid = r
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| FlowDockError::chrome("Missing sessionId from attachToTarget"))?
            .to_string();
        self.inner
            .lock()
            .expect("session inner poisoned")
            .sessions
            .insert(target_id.to_string(), sid.clone());
        Ok(sid)
    }

    async fn viewport_of(
        &self,
        tab_id: &str,
        session_id: &str,
    ) -> Result<(f64, f64), FlowDockError> {
        if let Some(vp) = self
            .inner
            .lock()
            .expect("session inner poisoned")
            .viewports
            .get(tab_id)
            .copied()
        {
            return Ok(vp);
        }
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        let m = cdp
            .send(
                "Page.getLayoutMetrics",
                json!({}),
                Some(session_id),
                Some(5_000),
            )
            .await?;
        let cw = m
            .get("cssVisualViewport")
            .and_then(|v| v.get("clientWidth"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let ch = m
            .get("cssVisualViewport")
            .and_then(|v| v.get("clientHeight"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if cw < 1.0 || ch < 1.0 {
            return Err(FlowDockError::chrome("Could not read viewport size"));
        }
        self.inner
            .lock()
            .expect("session inner poisoned")
            .viewports
            .insert(tab_id.to_string(), (cw, ch));
        Ok((cw, ch))
    }

    async fn window_of(&self) -> Result<Option<(String, i64, Value)>, FlowDockError> {
        let cdp = self
            .cdp
            .as_ref()
            .ok_or_else(|| FlowDockError::chrome("Chrome session not started"))?;
        let ids: Vec<String> = {
            let guard = self.inner.lock().expect("session inner poisoned");
            let mut list = Vec::new();
            if let Some(a) = &guard.active_id {
                list.push(a.clone());
            }
            for id in &guard.order {
                if !list.contains(id) {
                    list.push(id.clone());
                }
            }
            list
        };
        let mut last_err = None;
        for tid in ids {
            match cdp
                .send(
                    "Browser.getWindowForTarget",
                    json!({ "targetId": tid }),
                    None,
                    None,
                )
                .await
            {
                Ok(r) => {
                    let wid = r.get("windowId").and_then(Value::as_i64).unwrap_or(0);
                    let bounds = r.get("bounds").cloned().unwrap_or_else(|| json!({}));
                    return Ok(Some((tid, wid, bounds)));
                }
                Err(e) => last_err = Some(e),
            }
        }
        if let Some(e) = last_err {
            return Err(e.into());
        }
        Ok(None)
    }

    async fn arm_chooser(&self, tab_id: &str, session_id: &str) {
        let Some(cdp) = self.cdp.as_ref() else {
            return;
        };
        {
            let mut guard = self.inner.lock().expect("session inner poisoned");
            if guard.choosers.contains_key(session_id) {
                return;
            }
            guard
                .choosers
                .insert(session_id.to_string(), tab_id.to_string());
        }
        let ok = cdp
            .send("Page.enable", json!({}), Some(session_id), Some(4_000))
            .await
            .is_ok()
            && cdp
                .send(
                    "Page.setInterceptFileChooserDialog",
                    json!({ "enabled": true }),
                    Some(session_id),
                    Some(4_000),
                )
                .await
                .is_ok();
        if !ok {
            self.inner
                .lock()
                .expect("session inner poisoned")
                .choosers
                .remove(session_id);
        }
    }

    fn schedule_disarm_chooser(&self, session_id: String) {
        let Some(cdp) = self.cdp.clone() else {
            return;
        };
        let inner = self.inner.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(2_500)).await;
            let removed = inner
                .lock()
                .expect("session inner poisoned")
                .choosers
                .remove(&session_id)
                .is_some();
            if removed && !cdp.is_closed() {
                let _ = cdp
                    .send(
                        "Page.setInterceptFileChooserDialog",
                        json!({ "enabled": false }),
                        Some(&session_id),
                        Some(4_000),
                    )
                    .await;
                let _ = cdp
                    .send("Page.disable", json!({}), Some(&session_id), Some(4_000))
                    .await;
            }
        });
    }
}

fn snapshot_tabs(guard: &SessionInner) -> Vec<TabInfo> {
    guard
        .order
        .iter()
        .filter_map(|id| {
            let t = guard.tabs.get(id)?;
            let title = if t.title.is_empty() {
                title_from_url(&t.url)
            } else {
                t.title.clone()
            };
            Some(TabInfo {
                id: id.clone(),
                title,
                url: t.url.clone(),
                active: guard.active_id.as_deref() == Some(id.as_str()),
            })
        })
        .collect()
}

async fn apply_emulation(
    cdp: &CdpPipe,
    inner: &Arc<Mutex<SessionInner>>,
    session_id: &str,
) -> Option<String> {
    let tz = inner
        .lock()
        .expect("session inner poisoned")
        .emulation
        .as_ref()
        .map(|e| e.timezone_id.clone())?;
    match cdp
        .send(
            "Emulation.setTimezoneOverride",
            json!({ "timezoneId": tz }),
            Some(session_id),
            Some(4_000),
        )
        .await
    {
        Ok(_) => None,
        Err(e) => Some(e.message),
    }
}

fn schedule_reapply(
    cdp: &CdpPipe,
    inner: &Arc<Mutex<SessionInner>>,
    reapplies: &Arc<AtomicUsize>,
) {
    let should_spawn = {
        let mut guard = inner.lock().expect("session inner poisoned");
        if guard.emulation.is_none() || guard.reapply_pending || cdp.is_closed() {
            false
        } else {
            guard.reapply_pending = true;
            true
        }
    };
    if !should_spawn {
        return;
    }
    let cdp = cdp.clone();
    let inner = inner.clone();
    let reapplies = reapplies.clone();
    tokio::spawn(async move {
        tokio::task::yield_now().await;
        let targets: Vec<String> = {
            let mut guard = inner.lock().expect("session inner poisoned");
            guard.reapply_pending = false;
            guard
                .attached_sessions
                .iter()
                .filter(|(_, ty)| is_emulated_target_type(ty))
                .map(|(sid, _)| sid.clone())
                .collect()
        };
        reapplies.fetch_add(1, Ordering::Relaxed);
        for sid in targets {
            let _ = apply_emulation(&cdp, &inner, &sid).await;
        }
    });
}

fn handle_session_event(
    cdp: &CdpPipe,
    inner: &Arc<Mutex<SessionInner>>,
    tabs_tx: &broadcast::Sender<Vec<TabInfo>>,
    chooser_tx: &broadcast::Sender<FileChooserRequest>,
    reapplies: &Arc<AtomicUsize>,
    emulation_misses: &Arc<AtomicUsize>,
    ev: CdpEvent,
) {
    match ev.method.as_str() {
        "Target.targetCreated" | "Target.targetInfoChanged" => {
            let Some(info) = ev.params.get("targetInfo").and_then(TargetInfo::from_value) else {
                return;
            };
            let mut need_reapply = false;
            let tabs = {
                let mut guard = inner.lock().expect("session inner poisoned");
                if info.is_tab() {
                    let is_new = !guard.tabs.contains_key(&info.target_id);
                    if !is_new
                        && guard
                            .tabs
                            .get(&info.target_id)
                            .is_some_and(|old| old.url != info.url)
                    {
                        need_reapply = true;
                    }
                    let tid = info.target_id.clone();
                    guard.upsert(info);
                    if is_new && ev.method == "Target.targetCreated" {
                        guard.active_id = Some(tid);
                    }
                    Some(snapshot_tabs(&guard))
                } else if guard.tabs.contains_key(&info.target_id) {
                    guard.drop_tab(&info.target_id);
                    Some(snapshot_tabs(&guard))
                } else {
                    None
                }
            };
            if need_reapply {
                schedule_reapply(cdp, inner, reapplies);
            }
            if let Some(t) = tabs {
                let _ = tabs_tx.send(t);
            }
        }
        "Target.targetCrashed" => {
            schedule_reapply(cdp, inner, reapplies);
        }
        "Target.targetDestroyed" => {
            schedule_reapply(cdp, inner, reapplies);
            if let Some(tid) = ev.params.get("targetId").and_then(Value::as_str) {
                let tabs = {
                    let mut guard = inner.lock().expect("session inner poisoned");
                    if guard.tabs.contains_key(tid) {
                        guard.drop_tab(tid);
                        Some(snapshot_tabs(&guard))
                    } else {
                        None
                    }
                };
                if let Some(t) = tabs {
                    let _ = tabs_tx.send(t);
                }
            }
        }
        "Page.fileChooserOpened" => {
            let Some(sid) = ev.session_id.as_deref() else {
                return;
            };
            let Some(backend_node_id) = ev.params.get("backendNodeId").and_then(Value::as_i64)
            else {
                return;
            };
            let tab_id = inner
                .lock()
                .expect("session inner poisoned")
                .choosers
                .remove(sid);
            if let Some(tab_id) = tab_id {
                let cdp_clone = cdp.clone();
                let sid_owned = sid.to_string();
                tokio::spawn(async move {
                    let _ = cdp_clone
                        .send(
                            "Page.setInterceptFileChooserDialog",
                            json!({ "enabled": false }),
                            Some(&sid_owned),
                            Some(4_000),
                        )
                        .await;
                    let _ = cdp_clone
                        .send("Page.disable", json!({}), Some(&sid_owned), Some(4_000))
                        .await;
                });
                let multiple = ev.params.get("mode").and_then(Value::as_str)
                    == Some("selectMultiple");
                let _ = chooser_tx.send(FileChooserRequest {
                    tab_id,
                    backend_node_id,
                    multiple,
                });
            }
        }
        "Target.attachedToTarget" => {
            let Some(sid) = ev
                .params
                .get("sessionId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
            else {
                return;
            };
            let Some(info) = ev.params.get("targetInfo").and_then(TargetInfo::from_value) else {
                return;
            };
            let waiting = ev
                .params
                .get("waitingForDebugger")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            let cdp_clone = cdp.clone();
            let inner_clone = inner.clone();
            let misses = emulation_misses.clone();
            tokio::spawn(async move {
                let has_emulation = {
                    let mut guard = inner_clone.lock().expect("session inner poisoned");
                    let enabled = guard.emulation.is_some();
                    if enabled {
                        guard
                            .attached_sessions
                            .insert(sid.clone(), info.target_type.clone());
                        if info.target_type == "page" {
                            guard
                                .sessions
                                .entry(info.target_id.clone())
                                .or_insert_with(|| sid.clone());
                        }
                    }
                    enabled
                };

                if has_emulation {
                    if is_emulated_target_type(&info.target_type) {
                        let err = apply_emulation(&cdp_clone, &inner_clone, &sid).await;
                        let mut guard = inner_clone.lock().expect("session inner poisoned");
                        if info.target_type == "page" {
                            match &err {
                                Some(msg) => {
                                    guard
                                        .emulation_errors
                                        .insert(info.target_id.clone(), msg.clone());
                                }
                                None => {
                                    guard.emulated_tabs.insert(info.target_id.clone());
                                    guard.emulation_errors.remove(&info.target_id);
                                }
                            }
                        }
                        if err.is_some() {
                            misses.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    if info.target_type == "page" || info.target_type == "iframe" {
                        let _ = cdp_clone
                            .send(
                                "Target.setAutoAttach",
                                auto_attach_params(),
                                Some(&sid),
                                Some(4_000),
                            )
                            .await;
                    }
                }

                if waiting {
                    let _ = cdp_clone
                        .send(
                            "Runtime.runIfWaitingForDebugger",
                            json!({}),
                            Some(&sid),
                            Some(4_000),
                        )
                        .await;
                }
            });
        }
        "Target.detachedFromTarget" => {
            let mut need_reapply = false;
            {
                let mut guard = inner.lock().expect("session inner poisoned");
                if let Some(sid) = ev.params.get("sessionId").and_then(Value::as_str) {
                    if guard.attached_sessions.remove(sid).is_some() {
                        need_reapply = true;
                    }
                }
                if let Some(tid) = ev.params.get("targetId").and_then(Value::as_str) {
                    guard.sessions.remove(tid);
                    guard.worlds.remove(tid);
                }
            }
            if need_reapply {
                schedule_reapply(cdp, inner, reapplies);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{build_chrome_args, ChromeLaunchSpec};
    use crate::locate::locate_chrome;
    use crate::prefs::{prepare_chrome_prefs, OwnedPrefs};

    #[tokio::test]
    #[ignore = "Requires real macOS Chrome (set FLOWDOCK_REAL_CHROME=1 and run with --ignored)"]
    async fn real_macos_chrome_smoke_test() {
        if std::env::var("FLOWDOCK_REAL_CHROME").as_deref() != Ok("1") {
            return;
        }
        let install = locate_chrome(None);
        assert!(install.found, "Google Chrome must be installed on macOS");
        let chrome_path = PathBuf::from(install.path.expect("chrome path"));

        let tmp = std::env::temp_dir().join(format!("flowdock-real-chrome-{}", uuid::Uuid::new_v4()));
        prepare_chrome_prefs(
            &tmp,
            &OwnedPrefs {
                languages: Some(vec!["en-US".into(), "en".into()]),
                ui_locale: Some("en-US".into()),
                proxied: false,
            },
        )
        .unwrap();

        let args = build_chrome_args(&ChromeLaunchSpec {
            user_data_dir: tmp.clone(),
            proxy_server: None,
            start_url: "about:blank".into(),
            window_size: Some((800, 600)),
            lang: Some("en-US".into()),
            window_position: Some((40, 40)),
            control: true,
            headless: false,
            window_name: Some("FlowDock Smoke".into()),
        })
        .unwrap();

        let mut session = ChromeSession::new(ChromeSessionOptions {
            chrome_path,
            args,
            start_timeout_ms: 30_000,
            emulation: Some(Emulation {
                timezone_id: "Asia/Tokyo".into(),
            }),
            initial_url: None,
            env: None,
        });

        session.start().await.expect("Chrome session start");
        assert!(session.pid().is_some());

        let tz = session
            .debug_evaluate("Intl.DateTimeFormat().resolvedOptions().timeZone")
            .await
            .expect("isolated world evaluate");
        assert_eq!(tz, Value::String("Asia/Tokyo".into()));

        let frame = session
            .capture(640, 60)
            .await
            .expect("capture JPEG frame")
            .expect("active tab frame");
        assert!(!frame.data.is_empty());
        assert!(frame.width > 0 && frame.height > 0);

        let exit = session.stop(6_000).await.expect("clean stop");
        assert!(exit.requested);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
