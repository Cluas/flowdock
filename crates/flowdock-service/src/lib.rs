pub mod api_ops;
pub mod queue_host;
pub mod runtime;

use crate::queue_host::{stage_bytes_asset, ServiceQueueHost};
use crate::runtime::{
    capture_profile_frame, launch_chrome_for_profile, refresh_profile_session, send_profile_input,
    stop_chrome_for_profile, ActiveChrome, ProfileRuntime,
};
pub use crate::runtime::{FrameSnapshot, ServiceEvent};
use flowdock_api::keys::{hash_api_key, key_visible_prefix, new_api_key};
use flowdock_api::tunnel::{TunnelManager, TunnelRunConfig, TunnelRunMode};
use flowdock_api::{ApiController, ApiServerConfig};
use flowdock_chrome::locate_chrome;
use flowdock_domain::{
    character_hash, estimate_credits, parse_proxy_line, parse_proxy_list, validate_profile_fields,
    validate_spec, ApiKeyDraft, ApiKeyView, ApiView, Character, CharacterInput, ChromeEnvInfo,
    ChromeMode, ChromeState, Environment, FlowDockError, FlowKind, FollowUpKind, Job, JobMode, JobOrigin,
    JobSpec, LiveInput, LogoState, NetworkPrefs, OAuthGrantView, Profile, ProfileInput, ProxyChange,
    ProxyCheck, RemoteMode, RemoteState, RemoteView, SessionState, Settings, StudioSnapshot,
    UpscaleTarget,
};
use flowdock_flow::JobQueue;
use flowdock_media::frame::{extract_last_frame, FrameFormat};
use flowdock_media::logo::{ExternalOrModelLogoEngine, LogoProcessor};
use flowdock_proxy::{check_through_forwarder, Forwarder};
use flowdock_store::{
    ApiAuditRecord, ApiKeyRecord, AssetRecord, MacOsKeychainVault, MemoryVault, NewJob, NewProfile,
    Store, Vault,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct ServiceConfig {
    pub data_dir: PathBuf,
    pub library_dir: PathBuf,
    pub use_memory_vault: bool,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewApiKeyResult {
    pub key: String,
    pub view: ApiKeyView,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchJobInput {
    pub mode: JobMode,
    pub model: String,
    pub aspect: String,
    pub count: u8,
    pub resolution: Option<String>,
    pub duration_sec: Option<u8>,
    pub start_image: Option<String>,
    pub end_image: Option<String>,
    pub ref_images: Option<Vec<String>>,
    pub characters: Option<Vec<String>>,
    pub edit_video: Option<String>,
    pub prompts: Vec<String>,
    pub profile_ids: Vec<String>,
    pub distribute: String,
    pub origin: Option<JobOrigin>,
}

pub struct StudioService {
    pub store: Arc<Store>,
    pub vault: Arc<dyn Vault>,
    pub queue: Arc<JobQueue>,
    pub runtimes: Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    pub cef_host: Arc<tokio::sync::Mutex<Option<Arc<flowdock_chrome::CefHostClient>>>>,
    pub api: tokio::sync::Mutex<Option<ApiController>>,
    pub tunnel: Arc<TunnelManager>,
    pub logo_processor: Arc<LogoProcessor>,
    pub events: broadcast::Sender<ServiceEvent>,
    pub data_dir: PathBuf,
    pub default_library_dir: PathBuf,
    pub version: String,
}

impl StudioService {
    pub fn open(config: ServiceConfig) -> Result<Arc<Self>, FlowDockError> {
        std::fs::create_dir_all(&config.data_dir)
            .map_err(|e| FlowDockError::internal(format!("Failed to create data dir: {e}")))?;
        std::fs::create_dir_all(&config.library_dir)
            .map_err(|e| FlowDockError::internal(format!("Failed to create library dir: {e}")))?;

        let vault: Arc<dyn Vault> = if config.use_memory_vault {
            Arc::new(MemoryVault::new())
        } else {
            Arc::new(MacOsKeychainVault::new())
        };

        let db_path = config.data_dir.join("flowdock.db");
        let store = Arc::new(Store::open(&db_path, vault.clone())?);
        let runtimes = Arc::new(Mutex::new(HashMap::new()));
        let cef_host = Arc::new(tokio::sync::Mutex::new(None));
        let (events, _) = broadcast::channel(256);

        let logo_engine = Arc::new(ExternalOrModelLogoEngine::new(
            Some(config.data_dir.join("models")),
            None,
        ));
        let logo_processor = Arc::new(LogoProcessor::new(logo_engine));

        let qhost = Arc::new(ServiceQueueHost {
            store: store.clone(),
            runtimes: runtimes.clone(),
            events: events.clone(),
            data_dir: config.data_dir.clone(),
            default_library_dir: config.library_dir.clone(),
            logo_processor: logo_processor.clone(),
        });
        let queue = Arc::new(JobQueue::new(store.clone(), qhost)?);

        let tunnel = TunnelManager::new(
            Uuid::new_v4().to_string(),
            Uuid::new_v4().to_string(),
        );

        let svc = Arc::new(Self {
            store,
            vault,
            queue,
            runtimes,
            cef_host,
            api: tokio::sync::Mutex::new(None),
            tunnel,
            logo_processor,
            events,
            data_dir: config.data_dir,
            default_library_dir: config.library_dir,
            version: config.version,
        });

        Ok(svc)
    }

    pub async fn start_background_loops(self: &Arc<Self>) {
        let settings = self.store.get_settings().unwrap_or_default();
        if settings.api_enabled {
            let _ = self.set_api_server(true, settings.api_port).await;
            if settings.remote_mode != RemoteMode::Off {
                let _ = self
                    .clone()
                    .set_remote_access(
                        settings.remote_mode,
                        settings.remote_hostname.clone(),
                        None,
                        Some(settings.remote_port),
                    )
                    .await;
            }
        }

        let q = self.queue.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_millis(1200));
            loop {
                ticker.tick().await;
                if let Ok(assignments) = q.claim_assignments() {
                    for (job_id, profile_id) in assignments {
                        let q_run = q.clone();
                        tokio::spawn(async move {
                            let _ = q_run.execute_claimed_assignment(&profile_id, &job_id).await;
                        });
                    }
                }
            }
        });

        let svc = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(5));
            loop {
                ticker.tick().await;
                svc.reap_idle_chromes().await;
            }
        });
    }

    async fn reap_idle_chromes(&self) {
        let settings = self.store.get_settings().unwrap_or_default();
        if settings.chrome_idle_min == 0 {
            return;
        }
        let idle_ms = (settings.chrome_idle_min as i64) * 60_000;
        let now = chrono::Utc::now().timestamp_millis();
        let active_profiles = self.queue.view().active;
        let to_stop: Vec<String> = {
            let map = self.runtimes.lock().unwrap();
            map.values()
                .filter(|rt| {
                    rt.state == ChromeState::Running
                        && rt.mode == Some(ChromeMode::Control)
                        && !active_profiles.contains_key(&rt.profile_id)
                        && now - rt.last_used_at > idle_ms
                })
                .map(|rt| rt.profile_id.clone())
                .collect()
        };
        for pid in to_stop {
            let udir = self.data_dir.join("profiles").join(&pid);
            let _ = stop_chrome_for_profile(&self.store, &self.runtimes, &self.events, &pid, &udir)
                .await;
        }
    }

    pub fn notify_change(&self) {
        let _ = self.events.send(ServiceEvent::SnapshotChanged);
    }

    pub fn library_dir(&self) -> PathBuf {
        let s = self.store.get_settings().unwrap_or_default();
        s.library_dir
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.default_library_dir.clone())
    }

    pub fn snapshot(&self) -> StudioSnapshot {
        let settings = self.store.get_settings().unwrap_or_default();
        let mut profiles = self.store.list_profiles().unwrap_or_default();
        {
            let map = self.runtimes.lock().unwrap();
            for p in &mut profiles {
                if let Some(rt) = map.get(&p.id) {
                    p.chrome = rt.chrome_view();
                }
            }
        }
        let page = self
            .store
            .load_jobs(400, None)
            .unwrap_or(flowdock_store::JobsPage {
                jobs: Vec::new(),
                count_more: 0,
            });
        let mut characters = self.store.list_characters(false).unwrap_or_default();
        for ch in &mut characters {
            if let Ok(Some(asset)) = self.store.get_asset(&ch.portrait_token) {
                ch.portrait_path = Some(asset.local_path);
            }
        }
        let install = locate_chrome(settings.chrome_path.as_deref());
        let cef_install = flowdock_chrome::locate_cef_browser(None);
        let vault_available = self.vault.available();
        let env = Environment {
            version: self.version.clone(),
            platform: std::env::consts::OS.to_string(),
            chrome: ChromeEnvInfo {
                found: install.found,
                path: install.path,
                version: install.version,
            },
            cef: ChromeEnvInfo {
                found: cef_install.found,
                path: cef_install.path,
                version: cef_install.version,
            },
            vault_available,
            data_dir: self.data_dir.to_string_lossy().to_string(),
            library_dir: self.library_dir().to_string_lossy().to_string(),
            logo_engine: self.logo_processor.is_available(),
        };
        let api = self.api_view_sync_with_vault(&settings, vault_available);

        StudioSnapshot {
            profiles,
            settings,
            env,
            jobs: page.jobs,
            jobs_more: page.count_more > 0,
            queue: self.queue.view(),
            characters,
            api,
        }
    }

    pub fn owner_committed_today(&self, owner: &str, day_start_ms: i64) -> i64 {
        self.store
            .owner_committed_today(owner, day_start_ms)
            .unwrap_or(0)
    }

    fn api_view_sync(&self, settings: &Settings) -> ApiView {
        self.api_view_sync_with_vault(settings, self.vault.available())
    }

    fn api_view_sync_with_vault(&self, settings: &Settings, vault_available: bool) -> ApiView {
        let now = chrono::Utc::now().timestamp_millis();
        let day_start = chrono::Local::now()
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|dt| dt.and_local_timezone(chrono::Local).unwrap().timestamp_millis())
            .unwrap_or(0);
        let keys: Vec<ApiKeyView> = self
            .store
            .list_api_keys()
            .unwrap_or_default()
            .into_iter()
            .map(|k| {
                let spent = self.owner_committed_today(&format!("key:{}", k.id), day_start);
                k.to_view(spent)
            })
            .collect();
        let grants: Vec<OAuthGrantView> = self
            .store
            .list_oauth_grants(now)
            .unwrap_or_default()
            .into_iter()
            .map(|g| {
                let cname = self
                    .store
                    .get_oauth_client(&g.client_id)
                    .ok()
                    .flatten()
                    .map(|c| c.name)
                    .unwrap_or_else(|| "Agent".into());
                let kname = keys
                    .iter()
                    .find(|k| k.id == g.key_id)
                    .map(|k| k.name.clone())
                    .unwrap_or_else(|| "Key".into());
                g.to_view(cname, kname)
            })
            .collect();

        let tstat = self.tunnel.status();
        let listening = self
            .api
            .try_lock()
            .ok()
            .and_then(|g| g.as_ref().and_then(|c| c.local_addr()))
            .is_some();

        ApiView {
            enabled: settings.api_enabled,
            port: settings.api_port,
            listening,
            error: None,
            keys,
            remote: RemoteView {
                mode: settings.remote_mode,
                state: tstat.state,
                progress: None,
                url: tstat.url,
                error: tstat.error,
                attempt: tstat.attempt,
                since: None,
                hostname: settings.remote_hostname.clone(),
                has_token: self
                    .store
                    .get_secret("tunnel_token")
                    .ok()
                    .flatten()
                    .is_some(),
                token_hint: None,
                port: settings.remote_port,
                vault_available,
                tunnel_version: flowdock_api::tunnel::CLOUDFLARED_VERSION.to_string(),
            },
            grants,
        }
    }

    pub fn create_profile(&self, input: ProfileInput) -> Result<Profile, FlowDockError> {
        let others: Vec<String> = self
            .store
            .list_profiles()?
            .into_iter()
            .map(|p| p.name)
            .collect();
        let valid = validate_profile_fields(&input.name, &input.note, input.avatar, &others)
            .map_err(|errs| {
                FlowDockError::with_fields(
                    flowdock_domain::ErrorCode::Validation,
                    "Invalid profile fields",
                    errs,
                )
            })?;

        let proxy = match input.proxy {
            ProxyChange::Set { raw } => {
                Some(parse_proxy_line(&raw).map_err(FlowDockError::validation)?)
            }
            ProxyChange::None | ProxyChange::Keep => None,
        };
        let now = chrono::Utc::now().timestamp_millis();
        let p = self.store.insert_profile(
            &NewProfile {
                id: Uuid::new_v4().to_string(),
                name: valid.name,
                avatar: valid.avatar,
                note: valid.note,
                proxy,
                network: input.network,
            },
            now,
        )?;
        self.notify_change();
        Ok(p)
    }

    pub fn update_profile(&self, id: &str, input: ProfileInput) -> Result<Profile, FlowDockError> {
        let others: Vec<String> = self
            .store
            .list_profiles()?
            .into_iter()
            .filter(|p| p.id != id)
            .map(|p| p.name)
            .collect();
        let valid = validate_profile_fields(&input.name, &input.note, input.avatar, &others)
            .map_err(|errs| {
                FlowDockError::with_fields(
                    flowdock_domain::ErrorCode::Validation,
                    "Invalid profile fields",
                    errs,
                )
            })?;

        let proxy_change = match input.proxy {
            ProxyChange::Keep => None,
            ProxyChange::None => Some(None),
            ProxyChange::Set { raw } => {
                Some(Some(parse_proxy_line(&raw).map_err(FlowDockError::validation)?))
            }
        };
        let now = chrono::Utc::now().timestamp_millis();
        let p = self.store.update_profile(
            id,
            &valid.name,
            valid.avatar,
            &valid.note,
            proxy_change.as_ref().map(|x| x.as_ref()),
            input.network.as_ref(),
            now,
        )?;
        self.notify_change();
        Ok(p)
    }

    pub fn delete_profile(&self, id: &str) -> Result<(), FlowDockError> {
        {
            let map = self.runtimes.lock().unwrap();
            if let Some(rt) = map.get(id)
                && !matches!(rt.state, ChromeState::Stopped | ChromeState::Error)
            {
                return Err(FlowDockError::conflict(
                    "Stop Chrome before deleting this profile",
                ));
            }
        }
        self.store.delete_profile(id)?;
        let dir = self.data_dir.join("profiles").join(id);
        let _ = std::fs::remove_dir_all(dir);
        self.notify_change();
        Ok(())
    }

    pub fn bulk_add_profiles(
        &self,
        raw_list: &str,
        prefix: &str,
    ) -> Result<Vec<Profile>, FlowDockError> {
        let parsed = parse_proxy_list(raw_list);
        if parsed.is_empty() {
            return Err(FlowDockError::validation("No proxy lines found"));
        }
        let mut created = Vec::new();
        let base_idx = self.store.list_profiles()?.len();
        for (i, line) in parsed.into_iter().enumerate() {
            let proxy = line
                .parsed
                .map_err(|e| FlowDockError::validation(format!("Line {}: {e}", line.line)))?;
            let name = format!("{prefix} {}", base_idx + i + 1);
            let now = chrono::Utc::now().timestamp_millis();
            let p = self.store.insert_profile(
                &NewProfile {
                    id: Uuid::new_v4().to_string(),
                    name,
                    avatar: ((base_idx + i) % 8) as u8,
                    note: String::new(),
                    proxy: Some(proxy),
                    network: Some(NetworkPrefs::default()),
                },
                now,
            )?;
            created.push(p);
        }
        self.notify_change();
        Ok(created)
    }

    pub async fn check_proxy_for_profile(
        &self,
        profile_id: &str,
    ) -> Result<ProxyCheck, FlowDockError> {
        let secret = self
            .store
            .profile_proxy_secret(profile_id)?
            .ok_or_else(|| FlowDockError::validation("Profile has no proxy"))?;
        let fwd = Forwarder::start(secret)
            .await
            .map_err(|e| FlowDockError::proxy(e.to_string()))?;
        let chk = check_through_forwarder(fwd.port()).await;
        let _ = fwd.close().await;
        self.store.set_proxy_check(profile_id, &chk)?;
        self.notify_change();
        Ok(chk)
    }

    pub async fn check_raw_proxy(&self, raw: &str) -> Result<ProxyCheck, FlowDockError> {
        let parsed = parse_proxy_line(raw).map_err(FlowDockError::validation)?;
        let fwd = Forwarder::start(parsed)
            .await
            .map_err(|e| FlowDockError::proxy(e.to_string()))?;
        let chk = check_through_forwarder(fwd.port()).await;
        let _ = fwd.close().await;
        Ok(chk)
    }

    pub async fn start_chrome(
        &self,
        profile_id: &str,
        mode: ChromeMode,
        url: Option<&str>,
    ) -> Result<(), FlowDockError> {
        let profile = self
            .store
            .get_profile(profile_id)?
            .ok_or_else(|| FlowDockError::not_found("Profile not found"))?;
        let settings = self.store.get_settings().unwrap_or_default();
        let udir = self.data_dir.join("profiles").join(profile_id);
        let target_url = url.unwrap_or("https://flow.google.com/");
        launch_chrome_for_profile(
            &self.store,
            &self.runtimes,
            &self.events,
            &profile,
            &udir,
            mode,
            target_url,
            settings.park_chrome && mode == ChromeMode::Control,
            settings.chrome_path.as_deref(),
            settings.browser_engine,
            Some(&self.cef_host),
        )
        .await
    }

    pub async fn take_over_browser(
        &self,
        profile_id: &str,
        reason: Option<String>,
    ) -> Result<(), FlowDockError> {
        let is_running = {
            let map = self.runtimes.lock().unwrap();
            map.get(profile_id)
                .is_some_and(|r| r.state == ChromeState::Running)
        };
        if !is_running {
            self.start_chrome(profile_id, ChromeMode::Control, None)
                .await?;
        }
        crate::runtime::set_profile_control_mode(
            &self.runtimes,
            &self.events,
            profile_id,
            flowdock_domain::ControlMode::HumanTakeover,
            Some(reason.unwrap_or_else(|| "Human takeover active".into())),
        )?;
        Ok(())
    }

    pub async fn hand_back_browser(&self, profile_id: &str) -> Result<(), FlowDockError> {
        crate::runtime::set_profile_control_mode(
            &self.runtimes,
            &self.events,
            profile_id,
            flowdock_domain::ControlMode::AgentManaged,
            None,
        )?;
        self.queue.release_hold(profile_id);
        let _ = self.refresh_session(profile_id).await;
        self.notify_change();
        Ok(())
    }

    pub async fn stop_chrome(&self, profile_id: &str) -> Result<(), FlowDockError> {
        let udir = self.data_dir.join("profiles").join(profile_id);
        stop_chrome_for_profile(&self.store, &self.runtimes, &self.events, profile_id, &udir).await
    }

    pub async fn focus_chrome(&self, profile_id: &str) -> Result<(), FlowDockError> {
        let chrome = {
            let mut map = self.runtimes.lock().unwrap();
            let rt = map
                .get_mut(profile_id)
                .ok_or_else(|| FlowDockError::chrome("Chrome is not running"))?;
            rt.parked = false;
            match &rt.chrome {
                Some(ActiveChrome::Control(s)) => ActiveChrome::Control(s.clone()),
                Some(ActiveChrome::Plain(p)) => ActiveChrome::Plain(p.clone()),
                Some(ActiveChrome::Cef { client, view_mode }) => ActiveChrome::Cef {
                    client: client.clone(),
                    view_mode: *view_mode,
                },
                None => return Err(FlowDockError::chrome("Chrome is not running")),
            }
        };
        match chrome {
            ActiveChrome::Control(s) => {
                let g = s.lock().await;
                g.focus().await?;
            }
            ActiveChrome::Plain(p) => {
                let g = p.lock().await;
                let _ = g.focus().await?;
            }
            ActiveChrome::Cef { client, .. } => {
                client.focus(profile_id)?;
            }
        }
        self.notify_change();
        Ok(())
    }

    pub fn park_chrome(&self, profile_id: &str) -> Result<(), FlowDockError> {
        let sess = {
            let mut map = self.runtimes.lock().unwrap();
            let rt = map
                .get_mut(profile_id)
                .ok_or_else(|| FlowDockError::chrome("Chrome is not running"))?;
            rt.parked = true;
            match &rt.chrome {
                Some(ActiveChrome::Control(s)) => Some(s.clone()),
                _ => None,
            }
        };
        if let Some(s) = sess {
            tokio::spawn(async move {
                let g = s.lock().await;
                let _ = g.park().await;
            });
        }
        self.notify_change();
        Ok(())
    }

    pub async fn open_url(
        &self,
        profile_id: &str,
        url: &str,
        new_tab: bool,
    ) -> Result<(), FlowDockError> {
        let target = {
            let map = self.runtimes.lock().unwrap();
            match map.get(profile_id).and_then(|r| r.chrome.as_ref()) {
                Some(ActiveChrome::Control(s)) => ActiveChrome::Control(s.clone()),
                Some(ActiveChrome::Cef { client, view_mode }) => ActiveChrome::Cef {
                    client: client.clone(),
                    view_mode: *view_mode,
                },
                _ => return Err(FlowDockError::chrome("Controlled browser not running")),
            }
        };
        match target {
            ActiveChrome::Control(sess) => {
                let g = sess.lock().await;
                g.open_url(url, new_tab).await?;
            }
            ActiveChrome::Cef { client, .. } => {
                client.navigate(profile_id, url)?;
            }
            ActiveChrome::Plain(_) => {
                return Err(FlowDockError::chrome("Plain browser cannot be navigated remotely"))
            }
        }
        self.notify_change();
        Ok(())
    }

    pub async fn activate_tab(&self, profile_id: &str, tab_id: &str) -> Result<(), FlowDockError> {
        let sess = {
            let map = self.runtimes.lock().unwrap();
            match map.get(profile_id).and_then(|r| r.chrome.as_ref()) {
                Some(ActiveChrome::Control(s)) => s.clone(),
                _ => return Err(FlowDockError::chrome("Controlled Chrome not running")),
            }
        };
        let g = sess.lock().await;
        g.activate_tab(tab_id).await?;
        self.notify_change();
        Ok(())
    }

    pub async fn close_tab(&self, profile_id: &str, tab_id: &str) -> Result<(), FlowDockError> {
        let sess = {
            let map = self.runtimes.lock().unwrap();
            match map.get(profile_id).and_then(|r| r.chrome.as_ref()) {
                Some(ActiveChrome::Control(s)) => s.clone(),
                _ => return Err(FlowDockError::chrome("Controlled Chrome not running")),
            }
        };
        let g = sess.lock().await;
        g.close_tab(tab_id).await?;
        self.notify_change();
        Ok(())
    }

    pub async fn refresh_session(&self, profile_id: &str) -> Result<SessionState, FlowDockError> {
        let udir = self.data_dir.join("profiles").join(profile_id);
        refresh_profile_session(&self.store, &self.runtimes, &self.events, profile_id, &udir).await
    }

    pub async fn capture_frame(&self, profile_id: &str) -> Option<FrameSnapshot> {
        capture_profile_frame(&self.runtimes, &self.events, profile_id).await
    }

    pub async fn send_input(&self, profile_id: &str, input: LiveInput) -> Result<(), FlowDockError> {
        let is_human_mode = {
            let map = self.runtimes.lock().unwrap();
            map.get(profile_id)
                .is_some_and(|r| r.control_mode != flowdock_domain::ControlMode::AgentManaged)
        };
        if !is_human_mode && self.queue.view().active.contains_key(profile_id) {
            return Err(FlowDockError::conflict("Profile is busy executing a job — click Take Over first"));
        }
        send_profile_input(&self.runtimes, profile_id, &input).await
    }

    pub fn add_batch_jobs(&self, input: BatchJobInput) -> Result<Vec<Job>, FlowDockError> {
        if matches!(input.mode, JobMode::VideoExtend | JobMode::VideoEdit) {
            return Err(FlowDockError::validation(
                "Video extend/edit is not yet supported in this build",
            ));
        }
        if input.profile_ids.is_empty() {
            return Err(FlowDockError::validation("Select at least one profile"));
        }
        let prompts: Vec<String> = input
            .prompts
            .into_iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty() && !p.starts_with('#'))
            .collect();
        if prompts.is_empty() {
            return Err(FlowDockError::validation("Enter at least one prompt"));
        }
        let batch_id = Uuid::new_v4().to_string();
        let mut new_jobs = Vec::new();
        for prompt in prompts {
            let spec = validate_spec(&JobSpec {
                mode: input.mode,
                prompt,
                model: input.model.clone(),
                aspect: input.aspect.clone(),
                count: input.count,
                resolution: input.resolution.clone(),
                duration_sec: input.duration_sec,
                start_image: input.start_image.clone(),
                end_image: input.end_image.clone(),
                ref_images: input.ref_images.clone(),
                characters: input.characters.clone(),
                source: None,
                upscale_to: None,
                edit_video: input.edit_video.clone(),
            })
            .map_err(|errs| {
                FlowDockError::with_fields(
                    flowdock_domain::ErrorCode::Validation,
                    "Invalid job spec",
                    errs,
                )
            })?;

            let estimate = estimate_credits(&spec);
            if input.distribute == "each" {
                for pid in &input.profile_ids {
                    new_jobs.push(NewJob {
                        id: Uuid::new_v4().to_string(),
                        batch_id: batch_id.clone(),
                        profile_id: Some(pid.clone()),
                        pool: vec![pid.clone()],
                        pinned: true,
                        spec: spec.clone(),
                        estimate,
                        owner: "ui".into(),
                        turn_id: Some(batch_id.clone()),
                        idempotency_key: None,
                        request_hash: None,
                        parent_output_id: None,
                        origin: Some(input.origin.unwrap_or(JobOrigin::Studio)),
                        owner_label: None,
                        character_ids: spec.characters.clone(),
                    });
                }
            } else {
                new_jobs.push(NewJob {
                    id: Uuid::new_v4().to_string(),
                    batch_id: batch_id.clone(),
                    profile_id: None,
                    pool: input.profile_ids.clone(),
                    pinned: false,
                    spec,
                    estimate,
                    owner: "ui".into(),
                    turn_id: Some(batch_id.clone()),
                    idempotency_key: None,
                    request_hash: None,
                    parent_output_id: None,
                    origin: Some(input.origin.unwrap_or(JobOrigin::Studio)),
                    owner_label: None,
                    character_ids: None,
                });
            }
        }
        let ids: Vec<String> = new_jobs.iter().map(|j| j.id.clone()).collect();
        self.queue.enqueue(&new_jobs)?;
        self.notify_change();
        let mut out = Vec::new();
        for id in ids {
            if let Some(r) = self.store.get_job(&id)? {
                out.push(r.job);
            }
        }
        Ok(out)
    }

    pub fn follow_up_output_internal(
        &self,
        _job_id: &str,
        _index: u32,
        _kind: FollowUpKind,
        _prompt: &str,
        _owner: String,
        _idempotency_key: Option<String>,
        _key_id: Option<String>,
    ) -> Result<Job, FlowDockError> {
        Err(FlowDockError::validation(
            "Video extend/edit is not yet supported in this build",
        ))
    }

    pub fn upscale_output_internal(
        &self,
        job_id: &str,
        index: u32,
        owner: String,
        idempotency_key: Option<String>,
        key_id: Option<String>,
    ) -> Result<Job, FlowDockError> {
        self.upscale_output_internal_with_id(
            job_id,
            index,
            owner,
            idempotency_key,
            key_id,
            None,
            None,
        )
    }

    pub fn upscale_output_internal_with_id(
        &self,
        job_id: &str,
        index: u32,
        owner: String,
        idempotency_key: Option<String>,
        key_id: Option<String>,
        forced_job_id: Option<String>,
        request_hash: Option<String>,
    ) -> Result<Job, FlowDockError> {
        let parent = self
            .store
            .get_job(job_id)?
            .ok_or_else(|| FlowDockError::not_found("Parent job not found"))?;
        let refs = parent
            .flow_refs
            .ok_or_else(|| FlowDockError::validation("Parent job has no Flow references"))?;
        let output_ref = refs
            .outputs
            .get(index as usize)
            .ok_or_else(|| FlowDockError::not_found("Output index missing"))?;
        let item_id = output_ref
            .item_id
            .clone()
            .ok_or_else(|| FlowDockError::validation("Output has no Flow item ID"))?;
        let target = if parent.job.spec.model.starts_with("omni") {
            UpscaleTarget::P720
        } else {
            UpscaleTarget::P1080
        };
        let spec = validate_spec(&JobSpec {
            mode: JobMode::VideoUpscale,
            prompt: parent.job.spec.prompt.clone(),
            model: parent.job.spec.model.clone(),
            aspect: parent.job.spec.aspect.clone(),
            count: 1,
            resolution: None,
            duration_sec: None,
            start_image: None,
            end_image: None,
            ref_images: None,
            characters: None,
            source: Some(flowdock_domain::UpscaleSource {
                job_id: parent.job.id.clone(),
                index,
                media_id: output_ref.media_id.clone(),
                item_id,
                project_id: refs.project_id,
                scene_id: None,
            }),
            upscale_to: Some(target),
            edit_video: None,
        })
        .map_err(|_| FlowDockError::validation("Output cannot be upscaled"))?;

        let new_id = forced_job_id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let pid = parent
            .job
            .profile_id
            .clone()
            .ok_or_else(|| FlowDockError::validation("Parent job profile missing"))?;
        let estimate = estimate_credits(&spec);
        self.queue.enqueue(&[NewJob {
            id: new_id.clone(),
            batch_id: Uuid::new_v4().to_string(),
            profile_id: Some(pid.clone()),
            pool: vec![pid],
            pinned: true,
            spec,
            estimate,
            owner,
            turn_id: None,
            idempotency_key,
            request_hash,
            parent_output_id: parent.job.outputs.get(index as usize).map(|o| o.id.clone()),
            origin: Some(JobOrigin::Studio),
            owner_label: key_id,
            character_ids: None,
        }])?;
        self.notify_change();
        Ok(self.store.get_job(&new_id)?.unwrap().job)
    }

    pub fn stage_local_file(&self, file_path: &Path) -> Result<AssetRecord, FlowDockError> {
        let data = std::fs::read(file_path)
            .map_err(|e| FlowDockError::validation(format!("Cannot read file: {e}")))?;
        let name = file_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        stage_bytes_asset(
            &self.store,
            &self.data_dir.join("assets"),
            &name,
            &data,
            "ui",
            true,
        )
    }

    pub fn stage_base64_asset(
        &self,
        name: &str,
        data_base64: &str,
    ) -> Result<AssetRecord, FlowDockError> {
        use base64::Engine as _;
        let data = base64::engine::general_purpose::STANDARD
            .decode(data_base64.trim())
            .map_err(|e| FlowDockError::validation(format!("Invalid base64 image data: {e}")))?;
        let clean_name = if name.trim().is_empty() {
            "image.png"
        } else {
            name.trim()
        };
        stage_bytes_asset(
            &self.store,
            &self.data_dir.join("assets"),
            clean_name,
            &data,
            "ui",
            true,
        )
    }

    pub async fn extract_output_last_frame(
        &self,
        output_id: &str,
    ) -> Result<AssetRecord, FlowDockError> {
        let out = self
            .store
            .get_output(output_id)?
            .ok_or_else(|| FlowDockError::not_found("Output not found"))?;
        let tmp = self
            .data_dir
            .join("uploads")
            .join(format!("{}.jpg", Uuid::new_v4()));
        if let Some(p) = tmp.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        extract_last_frame(Path::new(&out.local_path), &tmp, FrameFormat::Jpeg)
            .await
            .map_err(|e| FlowDockError::internal(e.to_string()))?;
        let data = std::fs::read(&tmp).map_err(|e| FlowDockError::internal(e.to_string()))?;
        let _ = std::fs::remove_file(&tmp);
        stage_bytes_asset(
            &self.store,
            &self.data_dir.join("assets"),
            "last-frame.jpg",
            &data,
            "ui",
            true,
        )
    }

    pub async fn clean_output_logo(&self, output_id: &str) -> Result<(), FlowDockError> {
        let out = self
            .store
            .get_output(output_id)?
            .ok_or_else(|| FlowDockError::not_found("Output not found"))?;
        let path = PathBuf::from(&out.local_path);
        let res = if out.kind == FlowKind::Image {
            self.logo_processor.process_image(&path, &out.mime).await
        } else {
            self.logo_processor.process_video(&path).await
        };
        match res {
            Ok(clean) => {
                self.store.set_output_logo(
                    output_id,
                    Some(LogoState::Removed),
                    None,
                    true,
                    clean.original_backup.to_str(),
                )?;
                self.store.update_output_file_meta(
                    output_id,
                    clean.cleaned_bytes,
                    &clean.sha256,
                )?;
            }
            Err(e) => {
                self.store.set_output_logo(
                    output_id,
                    Some(LogoState::Failed),
                    Some(&e.to_string()),
                    false,
                    None,
                )?;
            }
        }
        self.notify_change();
        Ok(())
    }

    pub fn save_character(
        &self,
        input: CharacterInput,
        id: Option<String>,
    ) -> Result<Character, FlowDockError> {
        let portrait = input
            .portrait
            .ok_or_else(|| FlowDockError::validation("Portrait asset is required"))?;
        let now = chrono::Utc::now().timestamp_millis();
        let char_id = id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let existing = self.store.get_character(&char_id)?;
        let hash = character_hash(
            &input.name,
            &input.personality,
            &portrait,
            input.body.as_deref(),
            &input.voice,
        );
        let portrait_path = self
            .store
            .get_asset(&portrait)
            .ok()
            .flatten()
            .map(|a| a.local_path);
        let ch = Character {
            id: char_id,
            name: input.name,
            personality: input.personality,
            portrait_token: portrait,
            portrait_path,
            body_token: input.body,
            voice: input.voice,
            content_hash: hash,
            created_at: existing.map(|e| e.created_at).unwrap_or(now),
            updated_at: now,
        };
        self.store.save_character(&ch)?;
        self.notify_change();
        Ok(ch)
    }

    pub fn delete_character(&self, id: &str) -> Result<(), FlowDockError> {
        self.store
            .delete_character(id, chrono::Utc::now().timestamp_millis())?;
        self.notify_change();
        Ok(())
    }

    pub fn sync_characters(
        &self,
        character_ids: Vec<String>,
        profile_ids: Vec<String>,
    ) -> Result<Vec<Job>, FlowDockError> {
        if character_ids.is_empty() || profile_ids.is_empty() {
            return Err(FlowDockError::validation(
                "Select characters and profiles to sync",
            ));
        }
        let batch_id = Uuid::new_v4().to_string();
        let mut jobs = Vec::new();
        for pid in profile_ids {
            jobs.push(NewJob {
                id: Uuid::new_v4().to_string(),
                batch_id: batch_id.clone(),
                profile_id: Some(pid.clone()),
                pool: vec![pid],
                pinned: true,
                spec: JobSpec {
                    mode: JobMode::CharacterSync,
                    prompt: "Sync characters".into(),
                    model: "nano-banana-2.1".into(),
                    aspect: "16:9".into(),
                    count: 1,
                    resolution: None,
                    duration_sec: None,
                    start_image: None,
                    end_image: None,
                    ref_images: None,
                    characters: Some(character_ids.clone()),
                    source: None,
                    upscale_to: None,
                    edit_video: None,
                },
                estimate: 0,
                owner: "ui".into(),
                turn_id: Some(batch_id.clone()),
                idempotency_key: None,
                request_hash: None,
                parent_output_id: None,
                origin: Some(JobOrigin::Sync),
                owner_label: None,
                character_ids: Some(character_ids.clone()),
            });
        }
        let ids: Vec<String> = jobs.iter().map(|j| j.id.clone()).collect();
        self.queue.enqueue(&jobs)?;
        self.notify_change();
        let mut out = Vec::new();
        for id in ids {
            if let Some(r) = self.store.get_job(&id)? {
                out.push(r.job);
            }
        }
        Ok(out)
    }

    pub fn update_settings(&self, next: Settings) -> Result<Settings, FlowDockError> {
        self.store.save_settings(&next)?;
        self.notify_change();
        Ok(next)
    }

    pub async fn set_api_server(
        self: &Arc<Self>,
        enabled: bool,
        port: u16,
    ) -> Result<ApiView, FlowDockError> {
        let mut settings = self.store.get_settings().unwrap_or_default();
        settings.api_enabled = enabled;
        settings.api_port = port;
        self.store.save_settings(&settings)?;

        let mut guard = self.api.lock().await;
        if enabled {
            if guard.is_none() {
                *guard = Some(ApiController::new(
                    self.clone(),
                    ApiServerConfig {
                        api_port: port,
                        remote_port: settings.remote_port,
                        version: self.version.clone(),
                        public_host: settings.remote_hostname.clone(),
                    },
                ));
            }
            if let Some(ctrl) = guard.as_mut() {
                ctrl.stop_local().await;
                ctrl.start_local(port).await.map_err(|e| {
                    FlowDockError::internal(format!("Failed to bind API port {port}: {e}"))
                })?;
            }
        } else {
            if let Some(ctrl) = guard.as_mut() {
                ctrl.stop().await;
            }
            self.tunnel.stop().await;
        }
        drop(guard);
        self.notify_change();
        Ok(self.api_view_sync(&settings))
    }

    pub fn create_api_key(&self, draft: ApiKeyDraft) -> Result<NewApiKeyResult, FlowDockError> {
        let key = new_api_key();
        let now = chrono::Utc::now().timestamp_millis();
        let rec = ApiKeyRecord {
            id: Uuid::new_v4().to_string(),
            name: draft.name,
            prefix: key_visible_prefix(&key),
            sha256: hash_api_key(&key),
            scopes: draft.scopes,
            daily_cap: draft.daily_cap,
            created_at: now,
            last_used_at: None,
            revoked_at: None,
            remote: draft.remote,
        };
        self.store.add_api_key(&rec)?;
        self.notify_change();
        Ok(NewApiKeyResult {
            key,
            view: rec.to_view(0),
        })
    }

    pub fn revoke_api_key(&self, id: &str) -> Result<(), FlowDockError> {
        self.store
            .revoke_api_key(id, chrono::Utc::now().timestamp_millis())?;
        self.notify_change();
        Ok(())
    }

    pub fn list_api_audit(&self) -> Result<Vec<ApiAuditRecord>, FlowDockError> {
        self.store
            .list_audit(200, chrono::Utc::now().timestamp_millis())
    }

    pub async fn set_remote_access(
        self: &Arc<Self>,
        mode: RemoteMode,
        hostname: Option<String>,
        token: Option<String>,
        port: Option<u16>,
    ) -> Result<ApiView, FlowDockError> {
        let mut settings = self.store.get_settings().unwrap_or_default();
        settings.remote_mode = mode;
        settings.remote_hostname = hostname.clone();
        if let Some(p) = port {
            settings.remote_port = p;
        }
        if let Some(tok) = token.as_deref()
            && !tok.trim().is_empty()
        {
            self.store.put_secret(
                "tunnel_token",
                tok.trim(),
                chrono::Utc::now().timestamp_millis(),
            )?;
        }
        self.store.save_settings(&settings)?;

        if mode == RemoteMode::Off || !settings.api_enabled {
            self.tunnel.stop().await;
            if let Some(ctrl) = self.api.lock().await.as_mut() {
                ctrl.stop_remote().await;
            }
        } else {
            let mut guard = self.api.lock().await;
            if guard.is_none() {
                *guard = Some(ApiController::new(
                    self.clone(),
                    ApiServerConfig {
                        api_port: settings.api_port,
                        remote_port: settings.remote_port,
                        version: self.version.clone(),
                        public_host: hostname.clone(),
                    },
                ));
            }
            if let Some(ctrl) = guard.as_mut() {
                ctrl.set_public_host(hostname.clone());
                let _ = ctrl
                    .start_remote(settings.remote_port, hostname.clone())
                    .await;
            }
            drop(guard);

            let run_mode = match mode {
                RemoteMode::Named => {
                    let h = hostname.clone().ok_or_else(|| {
                        FlowDockError::validation("Hostname required for named tunnel")
                    })?;
                    let tok = self
                        .store
                        .get_secret("tunnel_token")
                        .ok()
                        .flatten()
                        .ok_or_else(|| {
                            FlowDockError::validation("Tunnel token required for named tunnel")
                        })?;
                    TunnelRunMode::Named {
                        hostname: h,
                        token: tok,
                    }
                }
                _ => TunnelRunMode::Quick,
            };
            let binary_path = flowdock_api::tunnel::resolve_cloudflared_binary(&self.data_dir)
                .ok_or_else(|| {
                    FlowDockError::validation(
                        "cloudflared binary not found; install with `brew install cloudflared`",
                    )
                })?;
            let svc_host = self.clone();
            let host_hook: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |host: String| {
                if let Ok(guard) = svc_host.api.try_lock()
                    && let Some(ctrl) = guard.as_ref()
                {
                    ctrl.set_public_host(Some(host.clone()));
                }
                let mut s = svc_host.store.get_settings().unwrap_or_default();
                if s.remote_mode == RemoteMode::Quick {
                    s.remote_hostname = Some(host);
                    let _ = svc_host.store.save_settings(&s);
                }
                svc_host.notify_change();
            });
            self.tunnel
                .start_with_host_hook(
                    TunnelRunConfig {
                        mode: run_mode,
                        origin_port: settings.remote_port,
                        binary_path,
                        expected_sha256: None,
                    },
                    Some(host_hook),
                )
                .await
                .map_err(FlowDockError::internal)?;
        }
        self.notify_change();
        Ok(self.api_view_sync(&settings))
    }

    pub fn build_agent_guide(&self, port: u16, remote_url: Option<&str>) -> String {
        let remote_line = remote_url
            .map(|u| format!("\nRemote MCP URL: {u}/mcp\n"))
            .unwrap_or_default();
        format!(
            "# FlowDock Agent Guide ({version})\n\n\
             Local REST: http://127.0.0.1:{port}/v1\n\
             Local MCP:  http://127.0.0.1:{port}/mcp\n\
             OpenAPI:    http://127.0.0.1:{port}/v1/openapi.json{remote_line}\n\
             Send `Authorization: Bearer fsk_...` and `Idempotency-Key` on every credit-spending POST.\n",
            version = self.version
        )
    }
}

#[allow(dead_code)]
fn _keep_remote_state(_: RemoteState) {}
