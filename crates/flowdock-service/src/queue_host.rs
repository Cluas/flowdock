use crate::runtime::{
    close_resting_forwarder, launch_chrome_for_profile, stop_chrome_with_options, ActiveChrome,
    ProfileRuntime, ServiceEvent,
};
use async_trait::async_trait;
use flowdock_chrome::TabControl;
use flowdock_domain::{
    character_hash, sniff_media, variant_of, BindingState, CharacterBinding, ChromeMode,
    ChromeState, FlowKind, FlowRefs, JobMode, JobStage, LogoState, OutputLogoInfo, OutputVariant,
    SessionState, Settings, WaitMode,
};
use flowdock_flow::{
    daily_gate, download_signed, price_gate, CharacterBuild, DownloadOptions, DownloadResult,
    DriverAsset, DriverCharacter, DriverHooks, DriverJob, FlowDriver, FlowError, GateResult,
    LightMode, LightWatch, LightWatchHost, NetworkLease, ProjectPlan, QueueHost, ReadRoute,
    Readiness, RunOutcome, WatchTab,
};
use flowdock_media::logo::LogoProcessor;
use flowdock_media::probe::{probe_image, probe_video};
use flowdock_store::{JobPatch, JobRecord, OutputRecord, Store};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use uuid::Uuid;

pub struct ServiceQueueHost {
    pub store: Arc<Store>,
    pub runtimes: Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    pub events: broadcast::Sender<ServiceEvent>,
    pub data_dir: PathBuf,
    pub default_library_dir: PathBuf,
    pub logo_processor: Arc<LogoProcessor>,
}

impl ServiceQueueHost {
    fn profile_dir(&self, profile_id: &str) -> PathBuf {
        self.data_dir.join("profiles").join(profile_id)
    }

    fn library_dir(&self) -> PathBuf {
        let s = self.store.get_settings().unwrap_or_default();
        s.library_dir
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.default_library_dir.clone())
    }
}

#[async_trait]
impl QueueHost for ServiceQueueHost {
    fn settings(&self) -> Settings {
        self.store.get_settings().unwrap_or_default()
    }

    fn readiness(&self, profile_id: &str) -> Readiness {
        let Ok(Some(profile)) = self.store.get_profile(profile_id) else {
            return Readiness::NotReady {
                reason: "Profile missing".into(),
                can_start: false,
            };
        };
        if profile.session.state == SessionState::SignedOut {
            return Readiness::NotReady {
                reason: "Google session signed out".into(),
                can_start: false,
            };
        }
        let map = self.runtimes.lock().unwrap();
        let state = map
            .get(profile_id)
            .map(|r| r.state)
            .unwrap_or(ChromeState::Stopped);
        let mode = map.get(profile_id).and_then(|r| r.mode);
        let control_mode = map
            .get(profile_id)
            .map(|r| r.control_mode)
            .unwrap_or(flowdock_domain::ControlMode::AgentManaged);
        let probing_credits = map.get(profile_id).is_some_and(|r| r.probing_credits);
        drop(map);

        if probing_credits {
            return Readiness::NotReady {
                reason: "Checking account credits".into(),
                can_start: false,
            };
        }

        if control_mode != flowdock_domain::ControlMode::AgentManaged {
            return Readiness::NotReady {
                reason: "Paused for Human Takeover — click Hand Back to resume".into(),
                can_start: false,
            };
        }

        match (state, mode) {
            (ChromeState::Running, Some(ChromeMode::Control)) => Readiness::Ready,
            (ChromeState::Running, Some(ChromeMode::Plain)) => Readiness::NotReady {
                reason: "Plain Chrome open for sign-in".into(),
                can_start: false,
            },
            (ChromeState::Stopped | ChromeState::Error, _) => Readiness::NotReady {
                reason: "Chrome is stopped".into(),
                can_start: true,
            },
            _ => Readiness::NotReady {
                reason: "Chrome is transitioning".into(),
                can_start: false,
            },
        }
    }

    fn changed(&self) {
        let _ = self.events.send(ServiceEvent::SnapshotChanged);
    }

