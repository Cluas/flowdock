use flowdock_chrome::{
    build_chrome_args, locate_chrome, prepare_chrome_prefs, read_cookie_names, ChromeLaunchSpec,
    ChromeSession, ChromeSessionOptions, Emulation, OwnedPrefs, PlainChrome, PlainChromeOptions,
};
use flowdock_domain::{
    chrome_ui_locale, infer_session_from_cookies, resolve_network, AppliedNetwork, ChromeMode,
    ChromeState, ChromeView, FlowDockError, LiveInput, NetworkIdentity, ParsedProxy, Profile,
    SessionState,
};
use flowdock_proxy::{check_through_forwarder, Forwarder};
use flowdock_store::Store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameSnapshot {
    pub profile_id: String,
    pub tab_id: Option<String>,
    pub src: String,
    pub at: i64,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub enum ServiceEvent {
    SnapshotChanged,
    FrameUpdated(FrameSnapshot),
}

pub enum ActiveChrome {
    Control(Arc<tokio::sync::Mutex<ChromeSession>>),
    Plain(Arc<tokio::sync::Mutex<PlainChrome>>),
}

static NEXT_RUN_ID: AtomicU64 = AtomicU64::new(1);

pub struct ProfileRuntime {
    pub profile_id: String,
    pub run_id: u64,
    pub state: ChromeState,
    pub mode: Option<ChromeMode>,
    pub started_at: Option<i64>,
    pub error: Option<String>,
    pub parked: bool,
    pub resting: bool,
    pub last_used_at: i64,
    pub forwarder: Option<Arc<Forwarder>>,
    pub chrome: Option<ActiveChrome>,
    pub last_frame: Option<FrameSnapshot>,
}

impl ProfileRuntime {
    pub fn new(profile_id: String) -> Self {
        Self {
            profile_id,
            run_id: 0,
            state: ChromeState::Stopped,
            mode: None,
            started_at: None,
            error: None,
            parked: false,
            resting: false,
            last_used_at: chrono::Utc::now().timestamp_millis(),
            forwarder: None,
            chrome: None,
            last_frame: None,
        }
    }

    pub fn chrome_view(&self) -> ChromeView {
        let tabs = match &self.chrome {
            Some(ActiveChrome::Control(sess)) => sess
                .try_lock()
                .map(|s| s.list_tabs())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        ChromeView {
            state: self.state,
            mode: self.mode,
            started_at: self.started_at,
            error: self.error.clone(),
            tabs,
            parked: self.parked,
            resting: self.resting,
        }
    }
}

pub async fn ensure_forwarder(
    runtimes: &Mutex<HashMap<String, ProfileRuntime>>,
    profile_id: &str,
    proxy: Option<&ParsedProxy>,
) -> Result<Option<(Arc<Forwarder>, u16)>, FlowDockError> {
    let Some(parsed) = proxy else {
        return Ok(None);
    };
    if let Some(existing) = runtimes
        .lock()
        .unwrap()
        .get(profile_id)
        .and_then(|r| r.forwarder.clone())
    {
        let port = existing.port();
        return Ok(Some((existing, port)));
    }
    let fwd = Arc::new(
        Forwarder::start(parsed.clone())
            .await
            .map_err(|e| FlowDockError::proxy(format!("Failed to start local forwarder: {e}")))?,
    );
    let port = fwd.port();
    let mut map = runtimes.lock().unwrap();
    let rt = map
        .entry(profile_id.to_string())
        .or_insert_with(|| ProfileRuntime::new(profile_id.to_string()));
    rt.forwarder = Some(fwd.clone());
    Ok(Some((fwd, port)))
}

pub async fn launch_chrome_for_profile(
    store: &Arc<Store>,
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: &broadcast::Sender<ServiceEvent>,
    profile: &Profile,
    user_data_dir: &Path,
    mode: ChromeMode,
    start_url: &str,
    park_chrome: bool,
    chrome_override: Option<&str>,
) -> Result<(), FlowDockError> {
    let install = locate_chrome(chrome_override);
    let chrome_path = install
        .path
        .ok_or_else(|| FlowDockError::chrome("Google Chrome not found on this Mac"))?;

    let secret_proxy = store.profile_proxy_secret(&profile.id)?;
    let now = chrono::Utc::now().timestamp_millis();

    let run_id = NEXT_RUN_ID.fetch_add(1, Ordering::Relaxed);
    // Mark starting
    {
        let mut map = runtimes.lock().unwrap();
        let rt = map
            .entry(profile.id.clone())
            .or_insert_with(|| ProfileRuntime::new(profile.id.clone()));
        if !matches!(rt.state, ChromeState::Stopped | ChromeState::Error) {
            return Err(FlowDockError::conflict("Chrome is already running or starting"));
        }
        rt.run_id = run_id;
        rt.state = ChromeState::Starting;
        rt.mode = Some(mode);
        rt.error = None;
        rt.resting = false;
    }
    let _ = events.send(ServiceEvent::SnapshotChanged);

    let setup_result: Result<(Option<Arc<Forwarder>>, Option<u16>, NetworkIdentity), FlowDockError> = async {
        let fwd_pair = ensure_forwarder(runtimes, &profile.id, secret_proxy.as_ref()).await?;
        let forwarder_port = fwd_pair.as_ref().map(|(_, p)| *p);
        let fwd = fwd_pair.map(|(f, _)| f);

        let check = if let Some(port) = forwarder_port {
            let chk = check_through_forwarder(port).await;
            store.set_proxy_check(&profile.id, &chk)?;
            if !chk.ok {
                return Err(FlowDockError::proxy(
                    chk.error
                        .unwrap_or_else(|| "Proxy check failed before launching Chrome".into()),
                ));
            }
            Some(chk)
        } else {
            None
        };

        let identity = resolve_network(
            &profile.network.prefs,
            secret_proxy.is_some(),
            check.as_ref(),
        )
        .map_err(FlowDockError::proxy)?;

        Ok((fwd, forwarder_port, identity))
    }
    .await;

    let (fwd, forwarder_port, identity) = match setup_result {
        Ok(v) => v,
        Err(err) => {
            let mut map = runtimes.lock().unwrap();
            if let Some(rt) = map.get_mut(&profile.id) {
                rt.state = ChromeState::Error;
                rt.mode = None;
                rt.error = Some(err.to_string());
            }
            let _ = events.send(ServiceEvent::SnapshotChanged);
            return Err(err);
        }
    };

    let ui_locale = identity
        .languages
        .as_ref()
        .and_then(|l| l.first())
        .and_then(|tag| chrome_ui_locale(tag));

    let prefs_res = prepare_chrome_prefs(
        user_data_dir,
        &OwnedPrefs {
            languages: identity.languages.clone(),
            ui_locale: ui_locale.clone(),
            proxied: forwarder_port.is_some(),
        },
    )
    .map_err(|e| FlowDockError::chrome(format!("Failed to prepare Chrome preferences: {e}")))?;

    let proxy_addr = forwarder_port.map(|p| format!("127.0.0.1:{p}"));
    let args = build_chrome_args(&ChromeLaunchSpec {
        user_data_dir: user_data_dir.to_path_buf(),
        proxy_server: proxy_addr,
        start_url: if mode == ChromeMode::Control && identity.timezone.is_some() {
            "about:blank".to_string()
        } else {
            start_url.to_string()
        },
        window_size: if prefs_res.has_window_placement {
            None
        } else {
            Some((1280, 840))
        },
        lang: ui_locale,
        window_position: None,
        control: mode == ChromeMode::Control,
        window_name: Some(profile.name.clone()),
    })
    .map_err(|e| FlowDockError::chrome(e.to_string()))?;

    let applied = AppliedNetwork {
        timezone: identity.timezone.clone(),
        languages: identity.languages.clone(),
        at: now,
        country_code: None,
        machine_clock: if mode == ChromeMode::Plain {
            Some(true)
        } else {
            None
        },
        wanted_timezone: None,
    };

    match mode {
        ChromeMode::Control => {
            let mut session = ChromeSession::new(ChromeSessionOptions {
                chrome_path: chrome_path.into(),
                args,
                start_timeout_ms: 25_000,
                emulation: identity.timezone.map(|tz| Emulation { timezone_id: tz }),
                initial_url: Some(start_url.to_string()),
                env: None,
            });
            if let Err(err) = session.start().await {
                if let Some(f) = fwd {
                    let _ = f.close().await;
                }
                let mut map = runtimes.lock().unwrap();
                if let Some(rt) = map.get_mut(&profile.id) {
                    rt.state = ChromeState::Error;
                    rt.mode = None;
                    rt.forwarder = None;
                    rt.error = Some(err.to_string());
                }
                let _ = events.send(ServiceEvent::SnapshotChanged);
                return Err(err);
            }

            let exit_rx = session.exit_receiver();
            let sess_arc = Arc::new(tokio::sync::Mutex::new(session));
            {
                let mut map = runtimes.lock().unwrap();
                let rt = map
                    .entry(profile.id.clone())
                    .or_insert_with(|| ProfileRuntime::new(profile.id.clone()));
                rt.state = ChromeState::Running;
                rt.mode = Some(ChromeMode::Control);
                rt.started_at = Some(now);
                rt.last_used_at = now;
                rt.parked = park_chrome;
                rt.chrome = Some(ActiveChrome::Control(sess_arc));
                rt.error = None;
            }
            store.touch_profile_opened(&profile.id, now)?;
            store.set_network_applied(&profile.id, Some(&applied))?;
            let _ = events.send(ServiceEvent::SnapshotChanged);

            if let Some(mut rx) = exit_rx {
                let store_c = store.clone();
                let runtimes_c = runtimes.clone();
                let events_c = events.clone();
                let pid = profile.id.clone();
                let udir = user_data_dir.to_path_buf();
                tokio::spawn(async move {
                    while rx.changed().await.is_ok() {
                        if rx.borrow().is_some() {
                            break;
                        }
                    }
                    cleanup_after_exit(&store_c, &runtimes_c, &events_c, &pid, &udir, run_id).await;
                });
            }
        }
        ChromeMode::Plain => {
            let mut plain = PlainChrome::new(PlainChromeOptions {
                chrome_path: chrome_path.into(),
                args,
                env: None,
                settle_ms: 2_500,
            });
            if let Err(err) = plain.start().await {
                if let Some(f) = fwd {
                    let _ = f.close().await;
                }
                let mut map = runtimes.lock().unwrap();
                if let Some(rt) = map.get_mut(&profile.id) {
                    rt.state = ChromeState::Error;
                    rt.mode = None;
                    rt.forwarder = None;
                    rt.error = Some(err.to_string());
                }
                let _ = events.send(ServiceEvent::SnapshotChanged);
                return Err(err);
            }

            let exit_rx = plain.exit_receiver();
            let plain_arc = Arc::new(tokio::sync::Mutex::new(plain));
            {
                let mut map = runtimes.lock().unwrap();
                let rt = map
                    .entry(profile.id.clone())
                    .or_insert_with(|| ProfileRuntime::new(profile.id.clone()));
                rt.state = ChromeState::Running;
                rt.mode = Some(ChromeMode::Plain);
                rt.started_at = Some(now);
                rt.last_used_at = now;
                rt.parked = false;
                rt.chrome = Some(ActiveChrome::Plain(plain_arc));
                rt.error = None;
            }
            store.touch_profile_opened(&profile.id, now)?;
            store.set_network_applied(&profile.id, Some(&applied))?;
            let _ = events.send(ServiceEvent::SnapshotChanged);

            if let Some(mut rx) = exit_rx {
                let store_c = store.clone();
                let runtimes_c = runtimes.clone();
                let events_c = events.clone();
                let pid = profile.id.clone();
                let udir = user_data_dir.to_path_buf();
                tokio::spawn(async move {
                    while rx.changed().await.is_ok() {
                        if rx.borrow().is_some() {
                            break;
                        }
                    }
                    cleanup_after_exit(&store_c, &runtimes_c, &events_c, &pid, &udir, run_id).await;
                });
            }
        }
    }

    Ok(())
}

async fn cleanup_after_exit(
    store: &Arc<Store>,
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: &broadcast::Sender<ServiceEvent>,
    profile_id: &str,
    user_data_dir: &Path,
    expected_run_id: u64,
) {
    let fwd = {
        let mut map = runtimes.lock().unwrap();
        if let Some(rt) = map.get_mut(profile_id) {
            if rt.run_id != expected_run_id {
                return;
            }
            rt.state = ChromeState::Stopped;
            rt.mode = None;
            rt.started_at = None;
            rt.chrome = None;
            rt.parked = false;
            rt.last_frame = None;
            if rt.resting {
                None
            } else {
                rt.forwarder.take()
            }
        } else {
            return;
        }
    };
    if let Some(f) = fwd {
        let _ = f.close().await;
    }
    if let Ok(cookies) = read_cookie_names(user_data_dir, chrono::Utc::now().timestamp_millis()) {
        let session_state = infer_session_from_cookies(cookies.as_deref());
        let _ = store.set_session(
            profile_id,
            session_state,
            chrono::Utc::now().timestamp_millis(),
        );
    }
    let _ = events.send(ServiceEvent::SnapshotChanged);
}

pub async fn close_resting_forwarder(
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    profile_id: &str,
) {
    let fwd = {
        let mut map = runtimes.lock().unwrap();
        let Some(rt) = map.get_mut(profile_id) else {
            return;
        };
        if rt.state == ChromeState::Stopped {
            rt.forwarder.take()
        } else {
            None
        }
    };
    if let Some(f) = fwd {
        let _ = f.close().await;
    }
}

pub async fn stop_chrome_for_profile(
    store: &Arc<Store>,
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: &broadcast::Sender<ServiceEvent>,
    profile_id: &str,
    user_data_dir: &Path,
) -> Result<(), FlowDockError> {
    stop_chrome_with_options(store, runtimes, events, profile_id, user_data_dir, false).await
}

pub async fn stop_chrome_with_options(
    store: &Arc<Store>,
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: &broadcast::Sender<ServiceEvent>,
    profile_id: &str,
    user_data_dir: &Path,
    keep_forwarder: bool,
) -> Result<(), FlowDockError> {
    let (chrome, fwd) = {
        let mut map = runtimes.lock().unwrap();
        let Some(rt) = map.get_mut(profile_id) else {
            return Ok(());
        };
        if rt.state == ChromeState::Stopped {
            return Ok(());
        }
        rt.state = ChromeState::Stopping;
        let f = if keep_forwarder {
            None
        } else {
            rt.forwarder.take()
        };
        (rt.chrome.take(), f)
    };
    let _ = events.send(ServiceEvent::SnapshotChanged);

    match chrome {
        Some(ActiveChrome::Control(sess)) => {
            let mut guard = sess.lock().await;
            let _ = guard.stop(5000).await;
        }
        Some(ActiveChrome::Plain(plain)) => {
            let mut guard = plain.lock().await;
            let _ = guard.stop(8000).await;
        }
        None => {}
    }
    if let Some(f) = fwd {
        let _ = f.close().await;
    }
    {
        let mut map = runtimes.lock().unwrap();
        if let Some(rt) = map.get_mut(profile_id) {
            rt.state = ChromeState::Stopped;
            rt.mode = None;
            rt.started_at = None;
            rt.parked = false;
            rt.last_frame = None;
        }
    }
    if let Ok(cookies) = read_cookie_names(user_data_dir, chrono::Utc::now().timestamp_millis()) {
        let session_state = infer_session_from_cookies(cookies.as_deref());
        let _ = store.set_session(
            profile_id,
            session_state,
            chrono::Utc::now().timestamp_millis(),
        );
    }
    let _ = events.send(ServiceEvent::SnapshotChanged);
    Ok(())
}

pub async fn refresh_profile_session(
    store: &Arc<Store>,
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: &broadcast::Sender<ServiceEvent>,
    profile_id: &str,
    user_data_dir: &Path,
) -> Result<SessionState, FlowDockError> {
    let active_control = {
        let map = runtimes.lock().unwrap();
        match map.get(profile_id).and_then(|r| r.chrome.as_ref()) {
            Some(ActiveChrome::Control(sess)) => Some(sess.clone()),
            _ => None,
        }
    };

    let now = chrono::Utc::now().timestamp_millis();
    let state = if let Some(sess) = active_control {
        let guard = sess.lock().await;
        let cookies = guard.cookie_names().await?;
        infer_session_from_cookies(Some(&cookies))
    } else {
        let cookies = read_cookie_names(user_data_dir, now)?;
        infer_session_from_cookies(cookies.as_deref())
    };

    store.set_session(profile_id, state, now)?;
    let _ = events.send(ServiceEvent::SnapshotChanged);
    Ok(state)
}

pub async fn capture_profile_frame(
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: &broadcast::Sender<ServiceEvent>,
    profile_id: &str,
) -> Option<FrameSnapshot> {
    let sess = {
        let map = runtimes.lock().unwrap();
        match map.get(profile_id).and_then(|r| r.chrome.as_ref()) {
            Some(ActiveChrome::Control(s)) => s.clone(),
            _ => return None,
        }
    };
    let guard = sess.lock().await;
    let cap = guard.capture(1280, 80).await.ok().flatten()?;
    let snap = FrameSnapshot {
        profile_id: profile_id.to_string(),
        tab_id: Some(cap.tab_id),
        src: format!("data:image/jpeg;base64,{}", cap.data),
        at: chrono::Utc::now().timestamp_millis(),
        width: cap.width,
        height: cap.height,
    };
    {
        let mut map = runtimes.lock().unwrap();
        if let Some(rt) = map.get_mut(profile_id) {
            rt.last_frame = Some(snap.clone());
        }
    }
    let _ = events.send(ServiceEvent::FrameUpdated(snap.clone()));
    Some(snap)
}

pub async fn send_profile_input(
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    profile_id: &str,
    input: &LiveInput,
) -> Result<(), FlowDockError> {
    let sess = {
        let map = runtimes.lock().unwrap();
        match map.get(profile_id).and_then(|r| r.chrome.as_ref()) {
            Some(ActiveChrome::Control(s)) => s.clone(),
            _ => return Err(FlowDockError::chrome("Profile does not have a controlled Chrome running")),
        }
    };
    let guard = sess.lock().await;
    guard.input(input).await
}
