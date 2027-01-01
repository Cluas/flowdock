use flowdock_chrome::{
    build_chrome_args, locate_cef_browser, locate_chrome, prepare_chrome_prefs, read_cookie_names,
    CefHostClient, CefViewMode, ChromeLaunchSpec, ChromeSession, ChromeSessionOptions, Emulation,
    OwnedPrefs, PlainChrome, PlainChromeOptions,
};
use flowdock_domain::{
    chrome_ui_locale, infer_session_from_cookies, resolve_network, AppliedNetwork, BrowserEngine,
    ChromeMode, ChromeState, ChromeView, ControlMode, FlowDockError, LiveInput, NetworkIdentity,
    ParsedProxy, Profile, SessionState,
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
    Cef {
        client: Arc<CefHostClient>,
        view_mode: CefViewMode,
    },
}

static NEXT_RUN_ID: AtomicU64 = AtomicU64::new(1);

pub struct ProfileRuntime {
    pub profile_id: String,
    pub run_id: u64,
    pub state: ChromeState,
    pub mode: Option<ChromeMode>,
    pub engine: Option<BrowserEngine>,
    pub control_mode: ControlMode,
    pub takeover_reason: Option<String>,
    pub started_at: Option<i64>,
    pub error: Option<String>,
    pub parked: bool,
    pub resting: bool,
    pub probing_credits: bool,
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
            engine: None,
            control_mode: ControlMode::AgentManaged,
            takeover_reason: None,
            started_at: None,
            error: None,
            parked: false,
            resting: false,
            probing_credits: false,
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
            Some(ActiveChrome::Cef { client, .. }) => client.tabs(&self.profile_id),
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
            engine: self.engine,
            control_mode: self.control_mode,
            takeover_reason: self.takeover_reason.clone(),
        }
    }
}

pub async fn ensure_cef_host(
    cef_host: &tokio::sync::Mutex<Option<Arc<CefHostClient>>>,
    data_dir: &Path,
) -> Result<Arc<CefHostClient>, FlowDockError> {
    let mut guard = cef_host.lock().await;
    if let Some(existing) = guard.as_ref()
        && !existing.is_closed()
    {
        return Ok(existing.clone());
    }
    let install = locate_cef_browser(None);
    let exe = install.path.ok_or_else(|| {
        FlowDockError::chrome(
            "Embedded CEF browser (FlowDockBrowser.app) not found. Build it with scripts/build-cef-browser.sh or switch Browser Engine to Chrome.",
        )
    })?;
    let root_cache = data_dir.join("cef-root");
    // macOS sockaddr_un.sun_path limit is 104 bytes; keep socket path short under /tmp.
    let sock_path = std::path::PathBuf::from(format!("/tmp/fd-cef-{}.sock", std::process::id()));
    let client = CefHostClient::spawn(Path::new(&exe), &root_cache, sock_path).await?;
    *guard = Some(client.clone());
    Ok(client)
}