    async fn run_job(
        &self,
        profile_id: &str,
        job_rec: &JobRecord,
        no_light: bool,
        cancel_rx: tokio::sync::watch::Receiver<bool>,
    ) -> RunOutcome {
        let settings = self.settings();
        let Ok(Some(profile)) = self.store.get_profile(profile_id) else {
            return RunOutcome::Failed(FlowError::new(
                "Profile not found",
                flowdock_flow::FailureKind::Chrome,
                "profile_missing",
            ));
        };

        let user_data_dir = self.profile_dir(profile_id);
        let is_running = {
            let map = self.runtimes.lock().unwrap();
            map.get(profile_id)
                .is_some_and(|r| r.state == ChromeState::Running && r.mode == Some(ChromeMode::Control))
        };

        if !is_running {
            if !settings.auto_start_chrome {
                return RunOutcome::Failed(FlowError::new(
                    "Chrome is closed and auto-start is disabled",
                    flowdock_flow::FailureKind::Chrome,
                    "chrome_stopped",
                ));
            }
            if let Err(err) = launch_chrome_for_profile(
                &self.store,
                &self.runtimes,
                &self.events,
                &profile,
                &user_data_dir,
                ChromeMode::Control,
                "https://flow.google.com/",
                settings.park_chrome,
                settings.chrome_path.as_deref(),
                flowdock_domain::BrowserEngine::Chrome,
                None,
            )
            .await
            {
                return RunOutcome::Failed(FlowError::new(
                    err.to_string(),
                    flowdock_flow::FailureKind::Chrome,
                    "chrome_start_failed",
                ));
            }
        }

        let (sess_arc, forwarder_port) = {
            let mut map = self.runtimes.lock().unwrap();
            let Some(rt) = map.get_mut(profile_id) else {
                return RunOutcome::Failed(FlowError::new(
                    "Chrome runtime missing",
                    flowdock_flow::FailureKind::Chrome,
                    "chrome_missing",
                ));
            };
            rt.last_used_at = chrono::Utc::now().timestamp_millis();
            let sess = match &rt.chrome {
                Some(ActiveChrome::Control(s)) => s.clone(),
                _ => {
                    return RunOutcome::Failed(FlowError::new(
                        "Chrome not in control mode",
                        flowdock_flow::FailureKind::Chrome,
                        "chrome_plain",
                    ))
                }
            };
            let fport = rt.forwarder.as_ref().map(|f| f.port());
            (sess, fport)
        };

        let tab = {
            let guard = sess_arc.lock().await;
            match guard
                .work_tab(
                    |u| u.starts_with("https://flow.google.com"),
                    "https://flow.google.com/",
                )
                .await
            {
                Ok(ch) => Arc::new(TabControl::new(ch)),
                Err(e) => {
                    return RunOutcome::Failed(FlowError::new(
                        e.to_string(),
                        flowdock_flow::FailureKind::Chrome,
                        "work_tab_failed",
                    ));
                }
            }
        };

        let saved: HashSet<String> = self
            .store
            .list_outputs(400, None, None, false)
            .unwrap_or_default()
            .into_iter()
            .filter(|o| {
                o.job_id == job_rec.job.id && std::path::Path::new(&o.local_path).exists()
            })
            .map(|o| o.media_id)
            .collect();

        let project_plan = if let Some(src) = &job_rec.job.spec.source {
            ProjectPlan::Source {
                project_id: src.project_id.clone(),
            }
        } else {
            let today_prefix = chrono::Local::now().format("%Y-%m-%d").to_string();
            let existing = self
                .store
                .get_meta(&format!("flow_project:{profile_id}"))
                .ok()
                .flatten();
            ProjectPlan::Work {
                use_id: existing,
                title: format!("FlowDock {today_prefix}"),
            }
        };

        let chars = self.build_driver_characters(profile_id, &job_rec.job.spec);
        let lib_dir = self.library_dir();
        let _ = std::fs::create_dir_all(&lib_dir);
        let upload_dir = self.data_dir.join("uploads");
        let _ = std::fs::create_dir_all(&upload_dir);

        let hooks = Arc::new(ServiceDriverHooks {
            store: self.store.clone(),
            events: self.events.clone(),
            job_id: job_rec.job.id.clone(),
            profile_id: profile_id.to_string(),
            prompt: job_rec.job.spec.prompt.clone(),
            spec: job_rec.job.spec.clone(),
            settings: settings.clone(),
            library_dir: lib_dir.clone(),
            forwarder_port,
            logo_processor: self.logo_processor.clone(),
        });

        let mut driver = FlowDriver::new(
            tab.clone(),
            DriverJob {
                id: job_rec.job.id.clone(),
                spec: job_rec.job.spec.clone(),
                flow: job_rec.flow_refs.clone(),
                saved,
            },
            project_plan,
            None,
            "FlowDock Characters".to_string(),
            chars,
            upload_dir,
            settings.agree_image_rights,
            hooks,
        )
        .with_cancel(cancel_rx);

        let light_mode = match settings.wait_mode {
            WaitMode::Light => Some(LightMode::Light),
            WaitMode::Closed => Some(LightMode::Closed),
            WaitMode::Full => None,
        };
        if !no_light
            && let Some(lm) = light_mode
        {
            let watch_tab = Arc::new(ServiceWatchTab(tab.clone()));
            let light = LightWatch::new(
                lm,
                job_rec.job.spec.clone(),
                watch_tab,
                Arc::new(ServiceLightHost {
                    store: self.store.clone(),
                    runtimes: self.runtimes.clone(),
                    events: self.events.clone(),
                    profile_id: profile_id.to_string(),
                    user_data_dir: user_data_dir.clone(),
                    job_id: job_rec.job.id.clone(),
                    forwarder_port,
                    accepted_at: job_rec
                        .job
                        .submitted_at
                        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis()),
                }),
            );
            driver = driver.with_light_watch(light);
        }

        let res = match driver.run().await {
            Ok(()) => RunOutcome::Done { note: None },
            Err(err) => {
                if err.code == "cancelled" {
                    RunOutcome::Cancelled
                } else {
                    if matches!(
                        err.kind,
                        flowdock_flow::FailureKind::SignedOut
                            | flowdock_flow::FailureKind::Unusual
                            | flowdock_flow::FailureKind::Consent
                    ) {
                        if err.kind == flowdock_flow::FailureKind::SignedOut {
                            let _ = self.store.set_session(
                                profile_id,
                                SessionState::SignedOut,
                                chrono::Utc::now().timestamp_millis(),
                            );
                        }
                        let _ = crate::runtime::set_profile_control_mode(
                            &self.runtimes,
                            &self.events,
                            profile_id,
                            flowdock_domain::ControlMode::NeedsHuman,
                            Some(err.message.clone()),
                        );
                    }
                    RunOutcome::Failed(err)
                }
            }
        };

        {
            let mut map = self.runtimes.lock().unwrap();
            if let Some(rt) = map.get_mut(profile_id) {
                rt.last_used_at = chrono::Utc::now().timestamp_millis();
                rt.resting = false;
            }
        }
        close_resting_forwarder(&self.runtimes, profile_id).await;
        res
    }
}