pub fn set_profile_control_mode(
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: &broadcast::Sender<ServiceEvent>,
    profile_id: &str,
    mode: ControlMode,
    reason: Option<String>,
) -> Result<(), FlowDockError> {
    let cef_client = {
        let mut map = runtimes.lock().unwrap();
        let rt = map
            .entry(profile_id.to_string())
            .or_insert_with(|| ProfileRuntime::new(profile_id.to_string()));
        rt.control_mode = mode;
        rt.takeover_reason = if mode == ControlMode::AgentManaged {
            None
        } else {
            reason.clone()
        };
        if mode != ControlMode::AgentManaged {
            rt.parked = false;
        }
        match &rt.chrome {
            Some(ActiveChrome::Cef { client, .. }) => Some(client.clone()),
            _ => None,
        }
    };
    if let Some(client) = cef_client {
        let _ = client.set_control_mode(profile_id, mode, reason.as_deref());
    }
    let _ = events.send(ServiceEvent::SnapshotChanged);
    Ok(())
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

#[allow(clippy::too_many_arguments)]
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
    browser_engine: BrowserEngine,
    cef_host: Option<&Arc<tokio::sync::Mutex<Option<Arc<CefHostClient>>>>>,
) -> Result<(), FlowDockError> {
    // Plain sign-in mode MUST use system Chrome without CDP flags so Google Sign-In
    // is not rejected as an embedded/automated browser.
    // In Auto mode, profiles that already signed in via Plain Chrome reuse system Chrome
    // so they share the authenticated profile cookie store; otherwise prefer embedded CEF.
    let use_cef = match browser_engine {
        BrowserEngine::Cef => mode != ChromeMode::Plain && cef_host.is_some(),
        BrowserEngine::Auto => {
            mode == ChromeMode::Control
                && profile.session.state != SessionState::SignedIn
                && cef_host.is_some()
                && locate_cef_browser(None).found
        }
        BrowserEngine::Chrome => false,
    };

    let chrome_path = if use_cef {
        String::new()
    } else {
        let install = locate_chrome(chrome_override);
        install
            .path
            .ok_or_else(|| FlowDockError::chrome("Google Chrome not found on this Mac"))?
    };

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

    if use_cef {
        let host_slot = cef_host.ok_or_else(|| {
            FlowDockError::chrome("CEF host manager is unavailable in this context")
        })?;
        let data_dir = user_data_dir
            .parent()
            .and_then(Path::parent)
            .unwrap_or(user_data_dir);
        let client = match ensure_cef_host(host_slot, data_dir).await {
            Ok(c) => c,
            Err(err) => {
                if let Some(f) = fwd {
                    let _ = f.close().await;
                }
                let mut map = runtimes.lock().unwrap();
                if let Some(rt) = map.get_mut(&profile.id) {
                    rt.state = ChromeState::Error;
                    rt.mode = None;
                    rt.engine = None;
                    rt.forwarder = None;
                    rt.error = Some(err.to_string());
                }
                let _ = events.send(ServiceEvent::SnapshotChanged);
                return Err(err);
            }
        };

        let view_mode = if mode == ChromeMode::Plain || !park_chrome {
            CefViewMode::Window
        } else {
            CefViewMode::Osr
        };
        // CEF requires every RequestContext cache_path to be a child of root_cache_path.
        let cef_cache = data_dir.join("cef-root").join("profiles").join(&profile.id);
        let accept_lang = identity.languages.as_ref().map(|l| l.join(","));
        if let Err(err) = client
            .create_browser(
                &profile.id,
                start_url,
                1280,
                840,
                view_mode,
                &cef_cache,
                proxy_addr.as_deref(),
                accept_lang.as_deref(),
            )
            .await
        {
            if let Some(f) = fwd {
                let _ = f.close().await;
            }
            let mut map = runtimes.lock().unwrap();
            if let Some(rt) = map.get_mut(&profile.id) {
                rt.state = ChromeState::Error;
                rt.mode = None;
                rt.engine = None;
                rt.forwarder = None;
                rt.error = Some(err.to_string());
            }
            let _ = events.send(ServiceEvent::SnapshotChanged);
            return Err(err);
        }

        let applied = AppliedNetwork {
            timezone: identity.timezone.clone(),
            languages: identity.languages.clone(),
            at: now,
            country_code: None,
            machine_clock: None,
            wanted_timezone: None,
        };
        {
            let mut map = runtimes.lock().unwrap();
            let rt = map
                .entry(profile.id.clone())
                .or_insert_with(|| ProfileRuntime::new(profile.id.clone()));
            rt.state = ChromeState::Running;
            rt.mode = Some(mode);
            rt.engine = Some(BrowserEngine::Cef);
            rt.control_mode = if mode == ChromeMode::Plain {
                ControlMode::HumanTakeover
            } else {
                ControlMode::AgentManaged
            };
            rt.takeover_reason = if mode == ChromeMode::Plain {
                Some("Interactive Sign-In".into())
            } else {
                None
            };
            rt.started_at = Some(now);
            rt.last_used_at = now;
            rt.parked = view_mode == CefViewMode::Osr;
            rt.chrome = Some(ActiveChrome::Cef {
                client: client.clone(),
                view_mode,
            });
            rt.error = None;
        }
        store.touch_profile_opened(&profile.id, now)?;
        store.set_network_applied(&profile.id, Some(&applied))?;
        let _ = events.send(ServiceEvent::SnapshotChanged);

        // Watch for CEF browser close notification to clean up runtime state.
        let mut rx = client.subscribe();
        let store_c = store.clone();
        let runtimes_c = runtimes.clone();
        let events_c = events.clone();
        let pid = profile.id.clone();
        let udir = user_data_dir.to_path_buf();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(flowdock_chrome::CefHostNotification::BrowserClosed { profile_id })
                        if profile_id == pid =>
                    {
                        break;
                    }
                    Ok(flowdock_chrome::CefHostNotification::Navigated { profile_id, .. })
                        if profile_id == pid =>
                    {
                        let _ = events_c.send(ServiceEvent::SnapshotChanged);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    _ => {}
                }
            }
            cleanup_after_exit(&store_c, &runtimes_c, &events_c, &pid, &udir, run_id).await;
        });

        return Ok(());
    }

    cleanup_stale_chrome_singleton(user_data_dir);

    let args = build_chrome_args(&ChromeLaunchSpec {
        user_data_dir: user_data_dir.to_path_buf(),
        proxy_server: proxy_addr,
        start_url: if mode == ChromeMode::Control && identity.timezone.is_some() {
            "about:blank".to_string()
        } else {
            start_url.to_string()
        },
        window_size: if prefs_res.has_window_placement && !(mode == ChromeMode::Control && park_chrome) {
            None
        } else {
            Some((1280, 840))
        },
        lang: ui_locale,
        window_position: None,
        control: mode == ChromeMode::Control,
        headless: mode == ChromeMode::Control && park_chrome,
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
            if park_chrome {
                let _ = session.park().await;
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
                rt.engine = Some(BrowserEngine::Chrome);
                rt.control_mode = ControlMode::AgentManaged;
                rt.takeover_reason = None;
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
                rt.engine = Some(BrowserEngine::Chrome);
                rt.control_mode = ControlMode::HumanTakeover;
                rt.takeover_reason = Some("Plain Sign-In window".into());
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
    let (was_plain, fwd) = {
        let mut map = runtimes.lock().unwrap();
        if let Some(rt) = map.get_mut(profile_id) {
            if rt.run_id != expected_run_id {
                return;
            }
            let was_plain = rt.mode == Some(ChromeMode::Plain);
            rt.state = ChromeState::Stopped;
            rt.mode = None;
            rt.engine = None;
            rt.control_mode = ControlMode::AgentManaged;
            rt.takeover_reason = None;
            rt.started_at = None;
            rt.chrome = None;
            rt.parked = false;
            rt.last_frame = None;
            let fwd = if rt.resting {
                None
            } else {
                rt.forwarder.take()
            };
            (was_plain, fwd)
        } else {
            return;
        }
    };
    if let Some(f) = fwd {
        let _ = f.close().await;
    }
    let mut detected_signed_in = false;
    if let Ok(cookies) = read_cookie_names(user_data_dir, chrono::Utc::now().timestamp_millis()) {
        let session_state = infer_session_from_cookies(cookies.as_deref());
        detected_signed_in = session_state == SessionState::SignedIn;
        let _ = store.set_session(
            profile_id,
            session_state,
            chrono::Utc::now().timestamp_millis(),
        );
    }
    let _ = events.send(ServiceEvent::SnapshotChanged);
    if was_plain && detected_signed_in {
        spawn_background_credit_probe(store, runtimes, events, profile_id, user_data_dir);
    }
}

fn spawn_background_credit_probe(
    store: &Arc<Store>,
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: &broadcast::Sender<ServiceEvent>,
    profile_id: &str,
    user_data_dir: &Path,
) {
    let store_c = store.clone();
    let runtimes_c = runtimes.clone();
    let events_c = events.clone();
    let pid = profile_id.to_string();
    let udir = user_data_dir.to_path_buf();
    tokio::spawn(async move {
        // Brief grace period so Plain Chrome finishes flushing its Cookies SQLite WAL.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let chrome_override = store_c
            .get_settings()
            .ok()
            .and_then(|s| s.chrome_path);
        let _ = probe_profile_credits(
            &store_c,
            &runtimes_c,
            &events_c,
            &pid,
            &udir,
            chrome_override.as_deref(),
        )
        .await;
    });
}

/// Silently opens (or reuses) a controlled Chrome session on the profile's signed-in
/// user_data_dir, reads the Flow credit balance (0 credits spent), persists it, and
/// stops the temporary browser if it was spawned exclusively for this probe.
pub async fn probe_profile_credits(
    store: &Arc<Store>,
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: &broadcast::Sender<ServiceEvent>,
    profile_id: &str,
    user_data_dir: &Path,
    chrome_override: Option<&str>,
) -> Result<Option<i64>, FlowDockError> {
    let Some(profile) = store.get_profile(profile_id)? else {
        return Ok(None);
    };
    if profile.session.state != SessionState::SignedIn {
        return Ok(None);
    }
    if !locate_chrome(chrome_override).found {
        return Ok(None);
    }

    let existing_sess = {
        let mut map = runtimes.lock().unwrap();
        let rt = map
            .entry(profile_id.to_string())
            .or_insert_with(|| ProfileRuntime::new(profile_id.to_string()));
        if rt.probing_credits {
            return Ok(None);
        }
        match (&rt.state, &rt.chrome) {
            (ChromeState::Running, Some(ActiveChrome::Control(s))) => {
                rt.probing_credits = true;
                Some(s.clone())
            }
            (ChromeState::Stopped | ChromeState::Error, _) => {
                rt.probing_credits = true;
                None
            }
            // Do not interfere with Plain sign-in windows, CEF, or transitioning states.
            _ => return Ok(None),
        }
    };

    struct ProbeGuard {
        runtimes: Arc<Mutex<HashMap<String, ProfileRuntime>>>,
        events: broadcast::Sender<ServiceEvent>,
        profile_id: String,
    }
    impl Drop for ProbeGuard {
        fn drop(&mut self) {
            if let Ok(mut map) = self.runtimes.lock()
                && let Some(rt) = map.get_mut(&self.profile_id)
            {
                rt.probing_credits = false;
            }
            let _ = self.events.send(ServiceEvent::SnapshotChanged);
        }
    }
    let _guard = ProbeGuard {
        runtimes: runtimes.clone(),
        events: events.clone(),
        profile_id: profile_id.to_string(),
    };

    let (sess, started_temp) = match existing_sess {
        Some(s) => (s, false),
        None => {
            launch_chrome_for_profile(
                store,
                runtimes,
                events,
                &profile,
                user_data_dir,
                ChromeMode::Control,
                "https://flow.google.com/",
                true,
                chrome_override,
                BrowserEngine::Chrome,
                None,
            )
            .await?;
            let spawned = {
                let map = runtimes.lock().unwrap();
                match map.get(profile_id).and_then(|r| r.chrome.as_ref()) {
                    Some(ActiveChrome::Control(s)) => Some(s.clone()),
                    _ => None,
                }
            };
            match spawned {
                Some(s) => (s, true),
                None => return Ok(None),
            }
        }
    };

    let tab_res = {
        let g = sess.lock().await;
        g.work_tab(|u| u.starts_with(flowdock_flow::FLOW_ORIGIN), "https://flow.google.com/")
            .await
    };
    let credits = match tab_res {
        Ok(ch) => {
            let tab = flowdock_chrome::TabControl::new(ch);
            flowdock_flow::probe_account_credits(&tab, 18_000)
                .await
                .ok()
                .flatten()
        }
        Err(_) => None,
    };

    if let Some(c) = credits {
        let _ = store.set_flow_credits(profile_id, c, chrono::Utc::now().timestamp_millis());
        let _ = events.send(ServiceEvent::SnapshotChanged);
    }

    if started_temp {
        let still_agent_managed = {
            let map = runtimes.lock().unwrap();
            map.get(profile_id)
                .is_some_and(|r| r.control_mode == ControlMode::AgentManaged)
        };
        if still_agent_managed {
            let _ = stop_chrome_for_profile(store, runtimes, events, profile_id, user_data_dir)
                .await;
        }
    }

    Ok(credits)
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
    let (was_plain, chrome, fwd) = {
        let mut map = runtimes.lock().unwrap();
        let Some(rt) = map.get_mut(profile_id) else {
            return Ok(());
        };
        if rt.state == ChromeState::Stopped {
            return Ok(());
        }
        let was_plain = rt.mode == Some(ChromeMode::Plain);
        rt.state = ChromeState::Stopping;
        let f = if keep_forwarder {
            None
        } else {
            rt.forwarder.take()
        };
        (was_plain, rt.chrome.take(), f)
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
        Some(ActiveChrome::Cef { client, .. }) => {
            let _ = client.close_browser(profile_id);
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
            rt.engine = None;
            rt.control_mode = ControlMode::AgentManaged;
            rt.takeover_reason = None;
            rt.started_at = None;
            rt.parked = false;
            rt.last_frame = None;
        }
    }
    let mut detected_signed_in = false;
    if let Ok(cookies) = read_cookie_names(user_data_dir, chrono::Utc::now().timestamp_millis()) {
        let session_state = infer_session_from_cookies(cookies.as_deref());
        detected_signed_in = session_state == SessionState::SignedIn;
        let _ = store.set_session(
            profile_id,
            session_state,
            chrono::Utc::now().timestamp_millis(),
        );
    }
    let _ = events.send(ServiceEvent::SnapshotChanged);
    if was_plain && detected_signed_in {
        spawn_background_credit_probe(store, runtimes, events, profile_id, user_data_dir);
    }
    Ok(())
}

/// Remove stale Chromium Singleton* lock files left behind by a previously killed
/// Chrome process only when the PID recorded in SingletonLock is confirmed dead.
fn cleanup_stale_chrome_singleton(user_data_dir: &Path) {
    let lock_path = user_data_dir.join("SingletonLock");
    let Ok(target) = std::fs::read_link(&lock_path) else {
        return;
    };
    let Some(pid_str) = target.to_string_lossy().rsplit('-').next().map(str::to_string) else {
        return;
    };
    let Ok(pid) = pid_str.parse::<u32>() else {
        return;
    };
    if pid == 0 {
        return;
    }
    #[cfg(unix)]
    {
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !alive {
            let _ = std::fs::remove_file(&lock_path);
            let _ = std::fs::remove_file(user_data_dir.join("SingletonSocket"));
            let _ = std::fs::remove_file(user_data_dir.join("SingletonCookie"));
        }
    }
}

pub async fn refresh_profile_session(
    store: &Arc<Store>,
    runtimes: &Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: &broadcast::Sender<ServiceEvent>,
    profile_id: &str,
    user_data_dir: &Path,
) -> Result<SessionState, FlowDockError> {
    let (active_control, active_cef) = {
        let map = runtimes.lock().unwrap();
        match map.get(profile_id).and_then(|r| r.chrome.as_ref()) {
            Some(ActiveChrome::Control(sess)) => (Some(sess.clone()), None),
            Some(ActiveChrome::Cef { client, .. }) => (None, Some(client.clone())),
            _ => (None, None),
        }
    };

    let now = chrono::Utc::now().timestamp_millis();
    let state = if let Some(sess) = active_control {
        let guard = sess.lock().await;
        let cookies = guard.cookie_names().await?;
        infer_session_from_cookies(Some(&cookies))
    } else if let Some(client) = active_cef {
        let cookies = client.cookie_names(profile_id).await?;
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
    let target = {
        let map = runtimes.lock().unwrap();
        match map.get(profile_id).and_then(|r| r.chrome.as_ref()) {
            Some(ActiveChrome::Control(s)) => Some(ActiveChrome::Control(s.clone())),
            Some(ActiveChrome::Cef { client, view_mode }) => Some(ActiveChrome::Cef {
                client: client.clone(),
                view_mode: *view_mode,
            }),
            _ => None,
        }
    }?;
    let snap = match target {
        ActiveChrome::Control(sess) => {
            let guard = sess.lock().await;
            let cap = guard.capture(1280, 80).await.ok().flatten()?;
            FrameSnapshot {
                profile_id: profile_id.to_string(),
                tab_id: Some(cap.tab_id),
                src: format!("data:image/jpeg;base64,{}", cap.data),
                at: chrono::Utc::now().timestamp_millis(),
                width: cap.width,
                height: cap.height,
            }
        }
        ActiveChrome::Cef { client, .. } => {
            let frame = client.capture_frame(profile_id, 75).await?;
            FrameSnapshot {
                profile_id: profile_id.to_string(),
                tab_id: Some(format!("cef-{profile_id}")),
                src: format!("data:image/jpeg;base64,{}", frame.jpeg_base64),
                at: frame.at,
                width: frame.width,
                height: frame.height,
            }
        }
        ActiveChrome::Plain(_) => return None,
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
    let target = {
        let map = runtimes.lock().unwrap();
        match map.get(profile_id).and_then(|r| r.chrome.as_ref()) {
            Some(ActiveChrome::Control(s)) => ActiveChrome::Control(s.clone()),
            Some(ActiveChrome::Cef { client, view_mode }) => ActiveChrome::Cef {
                client: client.clone(),
                view_mode: *view_mode,
            },
            _ => {
                return Err(FlowDockError::chrome(
                    "Profile does not have an interactive browser running",
                ))
            }
        }
    };
    match target {
        ActiveChrome::Control(sess) => {
            let guard = sess.lock().await;
            guard.input(input).await
        }
        ActiveChrome::Cef { client, .. } => client.send_input(profile_id, input),
        ActiveChrome::Plain(_) => Err(FlowDockError::chrome(
            "Plain browser does not accept remote input forwarding",
        )),
    }
}