impl ServiceQueueHost {
    fn build_driver_characters(
        &self,
        profile_id: &str,
        spec: &flowdock_domain::JobSpec,
    ) -> Vec<DriverCharacter> {
        let Some(ids) = &spec.characters else {
            return Vec::new();
        };
        let bindings = self
            .store
            .list_character_bindings(None, Some(profile_id))
            .unwrap_or_default();
        let mut out = Vec::new();
        for cid in ids {
            let Ok(Some(ch)) = self.store.get_character(cid) else {
                continue;
            };
            let hash = character_hash(
                &ch.name,
                &ch.personality,
                &ch.portrait_token,
                ch.body_token.as_deref(),
                &ch.voice,
            );
            let binding = bindings.iter().find(|b| &b.character_id == cid);
            let flow_ref = binding
                .filter(|b| b.state == BindingState::Ready && b.content_hash == hash)
                .and_then(|b| b.flow_character_id.clone());
            let stale_ref = binding
                .filter(|b| b.state == BindingState::Stale)
                .and_then(|b| b.flow_character_id.clone());
            let portrait_path = self
                .store
                .get_asset(&ch.portrait_token)
                .ok()
                .flatten()
                .map(|a| PathBuf::from(a.local_path))
                .unwrap_or_default();
            out.push(DriverCharacter {
                id: ch.id,
                name: ch.name.clone(),
                flow_ref,
                stale_ref,
                resume_ref: None,
                build: CharacterBuild {
                    name: ch.name,
                    personality: ch.personality,
                    portrait_file: portrait_path,
                    voice: ch.voice,
                },
            });
        }
        out
    }
}

struct ServiceWatchTab(Arc<flowdock_chrome::TabControl>);

#[async_trait]
impl WatchTab for ServiceWatchTab {
    fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    async fn evaluate(&self, expression: &str) -> Result<serde_json::Value, FlowError> {
        self.0.evaluate(expression).await.map_err(|e| {
            FlowError::new(
                e.to_string(),
                flowdock_flow::FailureKind::Transient,
                "tab_eval_failed",
            )
        })
    }

    async fn navigate(&self, url: &str) -> Result<(), FlowError> {
        self.0.navigate(url, flowdock_chrome::NAV_REPLY_MS).await.map_err(|e| {
            FlowError::new(
                e.to_string(),
                flowdock_flow::FailureKind::Transient,
                "tab_nav_failed",
            )
        })
    }
}

struct ServiceNetworkLease {
    route: ReadRoute,
    port: Option<u16>,
    runtimes: Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    profile_id: String,
}

impl NetworkLease for ServiceNetworkLease {
    fn route(&self) -> ReadRoute {
        self.route
    }

    fn port(&self) -> Option<u16> {
        self.port
    }

    fn taken_over(&self) -> bool {
        let map = self.runtimes.lock().unwrap();
        map.get(&self.profile_id)
            .is_some_and(|r| r.state == ChromeState::Running && !r.resting)
    }

    fn release(&self) {
        let mut map = self.runtimes.lock().unwrap();
        if let Some(rt) = map.get_mut(&self.profile_id) {
            rt.resting = false;
        }
    }
}

struct ServiceLightHost {
    store: Arc<Store>,
    runtimes: Arc<Mutex<HashMap<String, ProfileRuntime>>>,
    events: broadcast::Sender<ServiceEvent>,
    profile_id: String,
    user_data_dir: PathBuf,
    job_id: String,
    forwarder_port: Option<u16>,
    accepted_at: i64,
}

#[async_trait]
impl LightWatchHost for ServiceLightHost {
    fn lease(&self) -> Option<Arc<dyn NetworkLease>> {
        let route = match self.forwarder_port {
            Some(p) => ReadRoute::Proxied { port: p },
            None => ReadRoute::Direct,
        };
        Some(Arc::new(ServiceNetworkLease {
            route,
            port: self.forwarder_port,
            runtimes: self.runtimes.clone(),
            profile_id: self.profile_id.clone(),
        }))
    }

    async fn close_chrome(&self) -> bool {
        {
            let mut map = self.runtimes.lock().unwrap();
            if let Some(rt) = map.get_mut(&self.profile_id) {
                rt.resting = true;
            }
        }
        stop_chrome_with_options(
            &self.store,
            &self.runtimes,
            &self.events,
            &self.profile_id,
            &self.user_data_dir,
            true,
        )
        .await
        .is_ok()
    }

    fn enabled(&self) -> bool {
        self.store
            .get_settings()
            .map(|s| s.wait_mode != WaitMode::Full)
            .unwrap_or(false)
    }

    fn accepted_at(&self) -> i64 {
        self.accepted_at
    }

    fn note(&self, text: &str) {
        let now = chrono::Utc::now().timestamp_millis();
        let _ = self.store.update_job(
            &self.job_id,
            &JobPatch {
                note: Some(Some(text.to_string())),
                updated_at: now,
                ..Default::default()
            },
        );
        let _ = self.events.send(ServiceEvent::SnapshotChanged);
    }
}

struct ServiceDriverHooks {
    store: Arc<Store>,
    events: broadcast::Sender<ServiceEvent>,
    job_id: String,
    profile_id: String,
    prompt: String,
    spec: flowdock_domain::JobSpec,
    settings: Settings,
    library_dir: PathBuf,
    forwarder_port: Option<u16>,
    logo_processor: Arc<LogoProcessor>,
}

#[async_trait]
impl DriverHooks for ServiceDriverHooks {
    fn stage(&self, stage: JobStage, note: Option<&str>) {
        let now = chrono::Utc::now().timestamp_millis();
        let _ = self.store.update_job(
            &self.job_id,
            &JobPatch {
                stage: Some(Some(stage)),
                note: note.map(|n| Some(n.to_string())),
                updated_at: now,
                ..Default::default()
            },
        );
        let _ = self.events.send(ServiceEvent::SnapshotChanged);
    }

    fn project_ready(&self, id: &str, is_store: bool, _created: bool, _title: Option<&str>) {
        let key = if is_store {
            format!("flow_store_project:{}", self.profile_id)
        } else {
            format!("flow_project:{}", self.profile_id)
        };
        let _ = self.store.set_meta(&key, id);
    }

    fn project_broken(&self, _id: &str) {
        let _ = self
            .store
            .set_meta(&format!("flow_project:{}", self.profile_id), "");
    }

    fn character_created(&self, character_id: &str, flow_ref: &str, store_project_id: &str) {
        if let Ok(Some(ch)) = self.store.get_character(character_id) {
            let hash = character_hash(
                &ch.name,
                &ch.personality,
                &ch.portrait_token,
                ch.body_token.as_deref(),
                &ch.voice,
            );
            let _ = self.store.put_character_binding(
                &CharacterBinding {
                    character_id: character_id.to_string(),
                    profile_id: self.profile_id.clone(),
                    state: BindingState::Ready,
                    content_hash: hash,
                    flow_character_id: Some(flow_ref.to_string()),
                    flow_voice_id: None,
                    error: None,
                },
                store_project_id,
                chrono::Utc::now().timestamp_millis(),
            );
        }
    }

    fn character_built(&self, character_id: &str, flow_ref: &str, store_project_id: &str) {
        self.character_created(character_id, flow_ref, store_project_id);
    }

    fn character_failed(&self, character_id: &str, error: &str) {
        if let Ok(Some(ch)) = self.store.get_character(character_id) {
            let hash = character_hash(
                &ch.name,
                &ch.personality,
                &ch.portrait_token,
                ch.body_token.as_deref(),
                &ch.voice,
            );
            let _ = self.store.put_character_binding(
                &CharacterBinding {
                    character_id: character_id.to_string(),
                    profile_id: self.profile_id.clone(),
                    state: BindingState::Failed,
                    content_hash: hash,
                    flow_character_id: None,
                    flow_voice_id: None,
                    error: Some(error.to_string()),
                },
                "",
                chrono::Utc::now().timestamp_millis(),
            );
        }
    }

    fn credits(&self, n: i64) {
        let _ = self
            .store
            .set_flow_credits(&self.profile_id, n, chrono::Utc::now().timestamp_millis());
        let _ = self.events.send(ServiceEvent::SnapshotChanged);
    }

    fn pressing(&self, price: i64) {
        let now = chrono::Utc::now().timestamp_millis();
        let _ = self.store.update_job(
            &self.job_id,
            &JobPatch {
                price: Some(Some(price)),
                pressed_at: Some(Some(now)),
                updated_at: now,
                ..Default::default()
            },
        );
    }

    fn submitted(&self, refs: &FlowRefs, credits_after: Option<i64>) {
        let now = chrono::Utc::now().timestamp_millis();
        let charged = self
            .store
            .get_job(&self.job_id)
            .ok()
            .flatten()
            .and_then(|r| r.job.price)
            .unwrap_or_else(|| flowdock_domain::estimate_credits(&self.spec));
        let _ = self.store.update_job(
            &self.job_id,
            &JobPatch {
                flow_refs: Some(Some(refs.clone())),
                charged: Some(Some(charged)),
                credits_after: Some(credits_after),
                submitted_at: Some(Some(now)),
                updated_at: now,
                ..Default::default()
            },
        );
        let _ = self.events.send(ServiceEvent::SnapshotChanged);
    }

    fn output(&self, index: u32, media_id: &str, result: &DownloadResult) {
        let now = chrono::Utc::now().timestamp_millis();
        let path = &result.file;
        let (mut width, mut height, mut duration_ms) = (None, None, None);
        if result.kind == FlowKind::Image {
            if let Ok(meta) = probe_image(path) {
                width = Some(meta.width);
                height = Some(meta.height);
            }
        } else if let Ok(meta) = futures_probe_video_sync(path) {
            width = Some(meta.width);
            height = Some(meta.height);
            duration_ms = Some(meta.duration_ms);
        }

        let (logo_state, logo_note, has_original, original_path, final_bytes, final_sha256) =
            if self.settings.remove_logo && self.logo_processor.is_available() {
                let res = tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(async {
                        if result.kind == FlowKind::Image {
                            self.logo_processor.process_image(path, &result.mime).await
                        } else {
                            self.logo_processor.process_video(path).await
                        }
                    })
                });
                match res {
                    Ok(clean) => (
                        Some(LogoState::Removed),
                        None,
                        true,
                        Some(clean.original_backup.to_string_lossy().to_string()),
                        clean.cleaned_bytes,
                        clean.sha256,
                    ),
                    Err(e) => (
                        Some(LogoState::Failed),
                        Some(e.to_string()),
                        false,
                        None,
                        result.bytes,
                        result.sha256.clone(),
                    ),
                }
            } else {
                (None, None, false, None, result.bytes, result.sha256.clone())
            };

        let out_id = Uuid::new_v4().to_string();
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("output-{index}.{}", result.ext));

        let follow_ups = Some(flowdock_domain::FollowUps {
            extend: result.kind == FlowKind::Video,
            edit: true,
            upscale: if result.kind == FlowKind::Video {
                Some(if self.spec.model.starts_with("omni") {
                    flowdock_domain::UpscaleTarget::P720
                } else {
                    flowdock_domain::UpscaleTarget::P1080
                })
            } else {
                None
            },
        });
        let project_id = self
            .store
            .get_job(&self.job_id)
            .ok()
            .flatten()
            .and_then(|j| j.flow_refs.map(|r| r.project_id));

        let has_alpha = if result.kind == flowdock_domain::FlowKind::Image {
            flowdock_media::image_has_transparent_pixels(&path)
        } else {
            false
        };

        let rec = OutputRecord {
            id: out_id,
            job_id: self.job_id.clone(),
            index,
            kind: result.kind,
            name: file_name,
            local_path: path.to_string_lossy().to_string(),
            bytes: final_bytes,
            sha256: final_sha256,
            mime: result.mime.to_string(),
            media_id: media_id.to_string(),
            created_at: now,
            project_id,
            width,
            height,
            duration_ms,
            variant: variant_of(&self.spec),
            favorite: false,
            deleted_at: None,
            logo_state,
            logo_note,
            has_original,
            original_path,
            in_flow: true,
            follow_ups,
            has_alpha,
        };
        let _ = self.store.insert_output(&rec);
        let _ = self.events.send(ServiceEvent::SnapshotChanged);
    }

    fn check_price(
        &self,
        live: Option<i64>,
        estimate: i64,
        fixed: Option<(i64, &str)>,
    ) -> GateResult {
        let g = price_gate(
            live,
            estimate,
            self.settings.job_credit_cap,
            flowdock_domain::kind_of(self.spec.mode),
            fixed,
        );
        if let GateResult::Ok { price } = g {
            let day_start = chrono::Local::now()
                .date_naive()
                .and_hms_opt(0, 0, 0)
                .map(|dt| dt.and_local_timezone(chrono::Local).unwrap().timestamp_millis())
                .unwrap_or(0);
            let spent: i64 = self
                .store
                .load_jobs(400, None)
                .map(|p| {
                    p.jobs
                        .into_iter()
                        .filter(|j| {
                            j.profile_id.as_deref() == Some(&self.profile_id)
                                && j.submitted_at.is_some_and(|t| t >= day_start)
                        })
                        .filter_map(|j| j.charged)
                        .sum()
                })
                .unwrap_or(0);
            return daily_gate(spent, price, self.settings.daily_credit_cap);
        }
        g
    }

    fn asset(&self, token: &str) -> Option<DriverAsset> {
        let a = self.store.get_asset(token).ok().flatten()?;
        let p = PathBuf::from(&a.local_path);
        let ext = p
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_else(|| "bin".to_string());
        Some(DriverAsset {
            file: p,
            ext,
            kind: a.kind,
            rights_confirmed: a.rights_confirmed_at.is_some(),
        })
    }

    fn dest_base(&self, index: u32) -> PathBuf {
        let short_id = self.job_id.replace('-', "");
        let slug: String = self
            .prompt
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == ' ')
            .take(32)
            .collect::<String>()
            .trim()
            .replace(' ', "-")
            .to_lowercase();
        let slug = if slug.is_empty() { "flow".to_string() } else { slug };
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M");
        let name = format!("{stamp}_{slug}_{}-{index}", &short_id[..8.min(short_id.len())]);
        self.library_dir.join(name)
    }

    async fn download(&self, url: &str, dest_base: &PathBuf) -> Result<DownloadResult, FlowError> {
        download_signed(
            url,
            dest_base,
            DownloadOptions {
                proxy_port: self.forwarder_port,
                ..Default::default()
            },
        )
        .await
        .map_err(|e| {
            FlowError::new(
                e.to_string(),
                flowdock_flow::FailureKind::Transient,
                "download_failed",
            )
        })
    }
}

fn futures_probe_video_sync(path: &std::path::Path) -> Result<flowdock_media::probe::VideoMetadata, flowdock_media::MediaError> {
    tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(probe_video(path))
    })
}

pub fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

pub fn stage_bytes_asset(
    store: &Store,
    assets_dir: &PathBuf,
    name: &str,
    data: &[u8],
    owner: &str,
    rights_confirmed: bool,
) -> Result<flowdock_store::AssetRecord, flowdock_domain::FlowDockError> {
    let sniff = sniff_media(data)
        .ok_or_else(|| flowdock_domain::FlowDockError::validation("Unsupported media format"))?;
    std::fs::create_dir_all(assets_dir)
        .map_err(|e| flowdock_domain::FlowDockError::internal(e.to_string()))?;
    let mut h = Sha256::new();
    h.update(data);
    let token = hex::encode(h.finalize())[..32].to_string();
    let dest = assets_dir.join(format!("{token}.{}", sniff.ext));
    if !dest.exists() {
        std::fs::write(&dest, data)
            .map_err(|e| flowdock_domain::FlowDockError::internal(e.to_string()))?;
    }
    let now = chrono::Utc::now().timestamp_millis();
    let rec = flowdock_store::AssetRecord {
        token: token.clone(),
        name: name.to_string(),
        local_path: dest.to_string_lossy().to_string(),
        bytes: data.len() as u64,
        kind: sniff.kind,
        mime: Some(sniff.mime.to_string()),
        duration_ms: None,
        rights_confirmed_at: if rights_confirmed { Some(now) } else { None },
        source: owner.to_string(),
        created_at: now,
    };
    store.upsert_asset(&rec)?;
    store.add_asset_owner(&token, owner, now)?;
    Ok(rec)
}

#[allow(dead_code)]
fn _unused_output_logo_keep(_: OutputLogoInfo, _: OutputVariant, _: JobMode, _: i64) {}
