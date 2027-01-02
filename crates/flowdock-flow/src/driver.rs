use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{Datelike, TimeZone, Timelike};
use flowdock_chrome::{modifiers, ObservedResponse, TabControl};
use flowdock_domain::{
    estimate_credits, is_omni, kind_of, model_by_id, parse_prompt_segments, upscaled_media_id,
    FlowDockError, FlowKind, FlowOutputRef, FlowRefs, ImageSegmentBox, ImageUpscaleTarget,
    JobMode, JobSpec, JobStage, OutputVariant, PromptSegment, SegmentAction, SegmentEditSpec,
    TrackingMode, UpscaleSource, UpscaleTarget, MAX_ATTEMPTS,
};
use regex::Regex;
use serde_json::Value;
use thiserror::Error;

use crate::characters::{
    create_character, finish_character, insert_mention, rename_character, store_title_for,
    CharacterAct, CharacterBuild,
};
use crate::download::{is_allowed_media_url, save_media_bytes, DownloadResult};
use crate::lightwatch::{LightTemplateSink, LightWatch, WatchResult};
use crate::protocol::{
    asb_full, credits_from, describe_flow_error, extract_media, is_asb_url, is_batch_execute,
    is_failed_status, is_media_ready, is_submit_rpc, merge_media, parse_batch_execute,
    public_error, rpc_ids_of, scene_id_from, signed_urls, MediaState, RpcFrame, SignedKind,
    SignedUrls, STATUS_DONE, UPSCALE_RPC,
};
use crate::ui::{
    aspect_icon, menu_item_aspect, menu_item_extend, menu_item_image_upscale, menu_item_price,
    menu_item_upscale, probe_expression, radio_by_duration, radio_by_icon, radio_by_label,
    radio_by_thinking_level, ComposerState, Ctl, DialogButton, DialogState, DomMediaItem,
    EditViewState, MenuItemState, PageState, PickerOption, PickerState, Query, SegmentItemState,
    SegmentOverlayState, SettingsState, TimelineState,
};

pub const FLOW_ORIGIN: &str = "https://flow.google.com";

pub fn project_url(id: &str) -> String {
    format!("{FLOW_ORIGIN}/project/{id}")
}

pub fn edit_url(project_id: &str, item_id: &str) -> String {
    format!("{FLOW_ORIGIN}/project/{project_id}/edit/{item_id}")
}

pub fn scene_url(project_id: &str, scene_id: &str) -> String {
    format!("{FLOW_ORIGIN}/project/{project_id}/scene/{scene_id}")
}

static PROJECT_IN_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://flow\.google\.com/project/([0-9a-f-]{36})(?:[/?#]|$)").unwrap()
});
static SCENE_IN_URL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/scene/([0-9a-f-]{36})(?:[/?#]|$)").unwrap());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    SignedOut,
    Unusual,
    Consent,
    Quota,
    Chrome,
    Transient,
    Content,
    Price,
    Generation,
    Uncertain,
}

#[derive(Debug, Error, Clone)]
#[error("{message}")]
pub struct FlowError {
    pub message: String,
    pub kind: FailureKind,
    pub code: String,
}

impl FlowError {
    pub fn new(message: impl Into<String>, kind: FailureKind, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind,
            code: code.into(),
        }
    }

    pub fn ui_changed(what: &str) -> Self {
        Self::new(
            format!("Flow UI changed: {what}"),
            FailureKind::Transient,
            "ui_changed",
        )
    }
}

impl From<FlowDockError> for FlowError {
    fn from(e: FlowDockError) -> Self {
        Self::new(e.message, FailureKind::Transient, "internal")
    }
}

impl From<FlowError> for FlowDockError {
    fn from(e: FlowError) -> Self {
        FlowDockError::flow(e.message)
    }
}

pub const RETRY_DELAYS_MS: &[i64] = &[30_000, 120_000];
pub const COOLDOWN_MS: i64 = 120_000;
pub const QUOTA_COOLDOWN_MS: i64 = 60 * 60_000;
pub const STREAK_WINDOW_MS: i64 = 15 * 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobFailureAction {
    Requeue,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureDecision {
    pub job: JobFailureAction,
    pub keep_profile: bool,
    pub not_before: Option<i64>,
    pub count_attempt: bool,
    pub hold: Option<String>,
    pub cooldown_until: Option<i64>,
}

/// Failure policy matching `gflow4ai`:
/// - Before Flow accepts a job, transient failures can move to another profile.
/// - After Flow accepts a job (`submitted == true`), it stays on the same profile and is NEVER re-submitted.
/// - Three profile failures within 15 minutes hold the profile.
pub fn decide_failure(
    kind: FailureKind,
    submitted: bool,
    pinned: bool,
    attempts: u32,
    recent_profile_failures: &[i64],
    now: i64,
) -> FailureDecision {
    let next_delay = RETRY_DELAYS_MS[(attempts as usize).min(RETRY_DELAYS_MS.len() - 1)];
    let streak = recent_profile_failures
        .iter()
        .filter(|&&t| now - t < STREAK_WINDOW_MS)
        .count() as u32
        + 1;
    let keep = submitted || pinned;

    match kind {
        FailureKind::SignedOut => FailureDecision {
            job: JobFailureAction::Requeue,
            keep_profile: keep,
            not_before: None,
            count_attempt: false,
            hold: Some("Google signed out — sign in again and resume profile".into()),
            cooldown_until: None,
        },
        FailureKind::Unusual => FailureDecision {
            job: JobFailureAction::Requeue,
            keep_profile: keep,
            not_before: None,
            count_attempt: false,
            hold: Some("Google flagged unusual activity — inspect Flow and resume profile".into()),
            cooldown_until: None,
        },
        FailureKind::Consent => FailureDecision {
            job: JobFailureAction::Requeue,
            keep_profile: keep,
            not_before: None,
            count_attempt: false,
            hold: Some("Flow requested image-rights confirmation on this profile".into()),
            cooldown_until: None,
        },
        FailureKind::Quota => {
            if submitted {
                FailureDecision {
                    job: JobFailureAction::Fail,
                    keep_profile: keep,
                    not_before: None,
                    count_attempt: false,
                    hold: None,
                    cooldown_until: None,
                }
            } else {
                FailureDecision {
                    job: JobFailureAction::Requeue,
                    keep_profile: keep,
                    not_before: None,
                    count_attempt: false,
                    hold: None,
                    cooldown_until: Some(now + QUOTA_COOLDOWN_MS),
                }
            }
        }
        FailureKind::Content | FailureKind::Price | FailureKind::Generation => FailureDecision {
            job: JobFailureAction::Fail,
            keep_profile: keep,
            not_before: None,
            count_attempt: false,
            hold: None,
            cooldown_until: None,
        },
        FailureKind::Uncertain => FailureDecision {
            job: JobFailureAction::Fail,
            keep_profile: keep,
            not_before: None,
            count_attempt: false,
            hold: None,
            cooldown_until: Some(now + COOLDOWN_MS),
        },
        FailureKind::Chrome | FailureKind::Transient => {
            let hold = if streak >= MAX_ATTEMPTS {
                Some("3 failures within 15 minutes — profile paused for inspection".into())
            } else {
                None
            };
            let exhausted = attempts + 1 >= MAX_ATTEMPTS;
            FailureDecision {
                job: if exhausted {
                    JobFailureAction::Fail
                } else {
                    JobFailureAction::Requeue
                },
                keep_profile: keep,
                not_before: if exhausted {
                    None
                } else {
                    Some(now + next_delay)
                },
                count_attempt: true,
                cooldown_until: if hold.is_some() {
                    None
                } else {
                    Some(now + COOLDOWN_MS)
                },
                hold,
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateResult {
    Ok { price: i64 },
    Denied { code: &'static str, message: String },
}

/// Fail-closed credit cap gate before pressing generate.
pub fn price_gate(
    live: Option<i64>,
    estimate: i64,
    cap: i64,
    kind: FlowKind,
    fixed: Option<(i64, &str)>,
) -> GateResult {
    if live.is_none() {
        if let Some((price, label)) = fixed {
            if cap > 0 && price > cap {
                return GateResult::Denied {
                    code: "over_cap",
                    message: format!("{label} costs {price} credits, exceeding per-job cap {cap}"),
                };
            }
            return GateResult::Ok { price };
        }
        if kind == FlowKind::Image && estimate == 0 {
            return GateResult::Ok { price: 0 };
        }
        return GateResult::Denied {
            code: "price_unknown",
            message: "Could not read live Flow credit price — refused before generating".into(),
        };
    }
    let price = live.unwrap();
    if cap > 0 && price > cap {
        return GateResult::Denied {
            code: "over_cap",
            message: format!("Flow quoted {price} credits, exceeding per-job cap {cap}"),
        };
    }
    GateResult::Ok { price }
}

pub fn daily_gate(spent: i64, price: i64, cap: i64) -> GateResult {
    if cap > 0 && spent + price > cap {
        return GateResult::Denied {
            code: "daily_cap",
            message: format!(
                "Profile already spent {spent}/{cap} credits today — job requires {price}"
            ),
        };
    }
    GateResult::Ok { price }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryMode {
    Resume,
    Regenerate,
    Confirm,
    Blocked,
}

/// Never pay twice without explicit user confirmation.
pub fn retry_mode(
    flow: Option<&FlowRefs>,
    outputs_saved: usize,
    submit_uncertain: bool,
) -> RetryMode {
    if let Some(refs) = flow {
        if !refs.outputs.is_empty() {
            return if outputs_saved >= refs.outputs.len() {
                RetryMode::Confirm
            } else {
                RetryMode::Resume
            };
        }
    }
    if submit_uncertain {
        return RetryMode::Blocked;
    }
    RetryMode::Regenerate
}

pub fn agree_button_index(buttons: &[DialogButton]) -> Option<usize> {
    if buttons.len() != 2 {
        return None;
    }
    let primaries: Vec<usize> = buttons
        .iter()
        .enumerate()
        .filter(|(_, b)| b.primary)
        .map(|(i, _)| i)
        .collect();
    let pick = if primaries.len() == 1 { primaries[0] } else { 1 };
    if buttons[pick].ctl.disabled {
        None
    } else {
        Some(pick)
    }
}

pub fn slugify(text: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in text.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "flow".to_string()
    } else {
        trimmed
    }
}

pub fn variant_suffix(v: OutputVariant) -> &'static str {
    match v {
        OutputVariant::Original => "",
        OutputVariant::P1080 => "-1080p",
        OutputVariant::P720 => "-720p",
        OutputVariant::K2 => "-2k",
        OutputVariant::K4 => "-4k",
        OutputVariant::K8 => "-8k",
        OutputVariant::Extended => "-ext",
        OutputVariant::Edited => "-edit",
        OutputVariant::Transparent => "-alpha",
        OutputVariant::Layer => "-layer",
        OutputVariant::Removed => "-clean",
        OutputVariant::Recolored => "-color",
        OutputVariant::Transformed => "-move",
    }
}

pub fn output_file_name(
    created_at_ms: i64,
    prompt: &str,
    job_id: &str,
    index: u32,
    ext: &str,
    variant: OutputVariant,
) -> String {
    let dt = chrono::Utc
        .timestamp_millis_opt(created_at_ms)
        .single()
        .unwrap_or_else(chrono::Utc::now);
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute()
    );
    let short_id: String = job_id.chars().filter(|c| *c != '-').take(8).collect();
    let suffix = variant_suffix(variant);
    format!(
        "{stamp}_{}_{short_id}-{}{suffix}.{ext}",
        slugify(prompt, 40),
        index + 1
    )
}

pub fn upload_name(token: &str, ext: &str) -> String {
    let short: String = token.chars().take(12).collect();
    format!("fs-{short}.{ext}")
}

#[derive(Debug, Clone)]
pub struct DriverJob {
    pub id: String,
    pub spec: JobSpec,
    /// When `Some`, Flow already accepted this job — driver resumes waiting/downloading and NEVER re-submits.
    pub flow: Option<FlowRefs>,
    pub saved: HashSet<String>,
}

#[derive(Debug, Clone)]
pub struct DriverCharacter {
    pub id: String,
    pub name: String,
    pub flow_ref: Option<String>,
    pub stale_ref: Option<String>,
    pub resume_ref: Option<String>,
    pub build: CharacterBuild,
}

#[derive(Debug, Clone)]
pub struct DriverAsset {
    pub file: PathBuf,
    pub ext: String,
    pub kind: FlowKind,
    pub rights_confirmed: bool,
}

#[derive(Debug, Clone)]
pub enum ProjectPlan {
    Work {
        use_id: Option<String>,
        title: String,
    },
    Source {
        project_id: String,
    },
}

#[async_trait]
pub trait DriverHooks: Send + Sync {
    fn stage(&self, stage: JobStage, note: Option<&str>);
    fn project_ready(&self, id: &str, is_store: bool, created: bool, title: Option<&str>);
    fn project_broken(&self, id: &str);
    fn character_created(&self, character_id: &str, flow_ref: &str, store_project_id: &str);
    fn character_built(&self, character_id: &str, flow_ref: &str, store_project_id: &str);
    fn character_failed(&self, character_id: &str, error: &str);
    fn credits(&self, n: i64);
    fn pressing(&self, price: i64);
    fn submitted(&self, refs: &FlowRefs, credits_after: Option<i64>);
    fn output(&self, index: u32, media_id: &str, result: &DownloadResult);
    fn lost(&self, _media_ids: &[String], _total: usize) {}
    fn check_price(
        &self,
        live: Option<i64>,
        estimate: i64,
        fixed: Option<(i64, &str)>,
    ) -> GateResult;
    fn asset(&self, token: &str) -> Option<DriverAsset>;
    fn dest_base(&self, index: u32) -> PathBuf;
    async fn download(&self, url: &str, dest_base: &PathBuf) -> Result<DownloadResult, FlowError>;
}

#[derive(Debug, Clone, Copy)]
pub struct DriverTimeouts {
    pub open_ms: u64,
    pub page_ms: u64,
    pub ui_ms: u64,
    pub upload_ms: u64,
    pub submit_ms: u64,
    pub image_ms: u64,
    pub video_ms: u64,
    pub nudge_ms: u64,
    pub url_ms: u64,
    pub upscale_ms: u64,
}

impl Default for DriverTimeouts {
    fn default() -> Self {
        Self {
            open_ms: 45_000,
            page_ms: 60_000,
            ui_ms: 8_000,
            upload_ms: 120_000,
            submit_ms: 75_000,
            image_ms: 4 * 60_000,
            video_ms: 25 * 60_000,
            nudge_ms: 3 * 60_000,
            url_ms: 40_000,
            upscale_ms: 10 * 60_000,
        }
    }
}

enum SubmitOutcome {
    Classic(RpcFrame),
    Ultra(Vec<MediaState>),
}

struct FeedEntry {
    frames: Vec<RpcFrame>,
    body: String,
}

pub struct FlowDriver {
    tab: Arc<TabControl>,
    job: DriverJob,
    project: ProjectPlan,
    store_project_id: Mutex<Option<String>>,
    store_title: String,
    characters: Vec<DriverCharacter>,
    upload_dir: PathBuf,
    agree_image_rights: bool,
    timeouts: DriverTimeouts,
    hooks: Arc<dyn DriverHooks>,
    light: Option<tokio::sync::Mutex<LightWatch>>,
    light_sink: Option<LightTemplateSink>,
    cancel_rx: Option<tokio::sync::watch::Receiver<bool>>,
    feed: Arc<Mutex<Vec<FeedEntry>>>,
    requested: Arc<Mutex<Vec<Vec<String>>>>,
    webchannel_hits: Arc<Mutex<usize>>,
    observed_signed: Arc<Mutex<HashMap<String, (FlowKind, String)>>>,
    credits: Arc<Mutex<Option<i64>>>,
}

static FLOW_SIGNED_MEDIA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://flow-content\.google/(image|video)/([0-9a-f-]{36})\?").unwrap()
});

impl FlowDriver {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tab: Arc<TabControl>,
        job: DriverJob,
        project: ProjectPlan,
        store_project_id: Option<String>,
        store_title: String,
        characters: Vec<DriverCharacter>,
        upload_dir: PathBuf,
        agree_image_rights: bool,
        hooks: Arc<dyn DriverHooks>,
    ) -> Self {
        Self {
            tab,
            job,
            project,
            store_project_id: Mutex::new(store_project_id),
            store_title,
            characters,
            upload_dir,
            agree_image_rights,
            timeouts: DriverTimeouts::default(),
            hooks,
            light: None,
            light_sink: None,
            cancel_rx: None,
            feed: Arc::new(Mutex::new(Vec::new())),
            requested: Arc::new(Mutex::new(Vec::new())),
            webchannel_hits: Arc::new(Mutex::new(0)),
            observed_signed: Arc::new(Mutex::new(HashMap::new())),
            credits: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_timeouts(mut self, timeouts: DriverTimeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    pub fn with_light_watch(mut self, light: LightWatch) -> Self {
        self.light_sink = Some(light.template_sink());
        self.light = Some(tokio::sync::Mutex::new(light));
        self
    }

    pub fn with_cancel(mut self, cancel_rx: tokio::sync::watch::Receiver<bool>) -> Self {
        self.cancel_rx = Some(cancel_rx);
        self
    }

    fn check_cancelled(&self) -> Result<(), FlowError> {
        if self.cancel_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
            return Err(FlowError::new(
                "Cancelled",
                FailureKind::Transient,
                "cancelled",
            ));
        }
        Ok(())
    }

    fn spawn_network_listeners(&self) -> Vec<tokio::task::JoinHandle<()>> {
        let mut resp_rx = self.tab.subscribe_responses();
        let feed = self.feed.clone();
        let credits = self.credits.clone();
        let hooks = self.hooks.clone();
        let resp_task = tokio::spawn(async move {
            loop {
                match resp_rx.recv().await {
                    Ok(ObservedResponse { url, body, .. }) => {
                        if !is_batch_execute(&url) {
                            continue;
                        }
                        let frames = parse_batch_execute(&body);
                        for f in &frames {
                            if let Some(c) = credits_from(f) {
                                let mut g = credits.lock().expect("credits poisoned");
                                if *g != Some(c) {
                                    *g = Some(c);
                                    drop(g);
                                    hooks.credits(c);
                                }
                            }
                        }
                        feed.lock()
                            .expect("feed poisoned")
                            .push(FeedEntry { frames, body });
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let mut req_rx = self.tab.subscribe_requests();
        let requested = self.requested.clone();
        let webchannel_hits = self.webchannel_hits.clone();
        let observed_signed = self.observed_signed.clone();
        let req_task = tokio::spawn(async move {
            loop {
                match req_rx.recv().await {
                    Ok(url) => {
                        if is_batch_execute(&url) {
                            requested
                                .lock()
                                .expect("requested poisoned")
                                .push(rpc_ids_of(&url));
                        } else if url.contains("streamCreationAgentChat/channel") {
                            *webchannel_hits.lock().expect("webchannel_hits poisoned") += 1;
                        } else if let Some(cap) = FLOW_SIGNED_MEDIA_RE.captures(&url) {
                            let kind = if &cap[1] == "video" {
                                FlowKind::Video
                            } else {
                                FlowKind::Image
                            };
                            observed_signed
                                .lock()
                                .expect("observed_signed poisoned")
                                .insert(cap[2].to_string(), (kind, url));
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let mut tasks = vec![resp_task, req_task];
        if let Some(sink) = self.light_sink.clone() {
            let mut sent_rx = self.tab.subscribe_sent_requests();
            let sent_task = tokio::spawn(async move {
                loop {
                    match sent_rx.recv().await {
                        Ok(req) => sink.observe_sent_request(&req),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            tasks.push(sent_task);
        }
        tasks
    }

    pub async fn run(&self) -> Result<(), FlowError> {
        self.check_cancelled()?;
        self.tab.enable_network().await?;
        let listener_tasks = self.spawn_network_listeners();

        let res = async {
            let _ = self.tab.activate().await;
            self.hooks.stage(JobStage::Opening, None);
            self.check_cancelled()?;

            if self.job.spec.mode == JobMode::VideoUpscale {
                return self.upscale().await;
            }
            if self.job.spec.mode == JobMode::ImageUpscale {
                return self.upscale_image_job().await;
            }
            if self.job.spec.mode == JobMode::CharacterSync {
                let _ = self.prepare_characters().await?;
                return Ok(());
            }

            // Strict never-resubmit invariant: if `self.job.flow` is already set, skip submission
            // completely and ONLY wait for / download outputs.
            let (refs, mut known) = match &self.job.flow {
                Some(existing) => (existing.clone(), HashMap::new()),
                None => match self.job.spec.mode {
                    JobMode::ImageEdit => self.edit_image_job().await?,
                    JobMode::ImageSegment => self.segment_image_job().await?,
                    JobMode::VideoEdit => self.edit_video_job().await?,
                    JobMode::VideoExtend => self.extend_video_job().await?,
                    _ => {
                        let chars = self.prepare_characters().await?;
                        let pid = self.open_work().await?;
                        self.generate(&pid, &chars).await?
                    }
                },
            };

            self.wait_outputs(&refs.project_id, &refs, &mut known)
                .await?;
            self.download_all(&refs.project_id, &refs, &known).await?;
            Ok(())
        }
        .await;

        for t in listener_tasks {
            t.abort();
        }
        let _ = self.tab.disable_network().await;
        res
    }

    async fn probe<T: serde::de::DeserializeOwned>(&self, q: &Query) -> Result<T, FlowError> {
        let v = self.tab.evaluate(&probe_expression(q)).await?;
        serde_json::from_value(v)
            .map_err(|e| FlowError::ui_changed(&format!("probe decode failed: {e}")))
    }

    async fn open_work(&self) -> Result<String, FlowError> {
        self.hooks.stage(JobStage::Project, None);
        match &self.project {
            ProjectPlan::Source { project_id } => {
                let id = self.open_existing(project_id).await?.ok_or_else(|| {
                    FlowError::new(
                        "Source video project no longer exists in Flow",
                        FailureKind::Content,
                        "source_missing",
                    )
                })?;
                self.hooks.project_ready(&id, false, false, None);
                Ok(id)
            }
            ProjectPlan::Work { use_id, title } => {
                if let Some(pid) = use_id {
                    if let Some(id) = self.open_existing(pid).await? {
                        self.hooks.project_ready(&id, false, false, None);
                        return Ok(id);
                    }
                    self.hooks.project_broken(pid);
                }
                self.create_project(title, false).await
            }
        }
    }

    async fn open_existing(&self, id: &str) -> Result<Option<String>, FlowError> {
        self.tab
            .navigate(&project_url(id), flowdock_chrome::NAV_REPLY_MS)
            .await?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(self.timeouts.open_ms);
        loop {
            self.check_cancelled()?;
            if let Ok(s) = self.probe::<PageState>(&Query::Page).await {
                self.assert_account(&s)?;
                if s.composer
                    .as_ref()
                    .is_some_and(|c| {
                        c.textbox.is_some()
                            && (c.trigger.is_some()
                                || c.agent.is_some()
                                || c.agent_settings.is_some())
                    })
                    && PROJECT_IN_URL_RE.is_match(&s.url)
                {
                    let got = PROJECT_IN_URL_RE
                        .captures(&s.url)
                        .map(|c| c[1].to_string());
                    return Ok(got.filter(|g| g == id));
                }
                if (s.home || s.new_project.is_some())
                    && s.composer.as_ref().is_none_or(|c| c.textbox.is_none())
                {
                    return Ok(None);
                }
            }
            if tokio::time::Instant::now() > deadline {
                return Err(FlowError::new(
                    "Timed out opening Flow project",
                    FailureKind::Transient,
                    "open_timeout",
                ));
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }

    async fn create_project(&self, title: &str, is_store: bool) -> Result<String, FlowError> {
        let is_home_page = |s: &PageState| {
            (s.home || s.new_project.is_some())
                && s.composer.as_ref().is_none_or(|c| c.textbox.is_none())
        };
        let current = self.probe::<PageState>(&Query::Page).await.ok();
        if !current.as_ref().is_some_and(is_home_page) {
            self.tab
                .navigate(&format!("{FLOW_ORIGIN}/"), flowdock_chrome::NAV_REPLY_MS)
                .await?;
        }
        let deadline = tokio::time::Instant::now() + Duration::from_millis(self.timeouts.open_ms);
        let home = loop {
            self.check_cancelled()?;
            if let Ok(s) = self.probe::<PageState>(&Query::Page).await {
                self.assert_account(&s)?;
                if is_home_page(&s) && (s.new_project.is_some() || s.projects_tab.is_some()) {
                    break s;
                }
            }
            if tokio::time::Instant::now() > deadline {
                return Err(FlowError::ui_changed("New project button not visible"));
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        };

        if home.new_project.is_none() {
            if let Some(tab_btn) = &home.projects_tab {
                if !tab_btn.checked {
                    if !tab_btn.in_view {
                        let _ = self
                            .tab
                            .evaluate(
                                "(() => { const b = [...document.querySelectorAll('button.home-tab-pill[role=tab]')].find((e) => (e.textContent || '').includes('grid_view') || [...e.querySelectorAll('*')].some((c) => (c.textContent || '').trim() === 'grid_view')); if (b) b.scrollIntoView({ block: 'center' }); })()",
                            )
                            .await;
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        if let Ok(refreshed) = self.probe::<PageState>(&Query::Page).await
                            && let Some(fresh_tab) = refreshed.projects_tab
                            && !fresh_tab.checked
                        {
                            self.click_ctl(&fresh_tab, 700).await?;
                        }
                    } else {
                        self.click_ctl(tab_btn, 700).await?;
                    }
                }
            }
        }
        let tile_deadline =
            tokio::time::Instant::now() + Duration::from_millis(self.timeouts.ui_ms * 2);
        loop {
            self.check_cancelled()?;
            let candidate: Option<Ctl> = self
                .probe::<Option<Ctl>>(&Query::NewProject)
                .await
                .ok()
                .flatten()
                .filter(|b| b.in_view && !b.disabled);
            if candidate.is_some() {
                break;
            }
            if tokio::time::Instant::now() > tile_deadline {
                return Err(FlowError::ui_changed("New project button missing"));
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        // The tile was scrolled into view: wait for layout to settle and re-read its coordinates.
        tokio::time::sleep(Duration::from_millis(400)).await;
        let tile: Ctl = self
            .probe::<Option<Ctl>>(&Query::NewProject)
            .await?
            .filter(|b| b.in_view && !b.disabled)
            .ok_or_else(|| FlowError::ui_changed("New project button missing"))?;
        self.click_ctl(&tile, 800).await?;

        let page_deadline =
            tokio::time::Instant::now() + Duration::from_millis(self.timeouts.page_ms);
        let mut redirected_from_chat = false;
        let pid = loop {
            self.check_cancelled()?;
            if let Ok(dlg) = self.probe::<DialogState>(&Query::Dialog).await
                && dlg.open
                && (dlg.text.contains("Get started") || dlg.text.contains("more powerful Flow"))
            {
                if let Some(btn) = dlg
                    .buttons
                    .iter()
                    .find(|b| b.ctl.text.contains("Get started") || b.primary)
                {
                    let _ = self.click_ctl(&btn.ctl, 500).await;
                } else {
                    let _ = self.tab.key("Escape", 0).await;
                }
            }
            if let Ok(s) = self.probe::<PageState>(&Query::Page).await {
                if let Some(cap) = PROJECT_IN_URL_RE.captures(&s.url) {
                    let found_id = cap[1].to_string();
                    if s.url.contains("/chat/") && !redirected_from_chat {
                        redirected_from_chat = true;
                        let _ = self
                            .tab
                            .navigate(&project_url(&found_id), flowdock_chrome::NAV_REPLY_MS)
                            .await;
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        continue;
                    }
                    if s.composer.as_ref().is_some_and(|c| {
                        c.textbox.is_some()
                            && (c.trigger.is_some()
                                || c.agent.is_some()
                                || c.agent_settings.is_some())
                    }) {
                        break found_id;
                    }
                }
            }
            if tokio::time::Instant::now() > page_deadline {
                return Err(FlowError::ui_changed("Created project composer did not appear"));
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        };

        let final_title = if is_store {
            store_title_for(&pid)
        } else {
            title.to_string()
        };
        let renamed = self.rename_project(&final_title).await.unwrap_or(false);
        self.hooks.project_ready(
            &pid,
            is_store,
            true,
            renamed.then_some(final_title.as_str()),
        );
        if is_store && !renamed {
            return Err(FlowError::new(
                "Could not rename store project in Flow",
                FailureKind::Transient,
                "store_rename",
            ));
        }
        Ok(pid)
    }

    async fn rename_project(&self, title: &str) -> Result<bool, FlowError> {
        let s: PageState = self.probe(&Query::Page).await?;
        let Some(tf) = s.title else {
            return Ok(false);
        };
        if tf.value == title {
            return Ok(true);
        }
        self.click_ctl(&tf.ctl, 250).await?;
        #[cfg(target_os = "macos")]
        const SELECT_ALL_MOD: u8 = modifiers::META;
        #[cfg(not(target_os = "macos"))]
        const SELECT_ALL_MOD: u8 = modifiers::CTRL;
        self.tab.key("a", SELECT_ALL_MOD).await?;
        self.tab.insert_text(title).await?;
        self.tab.key("Enter", 0).await?;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let after: PageState = self.probe(&Query::Page).await?;
        Ok(after.title.is_some_and(|t| t.value == title))
    }

    async fn ensure_store(&self) -> Result<String, FlowError> {
        let existing = self
            .store_project_id
            .lock()
            .expect("store_project_id poisoned")
            .clone();
        if let Some(sid) = existing {
            if let Some(id) = self.open_existing(&sid).await? {
                let _ = self.rename_project(&store_title_for(&id)).await;
                return Ok(id);
            }
            self.hooks.project_broken(&sid);
            *self
                .store_project_id
                .lock()
                .expect("store_project_id poisoned") = None;
        }
        let created = self.create_project(&self.store_title, true).await?;
        *self
            .store_project_id
            .lock()
            .expect("store_project_id poisoned") = Some(created.clone());
        Ok(created)
    }

    async fn prepare_characters(&self) -> Result<HashMap<String, String>, FlowError> {
        let mut out = HashMap::new();
        let mut need = Vec::new();
        for c in &self.characters {
            if let Some(r) = &c.flow_ref {
                out.insert(c.id.clone(), r.clone());
            } else {
                need.push(c);
            }
        }
        if need.is_empty() {
            if !out.is_empty() {
                let _ = self.ensure_store().await?;
            }
            return Ok(out);
        }

        let mut store_id = self.ensure_store().await?;
        for c in need {
            self.hooks
                .stage(JobStage::Assets, Some(&format!("Building character {}", c.name)));
            let credits_before = *self.credits.lock().expect("credits poisoned");
            if let Some(stale) = &c.stale_ref {
                let _ = rename_character(
                    self,
                    &project_url(&store_id),
                    stale,
                    &format!("{} · old", c.name),
                )
                .await;
            }

            let mut ref_id = c.resume_ref.clone();
            if let Some(ref existing_ref) = ref_id {
                match finish_character(self, &project_url(&store_id), existing_ref, &c.build).await
                {
                    Ok(()) => {}
                    Err(e) if e.code == "character_missing" => {
                        ref_id = None;
                    }
                    Err(e) => {
                        self.hooks.character_failed(&c.id, &e.message);
                        return Err(e);
                    }
                }
            }
            if ref_id.is_none() {
                let created_ref =
                    match create_character(self, &project_url(&store_id), &c.build, &self.upload_dir)
                        .await
                    {
                        Ok(r) => r,
                        Err(e) if e.code == "store_missing" => {
                            self.hooks.project_broken(&store_id);
                            *self
                                .store_project_id
                                .lock()
                                .expect("store_project_id poisoned") = None;
                            store_id = self.ensure_store().await?;
                            create_character(
                                self,
                                &project_url(&store_id),
                                &c.build,
                                &self.upload_dir,
                            )
                            .await?
                        }
                        Err(e) => {
                            self.hooks.character_failed(&c.id, &e.message);
                            return Err(e);
                        }
                    };
                self.hooks
                    .character_created(&c.id, &created_ref, &store_id);
                if let Err(e) =
                    finish_character(self, &project_url(&store_id), &created_ref, &c.build).await
                {
                    self.hooks.character_failed(&c.id, &e.message);
                    return Err(e);
                }
                ref_id = Some(created_ref);
            }

            let credits_after = *self.credits.lock().expect("credits poisoned");
            if let (Some(b), Some(a)) = (credits_before, credits_after) {
                if a < b {
                    let e = FlowError::new(
                        format!(
                            "Flow charged {} credits while building character {}",
                            b - a,
                            c.name
                        ),
                        FailureKind::Price,
                        "character_price",
                    );
                    self.hooks.character_failed(&c.id, &e.message);
                    return Err(e);
                }
            }

            let final_ref = ref_id.unwrap();
            self.hooks.character_built(&c.id, &final_ref, &store_id);
            out.insert(c.id.clone(), final_ref);
        }
        Ok(out)
    }

    async fn composer(&self, require_settings: bool) -> Result<ComposerState, FlowError> {
        let s: PageState = self.probe(&Query::Page).await?;
        self.assert_account(&s)?;
        let comp = s
            .composer
            .ok_or_else(|| FlowError::ui_changed("composer missing"))?;
        if comp.textbox.is_none()
            || comp.generate.is_none()
            || (require_settings && comp.trigger.is_none())
        {
            return Err(FlowError::ui_changed("composer controls missing"));
        }
        Ok(comp)
    }

    async fn generate(
        &self,
        pid: &str,
        chars: &HashMap<String, String>,
    ) -> Result<(FlowRefs, HashMap<String, MediaState>), FlowError> {
        let spec = &self.job.spec;
        let model = model_by_id(&spec.model).ok_or_else(|| {
            FlowError::new(
                format!("Unsupported model '{}'", spec.model),
                FailureKind::Content,
                "model",
            )
        })?;

        let _ = self.tab.key("Escape", 0).await;
        if let Ok(dlg) = self.probe::<DialogState>(&Query::Dialog).await
            && dlg.open
            && (dlg.text.contains("Get started") || dlg.text.contains("more powerful Flow"))
        {
            if let Some(btn) = dlg
                .buttons
                .iter()
                .find(|b| b.ctl.text.contains("Get started") || b.primary)
            {
                let _ = self.click_ctl(&btn.ctl, 500).await;
            }
            let _ = self.tab.key("Escape", 0).await;
        }
        let mut c = self.composer(false).await?;
        if let Some(clear) = &c.clear {
            self.click_ctl(clear, 450).await?;
            c = self.composer(false).await?;
        }
        if let Some(agent) = &c.agent {
            self.click_ctl(agent, 450).await?;
            c = self.composer(false).await?;
            if c.agent.is_some() {
                return Err(FlowError::ui_changed("could not turn off agent mode"));
            }
        }
        // Flow Ultra (Dec 2026 redesigned experience): projects open in Agent/Chat mode
        // with `.agent-settings-button` and require `/image`, `/video`, or `/animate`
        // slash command to activate direct prompting and reveal `.settings-trigger-button`.
        if c.agent_settings.is_some() || c.direct_command_remove.is_some() || c.trigger.is_none() {
            if let Some(rm) = &c.direct_command_remove {
                self.click_ctl(rm, 400).await?;
                c = self.composer(false).await?;
            }
            let slash_cmd = match spec.mode {
                JobMode::Image | JobMode::ImageEdit => "/image",
                JobMode::VideoFrames => "/animate",
                _ => "/video",
            };
            let tb = c
                .textbox
                .as_ref()
                .ok_or_else(|| FlowError::ui_changed("composer textbox missing"))?;
            self.click_ctl(tb, 250).await?;
            if !c.text.is_empty() {
                #[cfg(target_os = "macos")]
                const SELECT_ALL_MOD: u8 = modifiers::META;
                #[cfg(not(target_os = "macos"))]
                const SELECT_ALL_MOD: u8 = modifiers::CTRL;
                self.tab.key("a", SELECT_ALL_MOD).await?;
                self.tab.key("Backspace", 0).await?;
            }
            self.tab.insert_text("/").await?;
            let cmd_deadline = tokio::time::Instant::now() + Duration::from_secs(6);
            let opt = loop {
                self.check_cancelled()?;
                if let Ok(Some(btn)) = self
                    .probe::<Option<Ctl>>(&Query::DirectCommand {
                        command: slash_cmd.to_string(),
                    })
                    .await
                {
                    break btn;
                }
                if tokio::time::Instant::now() > cmd_deadline {
                    return Err(FlowError::ui_changed(&format!(
                        "direct prompting option '{slash_cmd}' not found"
                    )));
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            };
            self.click_ctl(&opt, 600).await?;
        }

        self.hooks.stage(JobStage::Settings, None);
        let shown_cost = self.apply_settings(spec, model.menu).await?;

        self.attach_job_images(spec).await?;

        self.hooks.stage(JobStage::Prompt, None);
        let char_pairs: Vec<(String, String)> = self
            .characters
            .iter()
            .map(|ch| (ch.id.clone(), ch.name.clone()))
            .collect();
        let prompt_text = prompt_with_alpha_hint(&spec.prompt, spec.transparent_bg);
        let segs = parse_prompt_segments(&prompt_text, &char_pairs);
        self.type_prompt(&segs, chars, true).await?;

        let c_check = self.composer(false).await?;
        let invalid_count =
            c_check.invalid.len() + c_check.mentions.iter().filter(|m| m.invalid).count();
        if invalid_count > 0 {
            return Err(FlowError::new(
                format!("Flow rejected {invalid_count} ingredients for {}", model.label),
                FailureKind::Content,
                "ingredient_rejected",
            ));
        }

        self.hooks.stage(JobStage::Price, None);
        let c_final = self.composer(true).await?;
        let gen_btn = c_final.generate.as_ref().unwrap();
        let live = self.tooltip_cost(gen_btn).await.or(shown_cost);
        let gate = self.hooks.check_price(live, estimate_credits(spec), None);
        let price = match gate {
            GateResult::Ok { price } => price,
            GateResult::Denied { code, message } => {
                return Err(FlowError::new(message, FailureKind::Price, code));
            }
        };

        self.press(pid, price, true).await
    }

    async fn open_edit_stage(
        &self,
        src: &UpscaleSource,
        want_image: bool,
    ) -> Result<String, FlowError> {
        self.hooks.stage(JobStage::Project, None);
        let direct_url = if !want_image
            && let Some(scene_id) = src.scene_id.as_deref().filter(|s| !s.is_empty())
        {
            scene_url(&src.project_id, scene_id)
        } else {
            edit_url(&src.project_id, &src.item_id)
        };
        self.tab
            .navigate(&direct_url, flowdock_chrome::NAV_REPLY_MS)
            .await?;

        let probe_ready = |e: &EditViewState| {
            if want_image {
                e.image_editor || e.stage_edit_pill.is_some()
            } else {
                e.video_editor
            }
        };

        let first_wait_ms = if src.item_id == src.media_id {
            8_000
        } else {
            self.timeouts.open_ms
        };
        let deadline = tokio::time::Instant::now() + Duration::from_millis(first_wait_ms);
        while tokio::time::Instant::now() < deadline {
            self.check_cancelled()?;
            if let Ok(p) = self.probe::<PageState>(&Query::Page).await {
                self.assert_account(&p)?;
            }
            if let Ok(e) = self.probe::<EditViewState>(&Query::Edit).await
                && probe_ready(&e)
            {
                // If multiple history revisions exist on this item and the requested media_id
                // isn't currently selected, click its history tile so we branch from the exact version.
                if let Ok(hist) = self
                    .probe::<crate::ui::HistoryState>(&Query::History { index: None })
                    .await
                    && let Some(tile) = hist
                        .tiles
                        .iter()
                        .find(|t| t.media_id.as_deref() == Some(src.media_id.as_str()) && !t.selected)
                {
                    let _ = self.tab.click(tile.rect.x, tile.rect.y).await;
                    tokio::time::sleep(Duration::from_millis(600)).await;
                }
                return Ok(src.project_id.clone());
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }

        // Fallback for items stored before Flow Ultra edit item_id resolution (where item_id == media_id):
        // open the project page, scroll the tile matching `src.media_id` into view, and click it.
        self.tab
            .navigate(&project_url(&src.project_id), flowdock_chrome::NAV_REPLY_MS)
            .await?;
        let proj_deadline = tokio::time::Instant::now() + Duration::from_millis(self.timeouts.open_ms);
        while tokio::time::Instant::now() < proj_deadline {
            self.check_cancelled()?;
            let encoded_mid = serde_json::to_string(&src.media_id).unwrap_or_else(|_| "\"\"".into());
            let click_js = format!(
                r#"(() => {{
                  const mid = {encoded_mid};
                  const img = [...document.querySelectorAll('img')].find((i) =>
                    i.getAttribute('data-media-id') === mid || (i.src || '').includes(mid)
                  );
                  if (!img) return null;
                  const tile = img.closest('flow-image-tile, flow-video-tile, flow-tile-container') || img;
                  tile.scrollIntoView({{ block: 'center' }});
                  const r = img.getBoundingClientRect();
                  if (r.width < 10 || r.height < 10) return null;
                  return {{ x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) }};
                }})()"#
            );
            if let Ok(val) = self.tab.evaluate(&click_js).await
                && let (Some(x), Some(y)) = (
                    val.get("x").and_then(Value::as_f64),
                    val.get("y").and_then(Value::as_f64),
                )
            {
                tokio::time::sleep(Duration::from_millis(400)).await;
                self.tab.click(x, y).await?;
                let stage_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
                while tokio::time::Instant::now() < stage_deadline {
                    self.check_cancelled()?;
                    if let Ok(e) = self.probe::<EditViewState>(&Query::Edit).await
                        && probe_ready(&e)
                    {
                        return Ok(src.project_id.clone());
                    }
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
        }

        Err(FlowError::new(
            "Source item could not be opened in Flow editor",
            FailureKind::Content,
            "source_missing",
        ))
    }

    async fn edit_image_job(&self) -> Result<(FlowRefs, HashMap<String, MediaState>), FlowError> {
        let spec = &self.job.spec;
        let Some(src) = spec.source.as_ref() else {
            // Local image edit: run `/image` on work project with the local image staged as reference.
            let chars = self.prepare_characters().await?;
            let pid = self.open_work().await?;
            return self.generate(&pid, &chars).await;
        };

        let model = model_by_id(&spec.model).ok_or_else(|| {
            FlowError::new(
                format!("Unsupported model '{}'", spec.model),
                FailureKind::Content,
                "model",
            )
        })?;
        let pid = self.open_edit_stage(src, true).await?;

        // Click the floating `Edit` pill if the image edit prompt box is not yet open.
        if self.composer(false).await.is_err() {
            let e: EditViewState = self.probe(&Query::Edit).await?;
            let pill = e
                .stage_edit_pill
                .ok_or_else(|| FlowError::ui_changed("Image stage Edit pill missing"))?;
            self.click_ctl(&pill, 800).await?;
        }

        let comp_deadline = tokio::time::Instant::now() + Duration::from_millis(self.timeouts.ui_ms);
        let c = loop {
            self.check_cancelled()?;
            if let Ok(comp) = self.composer(false).await {
                break comp;
            }
            if tokio::time::Instant::now() > comp_deadline {
                return Err(FlowError::ui_changed("Image edit prompt box did not open"));
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        };

        // Configure Model, 15 Aspect Ratios (including Original), NB3 1K/2K & Thinking Level inside Image Edit settings popover.
        // NEVER press Escape inside /edit/ (it exits the editor back to the project grid).
        self.hooks.stage(JobStage::Settings, None);
        let want_aspect = !spec.aspect.is_empty() && spec.aspect != "original";
        let want_nb3_opts = spec.model == "nano-banana-3"
            && (spec.resolution.is_some() || spec.thinking_level.is_some());
        if let Some(trig) = c.trigger.as_ref()
            && (!trig.text.contains(model.menu) || want_aspect || want_nb3_opts)
        {
            self.click_ctl(trig, 600).await?;
            if let Ok(st) = self.probe::<SettingsState>(&Query::Settings).await {
                if let Some(model_btn) = st.model
                    && !model_btn.text.contains(model.menu)
                {
                    self.click_ctl(&model_btn, 500).await?;
                    let items: Vec<MenuItemState> = self.probe(&Query::Menu).await?;
                    if let Some(item) = items
                        .iter()
                        .find(|i| i.label == model.menu || i.label.starts_with(model.menu))
                    {
                        self.click_ctl(&item.ctl, 600).await?;
                    }
                }
            }
            if want_aspect {
                let _ = self.pick_aspect(&spec.aspect).await;
            }
            self.apply_nb3_image_options(spec).await;
            // Close settings popover by toggling trigger again (never Escape).
            if let Ok(c2) = self.composer(false).await
                && let Some(t2) = c2.trigger
            {
                let _ = self.click_ctl(&t2, 400).await;
            }
        }

        if let Some(refs) = &spec.ref_images
            && !refs.is_empty()
        {
            self.attach_job_images(spec).await?;
        }

        self.hooks.stage(JobStage::Prompt, None);
        let prompt_text = prompt_with_alpha_hint(&spec.prompt, spec.transparent_bg);
        let segs = vec![PromptSegment::Text(prompt_text)];
        self.type_prompt(&segs, &HashMap::new(), false).await?;

        self.hooks.stage(JobStage::Price, None);
        let gate = self.hooks.check_price(Some(0), 0, Some((0, "Image Edit")));
        let price = match gate {
            GateResult::Ok { price } => price,
            GateResult::Denied { code, message } => {
                return Err(FlowError::new(message, FailureKind::Price, code));
            }
        };

        self.press(&pid, price, false).await
    }

    async fn apply_nb3_image_options(&self, spec: &JobSpec) {
        if spec.model != "nano-banana-3" {
            return;
        }
        if let Some(res) = spec.resolution.as_deref() {
            if let Ok(st) = self.probe::<SettingsState>(&Query::Settings).await
                && let Some(r) = radio_by_label(&st, res)
                && !r.ctl.checked
                && !r.ctl.disabled
            {
                let _ = self.click_ctl(&r.ctl, 350).await;
            }
        }
        if let Some(level) = spec.thinking_level {
            if let Ok(st) = self.probe::<SettingsState>(&Query::Settings).await
                && let Some(r) = radio_by_thinking_level(&st, level)
                && !r.ctl.checked
                && !r.ctl.disabled
            {
                let _ = self.click_ctl(&r.ctl, 350).await;
            }
        }
    }

    async fn upscale_image_job(&self) -> Result<(), FlowError> {
        let src = self.job.spec.source.as_ref().ok_or_else(|| {
            FlowError::new(
                "Missing source image for upscale",
                FailureKind::Content,
                "no_source",
            )
        })?;
        let target = self
            .job
            .spec
            .image_upscale_to
            .unwrap_or(ImageUpscaleTarget::K2);
        let suffix = match target {
            ImageUpscaleTarget::K2 => "2k",
            ImageUpscaleTarget::K4 => "4k",
            ImageUpscaleTarget::K8 => "8k",
        };
        let want_id = format!("{}-{suffix}", src.media_id);
        if self.job.saved.contains(&want_id) {
            return Ok(());
        }

        self.open_edit_stage(src, true).await?;
        self.hooks.stage(JobStage::Settings, Some("Opening image download menu"));
        let e: EditViewState = self.probe(&Query::Edit).await?;
        let dl_btn = e.download.or(e.download_any).filter(|b| !b.disabled).ok_or_else(|| {
            FlowError::new(
                "Source image Download button not found",
                FailureKind::Content,
                "source_missing",
            )
        })?;
        self.click_ctl(&dl_btn, 700).await?;

        let items: Vec<MenuItemState> = self.probe(&Query::Menu).await?;
        let item = menu_item_image_upscale(&items, target).ok_or_else(|| {
            FlowError::new(
                format!("Image upscale option ({}) unavailable on this account", suffix.to_uppercase()),
                FailureKind::Content,
                "upscale_missing",
            )
        })?;
        if item.ctl.disabled {
            return Err(FlowError::new(
                format!("Image upscale option ({}) is disabled", suffix.to_uppercase()),
                FailureKind::Content,
                "upscale_disabled",
            ));
        }

        let shown = menu_item_price(&item.label, &item.ctl.text);
        let gate = self
            .hooks
            .check_price(shown, 0, Some((shown.unwrap_or(0), "Image Upscale")));
        let price = match gate {
            GateResult::Ok { price } => price,
            GateResult::Denied { code, message } => {
                return Err(FlowError::new(message, FailureKind::Price, code));
            }
        };

        self.hooks.stage(JobStage::Submitting, Some("Upscaling image"));
        self.hooks.pressing(price);

        let refs = FlowRefs {
            project_id: src.project_id.clone(),
            outputs: vec![FlowOutputRef {
                media_id: want_id.clone(),
                item_id: Some(src.item_id.clone()),
            }],
            scene_id: None,
        };
        let dl_dir = self
            .upload_dir
            .join(format!("img-upscale-{}", self.job.id));
        let item_ctl = item.ctl.clone();
        let captured = self
            .tab
            .capture_download(
                &dl_dir,
                || async {
                    self.click_ctl(&item_ctl, 500)
                        .await
                        .map_err(FlowDockError::from)
                },
                self.timeouts.upscale_ms,
            )
            .await;

        let file_path = match captured {
            Ok(p) => p,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dl_dir);
                return Err(FlowError::from(e));
            }
        };

        self.hooks.stage(JobStage::Downloading, None);
        self.hooks.submitted(&refs, None);
        let bytes = std::fs::read(&file_path).map_err(|e| {
            FlowError::new(
                format!("Failed to read upscaled image download: {e}"),
                FailureKind::Transient,
                "upscale_read",
            )
        })?;
        let _ = std::fs::remove_dir_all(&dl_dir);
        let result = save_media_bytes(&bytes, &self.hooks.dest_base(0), 512 * 1024 * 1024)
            .map_err(FlowError::from)?;
        self.hooks.output(0, &want_id, &result);
        Ok(())
    }

    async fn activate_select_tool(&self) -> Result<SegmentOverlayState, FlowError> {
        let initial: SegmentOverlayState = self.probe(&Query::Segments).await?;
        if !initial.segments.is_empty() {
            return Ok(initial);
        }
        let select_btn = initial
            .select_tool
            .filter(|b| !b.disabled)
            .ok_or_else(|| FlowError::ui_changed("Image stage Select tool missing"))?;
        self.click_ctl(&select_btn, 900).await?;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(22);
        let mut nudged = false;
        loop {
            self.check_cancelled()?;
            if let Ok(ov) = self.probe::<SegmentOverlayState>(&Query::Segments).await {
                if !ov.segments.is_empty() {
                    return Ok(ov);
                }
                if !nudged
                    && tokio::time::Instant::now() + Duration::from_secs(8) > deadline
                    && let Some(st) = ov.stage
                {
                    nudged = true;
                    let _ = self
                        .tab
                        .hover(st.x + st.w / 2.0, st.y + st.h / 2.0)
                        .await;
                }
            }
            if tokio::time::Instant::now() > deadline {
                return Err(FlowError::new(
                    "Flow did not detect selectable objects on this image",
                    FailureKind::Content,
                    "no_segments",
                ));
            }
            tokio::time::sleep(Duration::from_millis(450)).await;
        }
    }

    async fn click_mode_pill(&self, name: &str) -> Result<(), FlowError> {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(self.timeouts.ui_ms);
        while tokio::time::Instant::now() < deadline {
            self.check_cancelled()?;
            if let Ok(ov) = self.probe::<SegmentOverlayState>(&Query::Segments).await
                && let Some(pill) = ov
                    .modes
                    .iter()
                    .find(|m| m.text.eq_ignore_ascii_case(name) && !m.disabled)
            {
                self.click_ctl(pill, 650).await?;
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        Err(FlowError::ui_changed(&format!(
            "Segment mode pill '{name}' not found"
        )))
    }

    async fn submit_with_trigger<F, Fut>(
        &self,
        pid: &str,
        price: i64,
        trigger: F,
    ) -> Result<(FlowRefs, HashMap<String, MediaState>), FlowError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<(), FlowError>>,
    {
        self.check_cancelled()?;
        self.hooks.stage(JobStage::Submitting, None);
        let mut before_media: HashSet<String> = self
            .probe::<Vec<DomMediaItem>>(&Query::Media)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|m| m.media_id)
            .collect();
        for id in self
            .observed_signed
            .lock()
            .expect("observed_signed poisoned")
            .keys()
        {
            before_media.insert(id.clone());
        }
        let feed_mark = self.feed.lock().expect("feed poisoned").len();
        let req_mark = self.requested.lock().expect("requested poisoned").len();
        let wc_mark = *self.webchannel_hits.lock().expect("webchannel_hits poisoned");
        self.hooks.pressing(price);
        trigger().await?;

        let (media, credits_after) = match self
            .await_submit_or_ultra(pid, feed_mark, req_mark, wc_mark, &before_media)
            .await?
        {
            SubmitOutcome::Classic(frame) => {
                let media: Vec<MediaState> = extract_media(&frame.data)
                    .into_iter()
                    .filter(|m| m.item_id.is_some())
                    .collect();
                if media.is_empty() {
                    return Err(FlowError::new(
                        "Flow accepted layer edit without returning media IDs",
                        FailureKind::Uncertain,
                        "no_media",
                    ));
                }
                (media, credits_from(&frame))
            }
            SubmitOutcome::Ultra(media) => {
                let credits = *self.credits.lock().expect("credits poisoned");
                (media, credits)
            }
        };

        let refs = FlowRefs {
            project_id: pid.to_string(),
            outputs: media
                .iter()
                .map(|m| FlowOutputRef {
                    media_id: m.media_id.clone(),
                    item_id: m.item_id.clone(),
                })
                .collect(),
            scene_id: None,
        };
        self.hooks.submitted(&refs, credits_after);
        let known = media
            .into_iter()
            .map(|m| (m.media_id.clone(), m))
            .collect();
        Ok((refs, known))
    }

    async fn segment_image_job(&self) -> Result<(FlowRefs, HashMap<String, MediaState>), FlowError> {
        let spec = &self.job.spec;
        let src = spec.source.as_ref().ok_or_else(|| {
            FlowError::new(
                "Missing source image for layer/segment operation",
                FailureKind::Content,
                "no_source",
            )
        })?;
        let seg_spec = spec.segment_edit.as_ref().ok_or_else(|| {
            FlowError::new(
                "Missing segment edit specification",
                FailureKind::Content,
                "no_segment_spec",
            )
        })?;

        let pid = self.open_edit_stage(src, true).await?;
        self.hooks.stage(JobStage::Settings, Some("Detecting image objects"));
        let overlay = self.activate_select_tool().await?;
        let chosen = pick_segment_item(&overlay.segments, seg_spec).ok_or_else(|| {
            FlowError::new(
                format!(
                    "Could not find target object '{}' on Flow stage",
                    seg_spec.target_label
                ),
                FailureKind::Content,
                "segment_not_found",
            )
        })?;

        if !chosen.selected {
            self.tab.click(chosen.x, chosen.y).await?;
            tokio::time::sleep(Duration::from_millis(700)).await;
        }

        let gate = self.hooks.check_price(Some(0), 0, Some((0, "NB3 Layer Edit")));
        let price = match gate {
            GateResult::Ok { price } => price,
            GateResult::Denied { code, message } => {
                return Err(FlowError::new(message, FailureKind::Price, code));
            }
        };

        match seg_spec.action {
            SegmentAction::Edit => {
                self.click_mode_pill("Edit").await?;
                self.hooks.stage(JobStage::Prompt, None);
                let ov = self.probe::<SegmentOverlayState>(&Query::Segments).await?;
                let pb = ov
                    .prompt_box
                    .ok_or_else(|| FlowError::ui_changed("Segment edit prompt box missing"))?;
                self.click_ctl(&pb, 250).await?;
                self.tab.insert_text(&spec.prompt).await?;
                tokio::time::sleep(Duration::from_millis(300)).await;
                let ov2 = self.probe::<SegmentOverlayState>(&Query::Segments).await?;
                let gen_btn = ov2
                    .generate
                    .filter(|b| !b.disabled)
                    .ok_or_else(|| FlowError::ui_changed("Segment edit generate button missing"))?;
                self.submit_with_trigger(&pid, price, || async {
                    self.click_ctl(&gen_btn, 300).await
                })
                .await
            }
            SegmentAction::RemoveBackground => {
                self.click_mode_pill("Extract").await?;
                let ov = self.probe::<SegmentOverlayState>(&Query::Segments).await?;
                let btn = ov
                    .action_buttons
                    .iter()
                    .find(|b| b.text.to_ascii_lowercase().contains("remove background"))
                    .cloned()
                    .ok_or_else(|| FlowError::ui_changed("Remove background [NB3] button missing"))?;
                self.submit_with_trigger(&pid, price, || async {
                    self.click_ctl(&btn, 800).await?;
                    if let Ok(after) = self.probe::<SegmentOverlayState>(&Query::Segments).await
                        && let Some(done) = after
                            .action_buttons
                            .iter()
                            .find(|b| b.text.eq_ignore_ascii_case("Done") && !b.disabled)
                    {
                        let _ = self.click_ctl(done, 400).await;
                    }
                    Ok(())
                })
                .await
            }
            SegmentAction::ExtractLayer => {
                self.click_mode_pill("Extract").await?;
                let ov = self.probe::<SegmentOverlayState>(&Query::Segments).await?;
                let btn = ov
                    .action_buttons
                    .iter()
                    .find(|b| {
                        let low = b.text.to_ascii_lowercase();
                        low.contains("extract") && !low.contains("remove background")
                    })
                    .cloned()
                    .ok_or_else(|| FlowError::ui_changed("Extract [NB3] layer button missing"))?;
                self.submit_with_trigger(&pid, price, || async {
                    self.click_ctl(&btn, 800).await?;
                    if let Ok(after) = self.probe::<SegmentOverlayState>(&Query::Segments).await
                        && let Some(done) = after
                            .action_buttons
                            .iter()
                            .find(|b| b.text.eq_ignore_ascii_case("Done") && !b.disabled)
                    {
                        let _ = self.click_ctl(done, 400).await;
                    }
                    Ok(())
                })
                .await
            }
            SegmentAction::Recolor => {
                let hex = seg_spec.color_hex.as_deref().ok_or_else(|| {
                    FlowError::new(
                        "Missing hex color for recolor",
                        FailureKind::Content,
                        "no_color_hex",
                    )
                })?;
                self.click_mode_pill("Color").await?;
                let ov = self.probe::<SegmentOverlayState>(&Query::Segments).await?;
                let input = ov
                    .hex_input
                    .ok_or_else(|| FlowError::ui_changed("Color picker hex input missing"))?;
                self.click_ctl(&input.ctl, 250).await?;
                #[cfg(target_os = "macos")]
                const SELECT_ALL_MOD: u8 = modifiers::META;
                #[cfg(not(target_os = "macos"))]
                const SELECT_ALL_MOD: u8 = modifiers::CTRL;
                self.tab.key("a", SELECT_ALL_MOD).await?;
                self.tab.insert_text(hex).await?;
                self.tab.key("Enter", 0).await?;
                tokio::time::sleep(Duration::from_millis(450)).await;
                let ov2 = self.probe::<SegmentOverlayState>(&Query::Segments).await?;
                let done = ov2
                    .action_buttons
                    .iter()
                    .find(|b| {
                        let low = b.text.to_ascii_lowercase();
                        (low == "done" || low == "apply") && !b.disabled
                    })
                    .cloned()
                    .or(ov2.generate)
                    .ok_or_else(|| FlowError::ui_changed("Color Done/Apply button missing"))?;
                self.submit_with_trigger(&pid, price, || async {
                    self.click_ctl(&done, 400).await
                })
                .await
            }
            SegmentAction::RemoveObject => {
                self.submit_with_trigger(&pid, price, || async {
                    self.click_mode_pill("Remove").await?;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    if let Ok(ov) = self.probe::<SegmentOverlayState>(&Query::Segments).await
                        && let Some(confirm) = ov.action_buttons.iter().find(|b| {
                            let low = b.text.to_ascii_lowercase();
                            (low == "done" || low == "remove" || low == "confirm") && !b.disabled
                        })
                    {
                        let _ = self.click_ctl(confirm, 350).await;
                    }
                    Ok(())
                })
                .await
            }
            SegmentAction::Transform => {
                let tf = seg_spec.transform.as_ref().ok_or_else(|| {
                    FlowError::new(
                        "Missing spatial transform parameters",
                        FailureKind::Content,
                        "no_transform",
                    )
                })?;
                self.hooks.stage(JobStage::Prompt, Some("Applying spatial transform"));
                let mut ov = self.probe::<SegmentOverlayState>(&Query::Segments).await?;
                let stage = ov
                    .stage
                    .ok_or_else(|| FlowError::ui_changed("Image stage rect missing"))?;
                let handles = ov.transformer.as_ref().ok_or_else(|| {
                    FlowError::ui_changed("Segment spatial transformer not mounted")
                })?;

                // 1. Move (dx_pm / dy_pm relative to stage dimensions)
                if tf.dx_pm != 0 || tf.dy_pm != 0 {
                    let dx = (tf.dx_pm as f64 / 1000.0) * stage.w;
                    let dy = (tf.dy_pm as f64 / 1000.0) * stage.h;
                    self.tab
                        .drag(
                            handles.center.x,
                            handles.center.y,
                            handles.center.x + dx,
                            handles.center.y + dy,
                            12,
                        )
                        .await?;
                    tokio::time::sleep(Duration::from_millis(450)).await;
                    ov = self.probe::<SegmentOverlayState>(&Query::Segments).await?;
                }

                // 2. Scale (drag bottom-right corner handle radially from center)
                if tf.scale_pct != 100
                    && let Some(h) = ov.transformer.as_ref()
                {
                    let ratio = tf.scale_pct as f64 / 100.0;
                    let corner = h
                        .corners
                        .iter()
                        .max_by(|a, b| {
                            (a.x + a.y)
                                .partial_cmp(&(b.x + b.y))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .map(|c| (c.x, c.y))
                        .unwrap_or((h.center.x + h.center.w / 2.0, h.center.y + h.center.h / 2.0));
                    let to_x = h.center.x + (corner.0 - h.center.x) * ratio;
                    let to_y = h.center.y + (corner.1 - h.center.y) * ratio;
                    self.tab.drag(corner.0, corner.1, to_x, to_y, 12).await?;
                    tokio::time::sleep(Duration::from_millis(450)).await;
                    ov = self.probe::<SegmentOverlayState>(&Query::Segments).await?;
                }

                // 3. Rotate (drag rotate handle around transformer center)
                if tf.rotation_deg != 0
                    && let Some(h) = ov.transformer.as_ref()
                {
                    let rad = (tf.rotation_deg as f64).to_radians();
                    let rot = h
                        .rotate
                        .as_ref()
                        .map(|r| (r.x, r.y))
                        .unwrap_or((h.center.x, h.center.y + h.center.h / 2.0 + 28.0));
                    let vx = rot.0 - h.center.x;
                    let vy = rot.1 - h.center.y;
                    let nx = vx * rad.cos() - vy * rad.sin();
                    let ny = vx * rad.sin() + vy * rad.cos();
                    self.tab
                        .drag(rot.0, rot.1, h.center.x + nx, h.center.y + ny, 14)
                        .await?;
                    tokio::time::sleep(Duration::from_millis(450)).await;
                    ov = self.probe::<SegmentOverlayState>(&Query::Segments).await?;
                }

                let confirm = ov
                    .transformer
                    .and_then(|t| t.done)
                    .or_else(|| {
                        ov.action_buttons
                            .iter()
                            .find(|b| {
                                let low = b.text.to_ascii_lowercase();
                                (low == "done" || low == "apply") && !b.disabled
                            })
                            .cloned()
                    })
                    .or(ov.generate)
                    .ok_or_else(|| FlowError::ui_changed("Spatial transform Done button missing"))?;
                self.submit_with_trigger(&pid, price, || async {
                    self.click_ctl(&confirm, 400).await
                })
                .await
            }
        }
    }

    async fn edit_video_job(&self) -> Result<(FlowRefs, HashMap<String, MediaState>), FlowError> {
        let spec = &self.job.spec;
        let src = spec.source.as_ref().ok_or_else(|| {
            FlowError::new(
                "Missing source video for video edit",
                FailureKind::Content,
                "no_source",
            )
        })?;
        let pid = self.open_edit_stage(src, false).await?;

        let comp_deadline = tokio::time::Instant::now() + Duration::from_millis(self.timeouts.open_ms);
        let c = loop {
            self.check_cancelled()?;
            if let Ok(comp) = self.composer(false).await {
                break comp;
            }
            if tokio::time::Instant::now() > comp_deadline {
                return Err(FlowError::ui_changed("Video direct edit prompt box missing"));
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        };

        // Ensure we are in Direct Edit mode (not Extend mode).
        if c.extend {
            let exit_js = r#"(() => {
              const b = document.querySelector('button.extend-mode-chip');
              if (!b) return null;
              const r = b.getBoundingClientRect();
              return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) };
            })()"#;
            if let Ok(v) = self.tab.evaluate(exit_js).await
                && let (Some(x), Some(y)) = (
                    v.get("x").and_then(Value::as_f64),
                    v.get("y").and_then(Value::as_f64),
                )
            {
                self.tab.click(x, y).await?;
                tokio::time::sleep(Duration::from_millis(600)).await;
            }
        }

        self.hooks.stage(JobStage::Prompt, None);
        let segs = vec![PromptSegment::Text(spec.prompt.clone())];
        self.type_prompt(&segs, &HashMap::new(), false).await?;

        self.hooks.stage(JobStage::Price, None);
        let c_final = self.composer(false).await?;
        let gen_btn = c_final
            .generate
            .as_ref()
            .ok_or_else(|| FlowError::ui_changed("Video edit generate button missing"))?;
        let live = self.tooltip_cost(gen_btn).await;
        let est = estimate_credits(spec);
        let gate = self
            .hooks
            .check_price(live, est, Some((est, "Video Edit")));
        let price = match gate {
            GateResult::Ok { price } => price,
            GateResult::Denied { code, message } => {
                return Err(FlowError::new(message, FailureKind::Price, code));
            }
        };

        self.press(&pid, price, false).await
    }

    async fn extend_video_job(&self) -> Result<(FlowRefs, HashMap<String, MediaState>), FlowError> {
        let spec = &self.job.spec;
        let src = spec.source.as_ref().ok_or_else(|| {
            FlowError::new(
                "Missing source video for video extend",
                FailureKind::Content,
                "no_source",
            )
        })?;
        let pid = self.open_edit_stage(src, false).await?;

        // Enter Extend mode via timeline '+' -> 'Extend' menu item if not already in Extend mode.
        let already_extend = self.composer(false).await.is_ok_and(|c| c.extend);
        if !already_extend {
            self.hooks.stage(JobStage::Settings, Some("Opening Extend mode"));
            let tl_deadline =
                tokio::time::Instant::now() + Duration::from_millis(self.timeouts.open_ms);
            let add_btn = loop {
                self.check_cancelled()?;
                if let Ok(tl) = self.probe::<TimelineState>(&Query::Timeline).await
                    && let Some(btn) = tl.add.filter(|b| !b.disabled)
                {
                    break btn;
                }
                if tokio::time::Instant::now() > tl_deadline {
                    return Err(FlowError::ui_changed("Timeline add-clip (+) button missing"));
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            };
            self.click_ctl(&add_btn, 700).await?;

            let menu_deadline =
                tokio::time::Instant::now() + Duration::from_millis(self.timeouts.ui_ms);
            let ext_item = loop {
                self.check_cancelled()?;
                if let Ok(items) = self.probe::<Vec<MenuItemState>>(&Query::Menu).await
                    && let Some(item) = menu_item_extend(&items)
                        .or_else(|| items.iter().find(|i| i.label.eq_ignore_ascii_case("Extend")))
                {
                    break item.clone();
                }
                if tokio::time::Instant::now() > menu_deadline {
                    return Err(FlowError::ui_changed("Timeline Extend menu option missing"));
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            };
            self.click_ctl(&ext_item.ctl, 800).await?;
        }

        let ext_deadline = tokio::time::Instant::now() + Duration::from_millis(self.timeouts.ui_ms);
        let c = loop {
            self.check_cancelled()?;
            if let Ok(comp) = self.composer(false).await
                && comp.extend
            {
                break comp;
            }
            if tokio::time::Instant::now() > ext_deadline {
                return Err(FlowError::ui_changed("Extend composer did not activate"));
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        };

        // Configure extend duration (3-10s) and read live credit cost from Extend Length popover.
        self.hooks.stage(JobStage::Settings, None);
        let mut shown_cost: Option<i64> = None;
        if let Some(trig) = c.trigger.as_ref() {
            self.click_ctl(trig, 600).await?;
            if let Ok(mut st) = self.probe::<SettingsState>(&Query::Settings).await {
                if let (Some(want), Some(dur)) = (spec.duration_sec, st.duration.as_ref())
                    && dur.seconds != Some(want)
                {
                    let set_slider_js = format!(
                        r#"(() => {{
                          const ov = document.querySelector('.cdk-overlay-container');
                          const r = ov && ov.querySelector('input[type=range]');
                          if (!r) return false;
                          const min = Number(r.min || 3);
                          const max = Number(r.max || 10);
                          const clamped = Math.max(min, Math.min(max, {want}));
                          const nativeSetter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set;
                          if (nativeSetter) nativeSetter.call(r, String(clamped));
                          else r.value = String(clamped);
                          r.dispatchEvent(new Event('input', {{ bubbles: true }}));
                          r.dispatchEvent(new Event('change', {{ bubbles: true }}));
                          return true;
                        }})()"#
                    );
                    let _ = self.tab.evaluate(&set_slider_js).await;
                    tokio::time::sleep(Duration::from_millis(450)).await;
                    if let Ok(st2) = self.probe::<SettingsState>(&Query::Settings).await {
                        st = st2;
                    }
                }
                shown_cost = st.cost;
            }
            // Close settings popover by clicking trigger again (NEVER press Escape inside /edit/).
            if let Ok(c2) = self.composer(false).await
                && let Some(t2) = c2.trigger
            {
                let _ = self.click_ctl(&t2, 400).await;
            }
        }

        self.hooks.stage(JobStage::Prompt, None);
        let segs = vec![PromptSegment::Text(spec.prompt.clone())];
        self.type_prompt(&segs, &HashMap::new(), false).await?;

        self.hooks.stage(JobStage::Price, None);
        let c_final = self.composer(false).await?;
        let gen_btn = c_final
            .generate
            .as_ref()
            .ok_or_else(|| FlowError::ui_changed("Extend generate button missing"))?;
        let live = self.tooltip_cost(gen_btn).await.or(shown_cost);
        let est = estimate_credits(spec);
        let gate = self
            .hooks
            .check_price(live, est, Some((est, "Video Extend")));
        let price = match gate {
            GateResult::Ok { price } => price,
            GateResult::Denied { code, message } => {
                return Err(FlowError::new(message, FailureKind::Price, code));
            }
        };

        self.press(&pid, price, false).await
    }

    async fn apply_settings(&self, spec: &JobSpec, model_menu: &str) -> Result<Option<i64>, FlowError> {
        let c = self.composer(true).await?;
        self.click_ctl(c.trigger.as_ref().unwrap(), 600).await?;

        let st_initial: SettingsState = self.probe(&Query::Settings).await?;
        let kind_icon = if kind_of(spec.mode) == FlowKind::Image {
            "image"
        } else {
            "videocam"
        };
        // Classic Flow exposes Image/Video toggle radios inside the settings popover;
        // Flow Ultra selects media kind up front via `/image`, `/video`, `/animate`.
        if radio_by_icon(&st_initial, kind_icon).is_some() {
            self.pick_radio(|s| radio_by_icon(s, kind_icon), "media kind", None)
                .await?;
        }

        if kind_of(spec.mode) == FlowKind::Video {
            let mode_icon = if spec.mode == JobMode::VideoIngredients {
                "chrome_extension"
            } else {
                "crop_free"
            };
            if radio_by_icon(&st_initial, mode_icon).is_some() {
                self.pick_radio(|s| radio_by_icon(s, mode_icon), "video mode", None)
                    .await?;
            }
            self.pick_aspect(&spec.aspect).await?;
        }

        let st: SettingsState = self.probe(&Query::Settings).await?;
        let model_btn = st
            .model
            .ok_or_else(|| FlowError::ui_changed("model dropdown missing"))?;
        if !model_btn_matches_menu(&model_btn.text, model_menu) {
            self.click_ctl(&model_btn, 500).await?;
            let items: Vec<MenuItemState> = self.probe(&Query::Menu).await?;
            let item = pick_model_menu_item(&items, model_menu).ok_or_else(|| {
                let avail: Vec<&str> = items
                    .iter()
                    .map(|i| i.label.trim())
                    .filter(|s| !s.is_empty())
                    .collect();
                let suffix = if avail.is_empty() {
                    String::new()
                } else {
                    format!(" (available: {})", avail.join(", "))
                };
                FlowError::new(
                    format!("Model '{model_menu}' not available on this Flow account{suffix}"),
                    FailureKind::Content,
                    "model_missing",
                )
            })?;
            self.click_ctl(&item.ctl, 600).await?;
        }

        if kind_of(spec.mode) == FlowKind::Image {
            self.pick_aspect(&spec.aspect).await?;
            self.apply_nb3_image_options(spec).await;
        }
        if kind_of(spec.mode) == FlowKind::Video && is_omni(&spec.model) {
            let res = spec.resolution.as_deref().unwrap_or("360p");
            self.pick_radio(|s| radio_by_label(s, res), "resolution", Some(res))
                .await?;
            if let Some(dur) = spec.duration_sec {
                self.pick_radio(
                    |s| radio_by_duration(s, dur),
                    "duration",
                    Some(&format!("{dur}s")),
                )
                .await?;
            }
        }
        let count_lbl = format!("x{}", spec.count);
        self.pick_radio(
            |s| radio_by_label(s, &count_lbl),
            "output count",
            Some(&count_lbl),
        )
        .await?;

        let final_st: SettingsState = self.probe(&Query::Settings).await?;
        let _ = self.tab.key("Escape", 0).await;
        Ok(final_st.cost)
    }

    async fn pick_aspect(&self, aspect: &str) -> Result<(), FlowError> {
        let st: SettingsState = self.probe(&Query::Settings).await?;
        let icon = aspect_icon(aspect).unwrap_or("");
        if radio_by_icon(&st, icon).is_some() || st.aspect.is_none() {
            return self
                .pick_radio(|s| radio_by_icon(s, icon), "aspect ratio", None)
                .await;
        }
        let btn = st.aspect.unwrap();
        if btn.text.split_whitespace().next() == Some(aspect) {
            return Ok(());
        }
        self.click_ctl(&btn, 500).await?;
        let items: Vec<MenuItemState> = self.probe(&Query::Menu).await?;
        let item = menu_item_aspect(&items, aspect)
            .filter(|i| !i.ctl.disabled)
            .ok_or_else(|| {
                FlowError::new(
                    format!("Aspect ratio '{aspect}' unavailable for model"),
                    FailureKind::Content,
                    "option_locked",
                )
            })?;
        self.click_ctl(&item.ctl, 500).await
    }

    async fn pick_radio<F>(&self, finder: F, what: &str, option: Option<&str>) -> Result<(), FlowError>
    where
        F: Fn(&SettingsState) -> Option<&crate::ui::Radio>,
    {
        let st: SettingsState = self.probe(&Query::Settings).await?;
        let Some(r) = finder(&st) else {
            if let Some(opt) = option {
                let _ = self.tab.key("Escape", 0).await;
                return Err(FlowError::new(
                    format!("Flow option '{opt}' not offered"),
                    FailureKind::Transient,
                    "option_missing",
                ));
            }
            return Err(FlowError::ui_changed(&format!("{what} radio missing")));
        };
        if r.ctl.checked {
            return Ok(());
        }
        if r.ctl.disabled {
            return Err(FlowError::new(
                format!("Option '{what}' is disabled for current settings"),
                FailureKind::Content,
                "option_locked",
            ));
        }
        self.click_ctl(&r.ctl, 350).await
    }

    async fn attach_job_images(&self, spec: &JobSpec) -> Result<(), FlowError> {
        let mut pairs: Vec<(String, &str)> = Vec::new();
        match spec.mode {
            JobMode::VideoFrames => {
                if let Some(s) = &spec.start_image {
                    pairs.push((s.clone(), "start"));
                }
                if let Some(e) = &spec.end_image {
                    pairs.push((e.clone(), "end"));
                }
            }
            JobMode::VideoIngredients | JobMode::Image | JobMode::ImageEdit => {
                if let Some(refs) = &spec.ref_images {
                    for r in refs {
                        pairs.push((r.clone(), "ref"));
                    }
                }
            }
            _ => {}
        }
        if pairs.is_empty() {
            return Ok(());
        }
        self.hooks.stage(JobStage::Images, None);
        for (token, role) in pairs {
            self.attach_image(&token, role).await?;
        }
        Ok(())
    }

    async fn attach_image(&self, token: &str, role: &str) -> Result<(), FlowError> {
        let asset = self.hooks.asset(token).ok_or_else(|| {
            FlowError::new(
                "Reference image is missing on disk",
                FailureKind::Content,
                "asset_missing",
            )
        })?;
        if !asset.file.is_file() {
            return Err(FlowError::new(
                "Reference image file no longer exists",
                FailureKind::Content,
                "asset_missing",
            ));
        }
        let name = upload_name(token, &asset.ext);
        let staged = self.upload_dir.join(&name);
        if !staged.exists() {
            std::fs::create_dir_all(&self.upload_dir)
                .map_err(|e| FlowError::new(e.to_string(), FailureKind::Transient, "upload_dir"))?;
            std::fs::copy(&asset.file, &staged)
                .map_err(|e| FlowError::new(e.to_string(), FailureKind::Transient, "upload_copy"))?;
        }

        let c = self.composer(true).await?;
        let slot = match role {
            "ref" => c.add.as_ref(),
            "start" => c.empty.first(),
            _ => c.empty.last(),
        }
        .ok_or_else(|| FlowError::ui_changed("image attachment slot missing"))?;
        self.click_ctl(slot, 700).await?;

        let existing: Option<PickerOption> = self
            .probe(&Query::Option {
                title: name.clone(),
            })
            .await?;
        if existing.is_none() {
            let p: PickerState = self.probe(&Query::Picker).await?;
            let up = p
                .upload
                .ok_or_else(|| FlowError::ui_changed("picker upload button missing"))?;
            let staged_str = staged.to_string_lossy().into_owned();
            self.tab
                .with_file_chooser(
                    vec![staged_str],
                    || async { self.tab.click(up.x, up.y).await },
                    15_000,
                )
                .await?;

            let deadline =
                tokio::time::Instant::now() + Duration::from_millis(self.timeouts.upload_ms);
            loop {
                let dlg: DialogState = self.probe(&Query::Dialog).await?;
                if dlg.open && dlg.buttons.len() == 2 {
                    let pick = if self.agree_image_rights {
                        agree_button_index(&dlg.buttons)
                    } else {
                        None
                    };
                    let Some(idx) = pick else {
                        return Err(FlowError::new(
                            "Flow requires image rights confirmation",
                            FailureKind::Consent,
                            "image_rights",
                        ));
                    };
                    self.click_ctl(&dlg.buttons[idx].ctl, 600).await?;
                }
                let opt: Option<PickerOption> = self
                    .probe(&Query::Option {
                        title: name.clone(),
                    })
                    .await?;
                if let Some(o) = opt {
                    if o.thumb.as_deref().is_some_and(|t| {
                        t.starts_with("https://flow-content.google/image/") || is_asb_url(t)
                    }) {
                        break;
                    }
                }
                if tokio::time::Instant::now() > deadline {
                    return Err(FlowError::new(
                        "Timed out uploading reference image",
                        FailureKind::Transient,
                        "upload_timeout",
                    ));
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        }

        if let Some(opt) = self
            .probe::<Option<PickerOption>>(&Query::Option { title: name })
            .await?
        {
            if !opt.selected {
                self.tab.click(opt.rect.x, opt.rect.y).await?;
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        }
        let p: PickerState = self.probe(&Query::Picker).await?;
        if p.open {
            if let Some(add_btn) = p.add.filter(|b| !b.disabled) {
                self.click_ctl(&add_btn, 700).await?;
            }
        }
        Ok(())
    }

    async fn type_prompt(
        &self,
        segs: &[PromptSegment],
        refs: &HashMap<String, String>,
        require_settings: bool,
    ) -> Result<(), FlowError> {
        let c = self.composer(require_settings).await?;
        self.click_ctl(c.textbox.as_ref().unwrap(), 250).await?;
        if !c.text.is_empty() {
            #[cfg(target_os = "macos")]
            const SELECT_ALL_MOD: u8 = modifiers::META;
            #[cfg(not(target_os = "macos"))]
            const SELECT_ALL_MOD: u8 = modifiers::CTRL;
            self.tab.key("a", SELECT_ALL_MOD).await?;
            self.tab.key("Backspace", 0).await?;
        }
        let store_title = self
            .store_project_id
            .lock()
            .expect("store_project_id poisoned")
            .as_deref()
            .map(store_title_for)
            .unwrap_or_else(|| self.store_title.clone());

        for seg in segs {
            match seg {
                PromptSegment::Text(t) => {
                    if !t.is_empty() {
                        // Replace literal '@' with fullwidth '＠' so plain text never opens the mention picker.
                        let safe = t.replace('@', "\u{FF20}");
                        self.tab.insert_text(&safe).await?;
                    }
                }
                PromptSegment::Character { id, name } => {
                    let ref_id = refs.get(id).ok_or_else(|| {
                        FlowError::new(
                            format!("Character '{name}' not built on this profile"),
                            FailureKind::Transient,
                            "character_missing",
                        )
                    })?;
                    insert_mention(self, &store_title, name, ref_id).await?;
                }
            }
        }
        Ok(())
    }

    async fn tooltip_cost(&self, btn: &Ctl) -> Option<i64> {
        let _ = self.tab.hover(btn.x - 60.0, btn.y - 50.0).await;
        tokio::time::sleep(Duration::from_millis(250)).await;
        let _ = self.tab.hover(btn.x, btn.y).await;
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let val = self.probe::<Option<i64>>(&Query::Tooltip).await.ok().flatten();
        let _ = self.tab.hover(btn.x - 120.0, btn.y - 120.0).await;
        val
    }

    async fn press(
        &self,
        pid: &str,
        price: i64,
        require_settings: bool,
    ) -> Result<(FlowRefs, HashMap<String, MediaState>), FlowError> {
        self.check_cancelled()?;
        self.hooks.stage(JobStage::Submitting, None);
        let c = self.composer(require_settings).await?;
        let gen_btn = c
            .generate
            .filter(|b| !b.disabled)
            .ok_or_else(|| FlowError::ui_changed("generate button disabled"))?;
        self.check_cancelled()?;

        // Snapshot existing project media IDs before clicking Generate so Flow Ultra's
        // WebChannel path can reliably identify newly created outputs.
        let mut before_media: HashSet<String> = self
            .probe::<Vec<DomMediaItem>>(&Query::Media)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|m| m.media_id)
            .collect();
        for id in self
            .observed_signed
            .lock()
            .expect("observed_signed poisoned")
            .keys()
        {
            before_media.insert(id.clone());
        }

        let feed_mark = self.feed.lock().expect("feed poisoned").len();
        let req_mark = self.requested.lock().expect("requested poisoned").len();
        let wc_mark = *self.webchannel_hits.lock().expect("webchannel_hits poisoned");
        self.hooks.pressing(price);
        self.click_ctl(&gen_btn, 200).await?;

        let (media, scene_id, credits_after) = match self
            .await_submit_or_ultra(pid, feed_mark, req_mark, wc_mark, &before_media)
            .await?
        {
            SubmitOutcome::Classic(frame) => {
                let media: Vec<MediaState> = extract_media(&frame.data)
                    .into_iter()
                    .filter(|m| m.item_id.is_some())
                    .collect();
                if media.is_empty() {
                    return Err(FlowError::new(
                        "Flow accepted submission without returning media IDs — check Flow before retrying",
                        FailureKind::Uncertain,
                        "no_media",
                    ));
                }
                let scene_id = if self.job.spec.mode == JobMode::VideoExtend {
                    let page_url = self
                        .probe::<PageState>(&Query::Page)
                        .await
                        .map(|s| s.url)
                        .unwrap_or_default();
                    scene_id_from(&frame.data, &media[0].media_id)
                        .or_else(|| SCENE_IN_URL_RE.captures(&page_url).map(|c| c[1].to_string()))
                        .or_else(|| {
                            self.job
                                .spec
                                .source
                                .as_ref()
                                .and_then(|s| s.scene_id.clone())
                        })
                } else {
                    None
                };
                (media, scene_id, credits_from(&frame))
            }
            SubmitOutcome::Ultra(media) => {
                let credits = *self.credits.lock().expect("credits poisoned");
                (media, None, credits)
            }
        };

        let refs = FlowRefs {
            project_id: pid.to_string(),
            outputs: media
                .iter()
                .map(|m| FlowOutputRef {
                    media_id: m.media_id.clone(),
                    item_id: m.item_id.clone(),
                })
                .collect(),
            scene_id,
        };
        self.hooks.submitted(&refs, credits_after);
        let known = media
            .into_iter()
            .map(|m| (m.media_id.clone(), m))
            .collect();
        Ok((refs, known))
    }

    async fn await_submit_or_ultra(
        &self,
        pid: &str,
        feed_mark: usize,
        req_mark: usize,
        wc_mark: usize,
        before_media: &HashSet<String>,
    ) -> Result<SubmitOutcome, FlowError> {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(self.timeouts.submit_ms);
        loop {
            self.check_cancelled()?;
            {
                let entries = self.feed.lock().expect("feed poisoned");
                for entry in entries.iter().skip(feed_mark) {
                    let pe = public_error(&entry.body);
                    let submit = entry.frames.iter().find(|f| is_submit_rpc(&f.rpc));
                    if let Some(code) = pe {
                        if submit.is_some()
                            || code.contains("UNUSUAL")
                            || code.contains("SAFETY")
                            || code.contains("POLICY")
                            || code.contains("QUOTA")
                            || code.contains("CREDIT")
                        {
                            return Err(self.flow_error(&code));
                        }
                    }
                    if let Some(f) = submit {
                        if let Some(err_code) = f.error {
                            return Err(self.submit_error(err_code));
                        }
                        return Ok(SubmitOutcome::Classic(f.clone()));
                    }
                }
            }

            // Flow Ultra (Dec 2026) submits direct `/image` and `/video` generations over
            // `streamCreationAgentChat/channel` WebChannel instead of `batchexecute` RPCs.
            let wc_now = *self.webchannel_hits.lock().expect("webchannel_hits poisoned");
            if wc_now > wc_mark {
                let media = self.wait_ultra_outputs(pid, before_media).await?;
                return Ok(SubmitOutcome::Ultra(media));
            }

            if let Ok(s) = self.probe::<PageState>(&Query::Page).await {
                self.assert_account(&s)?;
            }

            if tokio::time::Instant::now() > deadline {
                let sent = self
                    .requested
                    .lock()
                    .expect("requested poisoned")
                    .iter()
                    .skip(req_mark)
                    .any(|ids| ids.iter().any(|id| is_submit_rpc(id)));
                if !sent {
                    return Err(FlowError::new(
                        "Clicked generate but Flow never sent a request",
                        FailureKind::Transient,
                        "not_sent",
                    ));
                }
                return Err(FlowError::new(
                    "Generate was sent but Flow never answered — inspect Flow before retrying",
                    FailureKind::Uncertain,
                    "no_answer",
                ));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    async fn wait_ultra_outputs(
        &self,
        pid: &str,
        before_media: &HashSet<String>,
    ) -> Result<Vec<MediaState>, FlowError> {
        self.hooks.stage(JobStage::Generating, None);
        let kind = kind_of(self.job.spec.mode);
        let want = self.job.spec.count.max(1) as usize;
        let limit = tokio::time::Instant::now()
            + Duration::from_millis(if kind == FlowKind::Image {
                self.timeouts.image_ms
            } else {
                self.timeouts.video_ms
            });

        let mut collected: HashMap<String, MediaState> = HashMap::new();
        let mut first_found_at: Option<tokio::time::Instant> = None;
        let mut probed_video_tiles: HashSet<String> = HashSet::new();

        loop {
            self.check_cancelled()?;

            // 1. Check signed URLs observed directly from network traffic
            {
                let signed = self
                    .observed_signed
                    .lock()
                    .expect("observed_signed poisoned");
                for (mid, (skind, url)) in signed.iter() {
                    if before_media.contains(mid) || *skind != kind || collected.contains_key(mid) {
                        continue;
                    }
                    let mut urls = SignedUrls::default();
                    urls.set_kind(
                        if kind == FlowKind::Video {
                            SignedKind::Video
                        } else {
                            SignedKind::Image
                        },
                        url.clone(),
                    );
                    collected.insert(
                        mid.clone(),
                        MediaState {
                            media_id: mid.clone(),
                            item_id: Some(mid.clone()),
                            project_id: Some(pid.to_string()),
                            status: Some(STATUS_DONE),
                            status_inferred: true,
                            bytes: None,
                            urls,
                        },
                    );
                    if first_found_at.is_none() {
                        first_found_at = Some(tokio::time::Instant::now());
                    }
                }
            }

            // 2. Check newly rendered media tiles in the project DOM
            let mut saw_new_failed_tile: Option<String> = None;
            if let Ok(items) = self.probe::<Vec<DomMediaItem>>(&Query::Media).await {
                for item in items {
                    if before_media.contains(&item.media_id)
                        || collected.contains_key(&item.media_id)
                    {
                        continue;
                    }
                    if item.kind == "failed" {
                        saw_new_failed_tile = Some(item.url);
                        continue;
                    }
                    if kind == FlowKind::Image && item.kind == "image" && item.ready {
                        let dl_url = if item.url.starts_with("https://flow.google.com/asb/") {
                            item.url.clone()
                        } else if is_asb_url(&item.url) {
                            asb_full(&item.url, SignedKind::Image)
                        } else {
                            item.url.clone()
                        };
                        // Resolve real Flow workflow item_id from batchexecute feed if observed.
                        let resolved_item_id = {
                            let entries = self.feed.lock().expect("feed poisoned");
                            entries
                                .iter()
                                .rev()
                                .flat_map(|e| e.frames.iter())
                                .flat_map(|f| extract_media(&f.data))
                                .find(|m| m.media_id == item.media_id && m.item_id.is_some())
                                .and_then(|m| m.item_id)
                        };
                        let mut final_item_id = resolved_item_id.unwrap_or_else(|| item.media_id.clone());
                        if final_item_id == item.media_id
                            && let Ok(p_now) = self.probe::<PageState>(&Query::Page).await
                            && !p_now.url.contains("/edit/")
                        {
                            // Scroll the newly generated image tile into view & click once to read its `/edit/<item_id>`.
                            let encoded_mid =
                                serde_json::to_string(&item.media_id).unwrap_or_else(|_| "\"\"".into());
                            let click_js = format!(
                                r#"(() => {{
                                  const img = [...document.querySelectorAll('img[data-media-id]')].find((i) => i.getAttribute('data-media-id') === {encoded_mid});
                                  if (!img) return null;
                                  img.scrollIntoView({{ block: 'center' }});
                                  const r = img.getBoundingClientRect();
                                  return {{ x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) }};
                                }})()"#
                            );
                            if let Ok(pos) = self.tab.evaluate(&click_js).await
                                && let (Some(tx), Some(ty)) = (
                                    pos.get("x").and_then(Value::as_f64),
                                    pos.get("y").and_then(Value::as_f64),
                                )
                            {
                                tokio::time::sleep(Duration::from_millis(300)).await;
                                let _ = self.tab.click(tx, ty).await;
                                let nav_deadline =
                                    tokio::time::Instant::now() + Duration::from_secs(6);
                                while tokio::time::Instant::now() < nav_deadline {
                                    if let Ok(p2) = self.probe::<PageState>(&Query::Page).await
                                        && let Some(eid) = p2
                                            .url
                                            .rsplit("/edit/")
                                            .next()
                                            .filter(|s| s.len() >= 36 && p2.url.contains("/edit/"))
                                    {
                                        final_item_id = eid[..36].to_string();
                                        break;
                                    }
                                    tokio::time::sleep(Duration::from_millis(300)).await;
                                }
                                let _ = self
                                    .tab
                                    .navigate(&project_url(pid), flowdock_chrome::NAV_REPLY_MS)
                                    .await;
                            }
                        }
                        let mut urls = SignedUrls::default();
                        urls.set_kind(SignedKind::Image, dl_url);
                        collected.insert(
                            item.media_id.clone(),
                            MediaState {
                                media_id: item.media_id.clone(),
                                item_id: Some(final_item_id),
                                project_id: Some(pid.to_string()),
                                status: Some(STATUS_DONE),
                                status_inferred: true,
                                bytes: None,
                                urls,
                            },
                        );
                        if first_found_at.is_none() {
                            first_found_at = Some(tokio::time::Instant::now());
                        }
                    } else if kind == FlowKind::Video {
                        if item.kind == "video" && !item.url.is_empty() {
                            let dl_url = if is_asb_url(&item.url) {
                                asb_full(&item.url, SignedKind::Video)
                            } else {
                                item.url.clone()
                            };
                            let mut urls = SignedUrls::default();
                            urls.set_kind(SignedKind::Video, dl_url);
                            collected.insert(
                                item.media_id.clone(),
                                MediaState {
                                    media_id: item.media_id.clone(),
                                    item_id: Some(item.media_id.clone()),
                                    project_id: Some(pid.to_string()),
                                    status: Some(STATUS_DONE),
                                    status_inferred: true,
                                    bytes: None,
                                    urls,
                                },
                            );
                            if first_found_at.is_none() {
                                first_found_at = Some(tokio::time::Instant::now());
                            }
                        } else if (item.kind == "video_tile" || item.kind == "image")
                            && item.ready
                            && !probed_video_tiles.contains(&item.media_id)
                        {
                            // Flow Ultra renders a completed video tile as `<flow-video-tile>` with a thumbnail `<img>`.
                            // Click the tile (or navigate to `/edit/<id>`) to mount `<video src="https://flow-content.google/video/...">`.
                            probed_video_tiles.insert(item.media_id.clone());
                            if item.kind == "video_tile"
                                && let (Some(tx), Some(ty)) = (item.x, item.y)
                            {
                                let _ = self.tab.click(tx, ty).await;
                            } else {
                                let _ = self
                                    .tab
                                    .navigate(
                                        &edit_url(pid, &item.media_id),
                                        flowdock_chrome::NAV_REPLY_MS,
                                    )
                                    .await;
                            }
                            let resolve_deadline =
                                tokio::time::Instant::now() + Duration::from_secs(18);
                            let mut resolved: Option<(String, String)> = None;
                            while tokio::time::Instant::now() < resolve_deadline {
                                self.check_cancelled()?;
                                if let Ok(edit_items) =
                                    self.probe::<Vec<DomMediaItem>>(&Query::Media).await
                                    && let Some(v) = edit_items
                                        .into_iter()
                                        .find(|m| m.kind == "video" && !m.url.is_empty())
                                {
                                    let real_id = FLOW_SIGNED_MEDIA_RE
                                        .captures(&v.url)
                                        .map(|c| c[2].to_string())
                                        .unwrap_or_else(|| v.media_id.clone());
                                    let dl_u = if v.url.starts_with("https://flow.google.com/asb/") {
                                        v.url
                                    } else if is_asb_url(&v.url) {
                                        asb_full(&v.url, SignedKind::Video)
                                    } else {
                                        v.url
                                    };
                                    resolved = Some((real_id, dl_u));
                                    break;
                                }
                                if let Some((mid, u)) = self
                                    .observed_signed
                                    .lock()
                                    .expect("observed_signed poisoned")
                                    .iter()
                                    .find(|(k, (fk, _))| {
                                        *fk == FlowKind::Video && !before_media.contains(*k)
                                    })
                                    .map(|(k, (_, u))| (k.clone(), u.clone()))
                                {
                                    resolved = Some((mid, u));
                                    break;
                                }
                                tokio::time::sleep(Duration::from_millis(500)).await;
                            }
                            if let Some((real_mid, u)) = resolved {
                                let edit_item_id = self
                                    .probe::<PageState>(&Query::Page)
                                    .await
                                    .ok()
                                    .and_then(|p| {
                                        p.url
                                            .rsplit("/edit/")
                                            .next()
                                            .filter(|s| s.len() >= 36)
                                            .map(|s| s[..36].to_string())
                                    })
                                    .unwrap_or_else(|| real_mid.clone());
                                let mut urls = SignedUrls::default();
                                urls.set_kind(SignedKind::Video, u);
                                collected.insert(
                                    real_mid.clone(),
                                    MediaState {
                                        media_id: real_mid,
                                        item_id: Some(edit_item_id),
                                        project_id: Some(pid.to_string()),
                                        status: Some(STATUS_DONE),
                                        status_inferred: true,
                                        bytes: None,
                                        urls,
                                    },
                                );
                                if first_found_at.is_none() {
                                    first_found_at = Some(tokio::time::Instant::now());
                                }
                            }
                            let _ = self
                                .tab
                                .navigate(&project_url(pid), flowdock_chrome::NAV_REPLY_MS)
                                .await;
                        }
                    }
                }
            }

            if collected.len() >= want {
                return Ok(collected.into_values().collect());
            }
            if let Some(t0) = first_found_at
                && t0.elapsed() > Duration::from_secs(6)
                && !collected.is_empty()
            {
                return Ok(collected.into_values().collect());
            }
            if let Some(reason) = saw_new_failed_tile
                && collected.is_empty()
            {
                let (kind, code) = classify_tile_failure(&reason);
                return Err(FlowError::new(
                    format!("Google Flow generation failed: {reason}"),
                    kind,
                    code,
                ));
            }

            if let Ok(s) = self.probe::<PageState>(&Query::Page).await {
                self.assert_account(&s)?;
                if let Some(snack) = &s.snack {
                    let low = snack.to_lowercase();
                    if low.contains("policy")
                        || low.contains("violat")
                        || low.contains("unsafe")
                        || low.contains("blocked")
                    {
                        return Err(FlowError::new(
                            format!("Flow rejected generation: {snack}"),
                            FailureKind::Content,
                            "content_policy",
                        ));
                    }
                    if low.contains("credit") || low.contains("quota") || low.contains("limit") {
                        return Err(FlowError::new(
                            format!("Flow quota/credit limit: {snack}"),
                            FailureKind::Quota,
                            "quota",
                        ));
                    }
                }
            }

            if tokio::time::Instant::now() > limit {
                return Err(FlowError::new(
                    "Timed out waiting for Flow Ultra generation output",
                    FailureKind::Transient,
                    "generate_timeout",
                ));
            }
            tokio::time::sleep(Duration::from_millis(1200)).await;
        }
    }

    async fn wait_outputs(
        &self,
        pid: &str,
        refs: &FlowRefs,
        known: &mut HashMap<String, MediaState>,
    ) -> Result<(), FlowError> {
        let ids: Vec<String> = refs
            .outputs
            .iter()
            .map(|o| o.media_id.clone())
            .filter(|id| !self.job.saved.contains(id))
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        self.hooks.stage(JobStage::Generating, None);
        let kind = kind_of(self.job.spec.mode);
        let resumed = self.job.flow.is_some();

        if resumed {
            self.tab
                .navigate(&project_url(pid), flowdock_chrome::NAV_REPLY_MS)
                .await?;
        } else if let Some(light_mutex) = &self.light {
            let mut light = light_mutex.lock().await;
            if light.watch(&ids, kind, known, &self.job.saved, pid).await? == WatchResult::Done {
                return Ok(());
            }
        }

        let limit = tokio::time::Instant::now()
            + Duration::from_millis(if kind == FlowKind::Image {
                self.timeouts.image_ms
            } else {
                self.timeouts.video_ms
            });
        let mut cursor = 0usize;
        let mut last_news = tokio::time::Instant::now();

        loop {
            self.check_cancelled()?;
            {
                let entries = self.feed.lock().expect("feed poisoned");
                for entry in entries.iter().skip(cursor) {
                    for f in &entry.frames {
                        for m in extract_media(&f.data) {
                            if !ids.contains(&m.media_id) {
                                continue;
                            }
                            let merged = merge_media(known.get(&m.media_id), m);
                            known.insert(merged.media_id.clone(), merged);
                            last_news = tokio::time::Instant::now();
                        }
                    }
                    if let Some(pe) = public_error(&entry.body) {
                        if pe.contains("UNUSUAL") {
                            return Err(self.flow_error(&pe));
                        }
                    }
                }
                cursor = entries.len();
            }

            // Also observe signed URLs and ready DOM media items matching tracked IDs
            // (covers Flow Ultra edit/extend flows that push status outside batchexecute).
            {
                let signed = self
                    .observed_signed
                    .lock()
                    .expect("observed_signed poisoned");
                for id in &ids {
                    if let Some((skind, url)) = signed.get(id)
                        && *skind == kind
                    {
                        let mut urls = SignedUrls::default();
                        urls.set_kind(
                            if kind == FlowKind::Video {
                                SignedKind::Video
                            } else {
                                SignedKind::Image
                            },
                            url.clone(),
                        );
                        let merged = merge_media(
                            known.get(id),
                            MediaState {
                                media_id: id.clone(),
                                item_id: None,
                                project_id: Some(pid.to_string()),
                                status: Some(STATUS_DONE),
                                status_inferred: false,
                                bytes: None,
                                urls,
                            },
                        );
                        known.insert(id.clone(), merged);
                        last_news = tokio::time::Instant::now();
                    }
                }
            }
            if !self.tab.is_closed()
                && let Ok(dom_items) = self.probe::<Vec<DomMediaItem>>(&Query::Media).await
            {
                for item in dom_items {
                    if !ids.contains(&item.media_id) {
                        continue;
                    }
                    let ready_match = (kind == FlowKind::Image && item.kind == "image" && item.ready)
                        || (kind == FlowKind::Video && item.kind == "video" && !item.url.is_empty());
                    if ready_match {
                        let dl_url = if item.url.starts_with("https://flow.google.com/asb/") {
                            item.url.clone()
                        } else if is_asb_url(&item.url) {
                            asb_full(
                                &item.url,
                                if kind == FlowKind::Video {
                                    SignedKind::Video
                                } else {
                                    SignedKind::Image
                                },
                            )
                        } else {
                            item.url.clone()
                        };
                        let mut urls = SignedUrls::default();
                        urls.set_kind(
                            if kind == FlowKind::Video {
                                SignedKind::Video
                            } else {
                                SignedKind::Image
                            },
                            dl_url,
                        );
                        let merged = merge_media(
                            known.get(&item.media_id),
                            MediaState {
                                media_id: item.media_id.clone(),
                                item_id: None,
                                project_id: Some(pid.to_string()),
                                status: Some(STATUS_DONE),
                                status_inferred: false,
                                bytes: None,
                                urls,
                            },
                        );
                        known.insert(item.media_id, merged);
                        last_news = tokio::time::Instant::now();
                    }
                }
            }

            let open: Vec<&String> = ids
                .iter()
                .filter(|id| !is_failed_status(known.get(*id).and_then(|m| m.status)))
                .collect();
            if open.is_empty() {
                return Err(FlowError::new(
                    "Flow reported generation failed",
                    FailureKind::Generation,
                    "status_failed",
                ));
            }
            if open
                .iter()
                .all(|id| is_media_ready(known.get(*id), kind))
            {
                return Ok(());
            }
            if resumed && last_news.elapsed() > Duration::from_secs(6) {
                if let Ok(p) = self.probe::<PageState>(&Query::Page).await
                    && p.composer
                        .as_ref()
                        .is_some_and(|c| c.agent_settings.is_some())
                    && refs.outputs.iter().all(|o| o.item_id.is_some())
                {
                    return Ok(());
                }
            }
            if resumed && last_news.elapsed() > Duration::from_secs(45) {
                return Ok(());
            }
            if tokio::time::Instant::now() > limit {
                return Err(FlowError::new(
                    "Timed out waiting for Flow generation",
                    FailureKind::Transient,
                    "generate_timeout",
                ));
            }
            if last_news.elapsed() > Duration::from_millis(self.timeouts.nudge_ms) {
                last_news = tokio::time::Instant::now();
                let _ = self
                    .tab
                    .navigate(&project_url(pid), flowdock_chrome::NAV_REPLY_MS)
                    .await;
            }
            tokio::time::sleep(Duration::from_millis(1000)).await;
        }
    }

    async fn download_all(
        &self,
        pid: &str,
        refs: &FlowRefs,
        known: &HashMap<String, MediaState>,
    ) -> Result<(), FlowError> {
        self.hooks.stage(JobStage::Downloading, None);
        let kind = kind_of(self.job.spec.mode);
        let mut lost = Vec::new();

        for (idx, out) in refs.outputs.iter().enumerate() {
            if self.job.saved.contains(&out.media_id) {
                continue;
            }
            if is_failed_status(known.get(&out.media_id).and_then(|m| m.status)) {
                lost.push(out.media_id.clone());
                continue;
            }

            let mut url = known
                .get(&out.media_id)
                .and_then(|m| m.urls.get(kind))
                .map(ToString::to_string);

            if url.is_none() && kind == FlowKind::Image {
                if let Ok(Value::Object(map)) = self
                    .tab
                    .evaluate(&probe_expression(&Query::Images))
                    .await
                {
                    if let Some(u) = map.get(&out.media_id).and_then(Value::as_str) {
                        url = Some(if u.starts_with("https://flow.google.com/asb/") {
                            u.to_string()
                        } else if is_asb_url(u) {
                            asb_full(u, SignedKind::Image)
                        } else {
                            u.to_string()
                        });
                    }
                }
            }

            if (url.is_none() || url.as_deref().is_some_and(is_asb_url)) && self.tab.is_closed() {
                return Err(FlowError::new(
                    "Need Chrome to fetch signed URL — resuming in Flow tab",
                    FailureKind::Transient,
                    "light_recover",
                ));
            }

            let mut download_url = match url {
                Some(u) => u,
                None => {
                    let Some(item_id) = &out.item_id else {
                        return Err(FlowError::new(
                            "Missing Flow item ID to resolve download URL",
                            FailureKind::Transient,
                            "no_item",
                        ));
                    };
                    self.url_from_edit_view(pid, &out.media_id, item_id, kind)
                        .await?
                }
            };

            let dest = self.hooks.dest_base(idx as u32);
            let result = if download_url.starts_with("https://flow.google.com/asb/")
                && !self.tab.is_closed()
            {
                self.download_via_tab(&download_url, &dest).await?
            } else {
                match self.hooks.download(&download_url, &dest).await {
                    Ok(r) => r,
                    Err(e) => {
                        let mut recovered: Option<DownloadResult> = None;
                        if !self.tab.is_closed() {
                            if is_allowed_media_url(&download_url) {
                                recovered = self.download_via_tab(&download_url, &dest).await.ok();
                            }
                            if recovered.is_none()
                                && kind == FlowKind::Image
                                && let Ok(Value::Object(map)) = self
                                    .tab
                                    .evaluate(&probe_expression(&Query::Images))
                                    .await
                                && let Some(dom_url) =
                                    map.get(&out.media_id).and_then(Value::as_str)
                            {
                                recovered = self.download_via_tab(dom_url, &dest).await.ok();
                            }
                        }
                        if let Some(r) = recovered {
                            r
                        } else if let Some(light_mutex) = &self.light {
                            let light = light_mutex.lock().await;
                            if light.tracking() != TrackingMode::Browser {
                                if let Some(fresh) = light.refresh_url(&out.media_id, kind).await {
                                    if fresh != download_url {
                                        download_url = fresh;
                                        self.hooks.download(&download_url, &dest).await?
                                    } else if light.tracking() == TrackingMode::Closed {
                                        return Err(FlowError::new(
                                            "Download failed while Chrome closed — resuming in Flow tab",
                                            FailureKind::Transient,
                                            "light_recover",
                                        ));
                                    } else {
                                        return Err(e);
                                    }
                                } else if light.tracking() == TrackingMode::Closed {
                                    return Err(FlowError::new(
                                        "Download failed while Chrome closed — resuming in Flow tab",
                                        FailureKind::Transient,
                                        "light_recover",
                                    ));
                                } else {
                                    return Err(e);
                                }
                            } else {
                                return Err(e);
                            }
                        } else {
                            return Err(e);
                        }
                    }
                }
            };

            self.hooks.output(idx as u32, &out.media_id, &result);
        }

        if !lost.is_empty() {
            if lost.len() == refs.outputs.len() {
                return Err(FlowError::new(
                    "Flow produced no outputs for this job",
                    FailureKind::Generation,
                    "status_failed",
                ));
            }
            self.hooks.lost(&lost, refs.outputs.len());
        }
        Ok(())
    }

    async fn url_from_edit_view(
        &self,
        pid: &str,
        media_id: &str,
        item_id: &str,
        kind: FlowKind,
    ) -> Result<String, FlowError> {
        let mark = self.feed.lock().expect("feed poisoned").len();
        self.tab
            .navigate(&edit_url(pid, item_id), flowdock_chrome::NAV_REPLY_MS)
            .await?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(self.timeouts.url_ms);
        loop {
            self.check_cancelled()?;
            {
                let entries = self.feed.lock().expect("feed poisoned");
                for entry in entries.iter().skip(mark) {
                    for f in &entry.frames {
                        if let Some(hit) = signed_urls(&f.data)
                            .get(media_id)
                            .and_then(|s| s.get(kind))
                        {
                            return Ok(hit.to_string());
                        }
                        if let Some(m) = extract_media(&f.data)
                            .into_iter()
                            .find(|m| m.media_id == media_id)
                        {
                            if is_failed_status(m.status) {
                                return Err(FlowError::new(
                                    "Flow reported generation failed",
                                    FailureKind::Generation,
                                    "status_failed",
                                ));
                            }
                        }
                    }
                }
            }
            if let Some((_, u)) = self
                .observed_signed
                .lock()
                .expect("observed_signed poisoned")
                .get(media_id)
                .filter(|(k, _)| *k == kind)
            {
                return Ok(u.clone());
            }
            if let Ok(dom_items) = self.probe::<Vec<DomMediaItem>>(&Query::Media).await {
                if kind == FlowKind::Video {
                    if let Some(v) = dom_items.iter().find(|m| {
                        m.kind == "video"
                            && !m.url.is_empty()
                            && (m.media_id == media_id || m.url.contains(media_id))
                    }) {
                        return Ok(v.url.clone());
                    }
                    if let Some(v) = dom_items
                        .iter()
                        .find(|m| m.kind == "video" && !m.url.is_empty())
                    {
                        return Ok(v.url.clone());
                    }
                } else if let Some(img) = dom_items.iter().find(|m| {
                    m.kind == "image"
                        && m.ready
                        && !m.url.is_empty()
                        && (m.media_id == media_id || m.url.contains(media_id))
                }) {
                    return Ok(img.url.clone());
                }
            }
            if tokio::time::Instant::now() > deadline {
                return Err(FlowError::new(
                    "Timed out resolving signed media URL from Flow",
                    FailureKind::Transient,
                    "no_url",
                ));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    async fn upscale(&self) -> Result<(), FlowError> {
        let src = self.job.spec.source.as_ref().ok_or_else(|| {
            FlowError::new(
                "Missing source video for upscale",
                FailureKind::Content,
                "no_source",
            )
        })?;
        let to = self.job.spec.upscale_to.unwrap_or(UpscaleTarget::P1080);
        let want = upscaled_media_id(&src.media_id, to);
        if self.job.saved.contains(&want) {
            return Ok(());
        }
        if self.job.flow.is_some() {
            let url = self
                .url_from_edit_view(&src.project_id, &want, &src.item_id, FlowKind::Video)
                .await?;
            let result = self
                .hooks
                .download(&url, &self.hooks.dest_base(0))
                .await?;
            self.hooks.output(0, &want, &result);
            return Ok(());
        }

        self.tab.set_downloads("deny").await?;
        let res = async {
            self.tab
                .navigate(
                    &edit_url(&src.project_id, &src.item_id),
                    flowdock_chrome::NAV_REPLY_MS,
                )
                .await?;
            let e: EditViewState = self.probe(&Query::Edit).await?;
            let dl_btn = e.download.filter(|b| !b.disabled).ok_or_else(|| {
                FlowError::new(
                    "Source video Download button not found",
                    FailureKind::Content,
                    "source_missing",
                )
            })?;
            let mark = self.feed.lock().expect("feed poisoned").len();
            self.click_ctl(&dl_btn, 700).await?;
            let items: Vec<MenuItemState> = self.probe(&Query::Menu).await?;
            let item = menu_item_upscale(&items, to).ok_or_else(|| {
                FlowError::new(
                    "Upscale option unavailable for this video",
                    FailureKind::Content,
                    "upscale_missing",
                )
            })?;
            if item.ctl.disabled {
                return Err(FlowError::new(
                    "Upscale option disabled (requires paid plan)",
                    FailureKind::Content,
                    "upscale_disabled",
                ));
            }
            let shown = menu_item_price(&item.label, &item.ctl.text);
            let est = estimate_credits(&self.job.spec);
            let gate = if self.job.spec.model == "omni-1.2-flash" {
                self.hooks.check_price(shown, est, Some((est, "Upscale")))
            } else if shown.is_some_and(|p| p > 0) {
                GateResult::Denied {
                    code: "upscale_price",
                    message: format!("Flow quoted {} credits for upscale", shown.unwrap()),
                }
            } else {
                GateResult::Ok { price: 0 }
            };
            let price = match gate {
                GateResult::Ok { price } => price,
                GateResult::Denied { code, message } => {
                    return Err(FlowError::new(message, FailureKind::Price, code));
                }
            };
            self.hooks.pressing(price);
            self.click_ctl(&item.ctl, 600).await?;

            let refs = FlowRefs {
                project_id: src.project_id.clone(),
                outputs: vec![FlowOutputRef {
                    media_id: want.clone(),
                    item_id: Some(src.item_id.clone()),
                }],
                scene_id: None,
            };
            let deadline =
                tokio::time::Instant::now() + Duration::from_millis(self.timeouts.upscale_ms);
            let mut reported = false;
            let mut cursor = mark;
            let url = loop {
                let mut found_url = None;
                {
                    let entries = self.feed.lock().expect("feed poisoned");
                    for entry in entries.iter().skip(cursor) {
                        if let Some(pe) = public_error(&entry.body) {
                            return Err(self.flow_error(&pe));
                        }
                        for f in &entry.frames {
                            if f.rpc == UPSCALE_RPC {
                                if let Some(err_code) = f.error {
                                    return Err(self.submit_error(err_code));
                                }
                            }
                            if let Some(m) = extract_media(&f.data)
                                .into_iter()
                                .find(|x| x.media_id == want)
                            {
                                if !reported {
                                    reported = true;
                                    self.hooks.submitted(
                                        &refs,
                                        if f.rpc == UPSCALE_RPC {
                                            credits_from(f)
                                        } else {
                                            None
                                        },
                                    );
                                }
                                if is_failed_status(m.status) {
                                    return Err(FlowError::new(
                                        "Flow upscale failed",
                                        FailureKind::Generation,
                                        "status_failed",
                                    ));
                                }
                            }
                            if let Some(u) =
                                signed_urls(&f.data).get(&want).and_then(|s| s.video.clone())
                            {
                                found_url = Some(u);
                            }
                        }
                    }
                    cursor = entries.len();
                }
                if let Some(u) = found_url {
                    break u;
                }
                if tokio::time::Instant::now() > deadline {
                    return Err(FlowError::new(
                        "Timed out waiting for upscale",
                        FailureKind::Transient,
                        "upscale_timeout",
                    ));
                }
                tokio::time::sleep(Duration::from_millis(1000)).await;
            };
            if !reported {
                self.hooks.submitted(&refs, None);
            }
            let result = self
                .hooks
                .download(&url, &self.hooks.dest_base(0))
                .await?;
            self.hooks.output(0, &want, &result);
            Ok(())
        }
        .await;

        let _ = self.tab.set_downloads("default").await;
        res
    }

    async fn download_via_tab(
        &self,
        url: &str,
        dest_base: &std::path::Path,
    ) -> Result<DownloadResult, FlowError> {
        use base64::Engine as _;
        if !is_allowed_media_url(url) {
            return Err(FlowError::new(
                "Refused download from non-Google media host",
                FailureKind::Content,
                "host_refused",
            ));
        }
        let fetch_url = if let Some(rest) = url.strip_prefix("https://lh3.googleusercontent.com/asb/") {
            format!("https://flow.google.com/asb/{rest}")
        } else {
            url.to_string()
        };
        let encoded_url = serde_json::to_string(&fetch_url).unwrap_or_else(|_| "\"\"".into());
        let expr = format!(
            r#"(async () => {{
              const resp = await fetch({encoded_url}, {{ credentials: 'include' }});
              if (!resp.ok) throw new Error('HTTP ' + resp.status);
              const buf = new Uint8Array(await resp.arrayBuffer());
              const chunks = [];
              const step = 0x8000;
              for (let i = 0; i < buf.length; i += step) {{
                chunks.push(String.fromCharCode.apply(null, buf.subarray(i, i + step)));
              }}
              return btoa(chunks.join(''));
            }})()"#
        );
        let val = self.tab.evaluate(&expr).await?;
        let b64 = val.as_str().ok_or_else(|| {
            FlowError::new(
                "Browser media fetch returned non-string payload",
                FailureKind::Transient,
                "tab_fetch_bad_payload",
            )
        })?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| {
                FlowError::new(
                    format!("Failed to decode browser media payload: {e}"),
                    FailureKind::Transient,
                    "tab_fetch_b64",
                )
            })?;
        save_media_bytes(&bytes, dest_base, 512 * 1024 * 1024).map_err(FlowError::from)
    }

    async fn click_ctl(&self, c: &Ctl, settle_ms: u64) -> Result<(), FlowError> {
        self.tab.click(c.x, c.y).await?;
        tokio::time::sleep(Duration::from_millis(settle_ms)).await;
        Ok(())
    }

    fn submit_error(&self, code: i64) -> FlowError {
        match code {
            8 => FlowError::new(
                "Flow reported insufficient credits or quota",
                FailureKind::Quota,
                "rpc_8",
            ),
            7 | 16 => FlowError::new(
                "Flow rejected credentials — Google session may have expired",
                FailureKind::SignedOut,
                format!("rpc_{code}"),
            ),
            3 | 9 => FlowError::new(
                "Flow rejected prompt or reference content",
                FailureKind::Content,
                format!("rpc_{code}"),
            ),
            _ => FlowError::new(
                format!("Flow rejected submission (code {code})"),
                FailureKind::Transient,
                format!("rpc_{code}"),
            ),
        }
    }

    fn flow_error(&self, code: &str) -> FlowError {
        let kind = if code.contains("UNUSUAL") {
            FailureKind::Unusual
        } else if code.contains("QUOTA") || code.contains("CREDIT") || code.contains("INSUFFICIENT")
        {
            FailureKind::Quota
        } else if code.contains("SAFETY")
            || code.contains("POLICY")
            || code.contains("BLOCK")
            || code.contains("RAI")
            || code.contains("HARM")
        {
            FailureKind::Content
        } else {
            FailureKind::Generation
        };
        FlowError::new(describe_flow_error(code), kind, code)
    }

    fn assert_account(&self, s: &PageState) -> Result<(), FlowError> {
        if s.challenge {
            return Err(FlowError::new(
                "Google presented a reCAPTCHA challenge — resolve manually then resume profile",
                FailureKind::Unusual,
                "challenge",
            ));
        }
        if s.sign_in && !s.account {
            return Err(FlowError::new(
                "Google sign-in required",
                FailureKind::SignedOut,
                "signed_out",
            ));
        }
        Ok(())
    }
}

#[async_trait]
impl CharacterAct for FlowDriver {
    fn ui_ms(&self) -> u64 {
        self.timeouts.ui_ms
    }
    fn page_ms(&self) -> u64 {
        self.timeouts.page_ms
    }
    fn upload_ms(&self) -> u64 {
        self.timeouts.upload_ms
    }
    async fn navigate(&self, url: &str) -> Result<(), FlowError> {
        self.tab
            .navigate(url, flowdock_chrome::NAV_REPLY_MS)
            .await?;
        Ok(())
    }
    async fn page(&self) -> Result<PageState, FlowError> {
        self.probe(&Query::Page).await
    }
    async fn probe_json(&self, q: &Query) -> Result<Value, FlowError> {
        Ok(self.tab.evaluate(&probe_expression(q)).await?)
    }
    async fn click_point(&self, x: f64, y: f64, settle_ms: u64) -> Result<(), FlowError> {
        self.tab.click(x, y).await?;
        tokio::time::sleep(Duration::from_millis(settle_ms)).await;
        Ok(())
    }
    async fn key(&self, name: &str, mods: u8) -> Result<(), FlowError> {
        self.tab.key(name, mods).await?;
        Ok(())
    }
    async fn insert_text(&self, text: &str) -> Result<(), FlowError> {
        self.tab.insert_text(text).await?;
        Ok(())
    }
    async fn with_file_chooser_click(
        &self,
        files: Vec<String>,
        x: f64,
        y: f64,
    ) -> Result<(), FlowError> {
        self.tab
            .with_file_chooser(files, || async { self.tab.click(x, y).await }, 15_000)
            .await?;
        Ok(())
    }
    async fn sleep(&self, ms: u64) -> Result<(), FlowError> {
        tokio::time::sleep(Duration::from_millis(ms)).await;
        Ok(())
    }
    fn assert_account(&self, s: &PageState) -> Result<(), FlowError> {
        FlowDriver::assert_account(self, s)
    }
}

pub fn prompt_with_alpha_hint(prompt: &str, transparent_bg: Option<bool>) -> String {
    let trimmed = prompt.trim();
    if transparent_bg == Some(true)
        && !trimmed.to_ascii_lowercase().contains("transparent")
        && !trimmed.to_ascii_lowercase().contains("alpha")
    {
        if trimmed.is_empty() {
            "Isolated subject on a pure transparent alpha background (RGBA PNG)".to_string()
        } else {
            format!("{trimmed}, isolated on a pure transparent alpha background (RGBA PNG)")
        }
    } else {
        prompt.to_string()
    }
}

pub fn pick_segment_item<'a>(
    segments: &'a [SegmentItemState],
    spec: &SegmentEditSpec,
) -> Option<&'a SegmentItemState> {
    if let Some(target_box) = &spec.target_box {
        let tx = target_box.x_pm as f64 + target_box.w_pm as f64 / 2.0;
        let ty = target_box.y_pm as f64 + target_box.h_pm as f64 / 2.0;
        if let Some(hit) = segments
            .iter()
            .filter(|s| {
                spec.target_label.is_empty()
                    || s.label.eq_ignore_ascii_case(&spec.target_label)
            })
            .min_by(|a, b| {
                let da = ((a.x_pm as f64 + a.w_pm as f64 / 2.0) - tx).hypot(
                    (a.y_pm as f64 + a.h_pm as f64 / 2.0) - ty,
                );
                let db = ((b.x_pm as f64 + b.w_pm as f64 / 2.0) - tx).hypot(
                    (b.y_pm as f64 + b.h_pm as f64 / 2.0) - ty,
                );
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
        {
            return Some(hit);
        }
    }
    let want = spec.target_label.trim().to_ascii_lowercase();
    if !want.is_empty() {
        if let Some(exact) = segments
            .iter()
            .find(|s| s.label.trim().to_ascii_lowercase() == want)
        {
            return Some(exact);
        }
        if let Some(sub) = segments
            .iter()
            .find(|s| s.label.trim().to_ascii_lowercase().contains(&want))
        {
            return Some(sub);
        }
    }
    segments.first()
}

/// Standalone Flow Ultra object-segmentation probe for `StudioService::inspect_image_segments`.
pub async fn probe_image_segments(
    tab: &TabControl,
    src: &UpscaleSource,
) -> Result<Vec<ImageSegmentBox>, FlowError> {
    let want_url = edit_url(&src.project_id, &src.item_id);
    let already_there = tab
        .evaluate(&probe_expression(&Query::Edit))
        .await
        .ok()
        .and_then(|v| serde_json::from_value::<EditViewState>(v).ok())
        .is_some_and(|e| e.url.contains(&src.item_id) && (e.image_editor || e.stage_edit_pill.is_some()));
    if !already_there {
        tab.navigate(&want_url, flowdock_chrome::NAV_REPLY_MS)
            .await?;
        let ready_deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while tokio::time::Instant::now() < ready_deadline {
            if let Ok(v) = tab.evaluate(&probe_expression(&Query::Edit)).await
                && let Ok(e) = serde_json::from_value::<EditViewState>(v)
                && (e.image_editor || e.stage_edit_pill.is_some())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }

    let initial_val = tab.evaluate(&probe_expression(&Query::Segments)).await?;
    let initial: SegmentOverlayState = serde_json::from_value(initial_val)
        .map_err(|e| FlowError::ui_changed(&format!("segments probe decode failed: {e}")))?;
    if initial.segments.is_empty() {
        let btn = initial
            .select_tool
            .filter(|b| !b.disabled)
            .ok_or_else(|| FlowError::ui_changed("Select tool button missing on image stage"))?;
        tab.click(btn.x, btn.y).await?;
        tokio::time::sleep(Duration::from_millis(900)).await;
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(22);
    let mut nudged = false;
    loop {
        if let Ok(val) = tab.evaluate(&probe_expression(&Query::Segments)).await
            && let Ok(ov) = serde_json::from_value::<SegmentOverlayState>(val)
        {
            if !ov.segments.is_empty() {
                return Ok(ov
                    .segments
                    .into_iter()
                    .map(|s| ImageSegmentBox {
                        id: s.id,
                        label: s.label,
                        x_pm: s.x_pm,
                        y_pm: s.y_pm,
                        w_pm: s.w_pm,
                        h_pm: s.h_pm,
                    })
                    .collect());
            }
            if !nudged
                && tokio::time::Instant::now() + Duration::from_secs(8) > deadline
                && let Some(st) = ov.stage
            {
                nudged = true;
                let _ = tab.hover(st.x + st.w / 2.0, st.y + st.h / 2.0).await;
            }
        }
        if tokio::time::Instant::now() > deadline {
            return Ok(Vec::new());
        }
        tokio::time::sleep(Duration::from_millis(450)).await;
    }
}

/// Parses a non-negative credit count from UI text or aria-label snippets
/// (e.g. `"9,706 credits"`, `"1,200 AI credits"`, `"4,500 积分"`, `"2,400 クレジット"`, `"Credits: 850"`).
pub fn parse_credits_from_text(raw: &str) -> Option<i64> {
    static CREDITS_AFTER_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(\d{1,3}(?:,\d{3})+|\d{1,7})\s*(?:ai\s+)?(?:credits?|cr\b|积分|積分|クレジット|点数|點數)").unwrap()
    });
    static CREDITS_BEFORE_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:ai\s+)?(?:credits?|积分|積分|クレジット)\s*[:：]?\s*(\d{1,3}(?:,\d{3})+|\d{1,7})\b").unwrap()
    });
    let parse_num = |s: &str| -> Option<i64> {
        let cleaned: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
        let n = cleaned.parse::<i64>().ok()?;
        (0..=100_000_000).contains(&n).then_some(n)
    };
    if let Some(cap) = CREDITS_AFTER_RE.captures(raw)
        && let Some(n) = parse_num(&cap[1])
    {
        return Some(n);
    }
    if let Some(cap) = CREDITS_BEFORE_RE.captures(raw)
        && let Some(n) = parse_num(&cap[1])
    {
        return Some(n);
    }
    None
}

/// Lightweight 0-credit probe that opens `flow.google.com/` in a controlled tab,
/// captures the `nzlxg` credits RPC (falling back to read-only header DOM inspection),
/// and returns the account's current credit balance without triggering any mutation.
pub async fn probe_account_credits(
    tab: &TabControl,
    timeout_ms: u64,
) -> Result<Option<i64>, FlowError> {
    const DOM_CREDITS_JS: &str = r#"(() => {
        const href = String(location.href || "");
        if (/accounts\.google\.com/i.test(href)) {
            return { signedOut: true, texts: [] };
        }
        const seen = new Set();
        const texts = [];
        const add = (s) => {
            const t = String(s || "").replace(/\s+/g, " ").trim();
            if (t && t.length <= 120 && !seen.has(t)) {
                seen.add(t);
                texts.push(t);
            }
        };
        const nodes = document.querySelectorAll(
            'header button, header a, header [role="button"], header [aria-label], nav [aria-label], [aria-label*="credit" i], [aria-label*="积分"], [aria-label*="積分"], [aria-label*="クレジット"], [data-testid*="credit" i]'
        );
        for (const el of nodes) {
            const r = el.getBoundingClientRect();
            if (r.width === 0 && r.height === 0) continue;
            add(el.getAttribute("aria-label"));
            add(el.getAttribute("title"));
            add(el.textContent);
            if (texts.length >= 40) break;
        }
        return { signedOut: false, texts };
    })()"#;

    tab.enable_network().await?;
    let mut resp_rx = tab.subscribe_responses();
    tab.navigate("https://flow.google.com/", flowdock_chrome::NAV_REPLY_MS)
        .await?;

    let deadline =
        tokio::time::Instant::now() + Duration::from_millis(timeout_ms.clamp(4_000, 30_000));
    let mut dom_tick = tokio::time::interval(Duration::from_millis(1200));
    dom_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let started = tokio::time::Instant::now();

    let result = loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break Ok(None);
        }
        let rem = deadline.saturating_duration_since(now);
        tokio::select! {
            recv = tokio::time::timeout(rem, resp_rx.recv()) => {
                match recv {
                    Ok(Ok(ObservedResponse { url, body, .. })) => {
                        if !is_batch_execute(&url) {
                            continue;
                        }
                        if let Some(c) = parse_batch_execute(&body).iter().find_map(credits_from) {
                            break Ok(Some(c));
                        }
                    }
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => break Ok(None),
                    Err(_) => break Ok(None),
                }
            }
            _ = dom_tick.tick() => {
                if started.elapsed() < Duration::from_millis(2200) {
                    continue;
                }
                if let Ok(val) = tab.evaluate(DOM_CREDITS_JS).await {
                    if val.get("signedOut").and_then(Value::as_bool) == Some(true) {
                        break Ok(None);
                    }
                    if let Some(arr) = val.get("texts").and_then(Value::as_array)
                        && let Some(c) = arr
                            .iter()
                            .filter_map(Value::as_str)
                            .find_map(parse_credits_from_text)
                    {
                        break Ok(Some(c));
                    }
                }
            }
        }
    };

    tab.dispose();
    result
}

fn normalize_model_label(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '-' | '–' | '—' | '_' | '·' => ' ',
            _ => c.to_ascii_lowercase(),
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn model_btn_matches_menu(btn_text: &str, model_menu: &str) -> bool {
    let target = normalize_model_label(model_menu);
    if target.is_empty() {
        return false;
    }
    let btn = normalize_model_label(btn_text);
    btn == target
        || btn
            .find(&target)
            .is_some_and(|idx| {
                let after = &btn[idx + target.len()..];
                after.is_empty() || after.starts_with(' ')
            })
}

fn pick_model_menu_item<'a>(
    items: &'a [MenuItemState],
    model_menu: &str,
) -> Option<&'a MenuItemState> {
    if let Some(hit) = items.iter().find(|i| i.label == model_menu) {
        return Some(hit);
    }
    let target = normalize_model_label(model_menu);
    if target.is_empty() {
        return None;
    }
    if let Some(hit) = items
        .iter()
        .find(|i| normalize_model_label(&i.label) == target)
    {
        return Some(hit);
    }
    if let Some(hit) = items.iter().find(|i| {
        i.label
            .lines()
            .next()
            .is_some_and(|line| normalize_model_label(line) == target)
    }) {
        return Some(hit);
    }
    let prefix = format!("{target} ");
    items
        .iter()
        .find(|i| normalize_model_label(&i.label).starts_with(&prefix))
}

fn classify_tile_failure(reason: &str) -> (FailureKind, &'static str) {
    let low = reason.to_lowercase();
    if low.contains("policy")
        || low.contains("violat")
        || low.contains("unsafe")
        || low.contains("blocked")
        || low.contains("prohibit")
        || low.contains("guidelines")
    {
        return (FailureKind::Content, "content_policy");
    }
    if low.contains("quota")
        || low.contains("rate limit")
        || low.contains("out of credit")
        || low.contains("insufficient credit")
        || low.contains("not enough credit")
    {
        return (FailureKind::Quota, "quota");
    }
    (FailureKind::Generation, "flow_tile_failed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_failure_classifies_without_tripping_profile_hold() {
        let (kind, code) = classify_tile_failure(
            "warning Failed Audio generation failed. Please try a different prompt or send feedback. You can update your settings to return silent videos. You will be refund",
        );
        assert_eq!(kind, FailureKind::Generation);
        assert_eq!(code, "flow_tile_failed");

        // Ensure FailureKind::Generation fails the job cleanly without holding the profile
        let now = 1_700_000_000_000;
        let d = decide_failure(kind, true, false, 0, &[now - 1000, now - 2000], now);
        assert_eq!(d.job, JobFailureAction::Fail);
        assert_eq!(d.hold, None);

        assert_eq!(
            classify_tile_failure("Blocked due to safety policy violation"),
            (FailureKind::Content, "content_policy")
        );
        assert_eq!(
            classify_tile_failure("Insufficient credits for this generation"),
            (FailureKind::Quota, "quota")
        );
    }

    #[test]
    fn model_menu_matching_tolerates_hyphen_and_subtitle_variations() {
        let ctl = |label: &str| MenuItemState {
            label: label.into(),
            ctl: Ctl {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 30.0,
                in_view: true,
                text: label.into(),
                icons: vec![],
                disabled: false,
                checked: false,
            },
        };
        let items = vec![
            ctl("Veo 3.1 Lite\n10 credits"),
            ctl("Veo 3.1 Fast\n20 credits"),
            ctl("Veo 3.1 – Quality (Beta)"),
        ];
        assert_eq!(
            pick_model_menu_item(&items, "Veo 3.1 - Fast").unwrap().label,
            "Veo 3.1 Fast\n20 credits"
        );
        assert_eq!(
            pick_model_menu_item(&items, "Veo 3.1 - Lite").unwrap().label,
            "Veo 3.1 Lite\n10 credits"
        );
        assert_eq!(
            pick_model_menu_item(&items, "Veo 3.1 - Quality").unwrap().label,
            "Veo 3.1 – Quality (Beta)"
        );
        assert!(pick_model_menu_item(&items, "Omni 1.2 Flash").is_none());

        assert!(model_btn_matches_menu("Veo 3.1 Fast · 16:9", "Veo 3.1 - Fast"));
        assert!(!model_btn_matches_menu("Veo 3.1 Lite · 16:9", "Veo 3.1 - Fast"));
    }

    #[test]
    fn parses_credits_from_multilingual_dom_snippets() {
        assert_eq!(parse_credits_from_text("9,706 credits"), Some(9706));
        assert_eq!(parse_credits_from_text("1,200 AI credits remaining"), Some(1200));
        assert_eq!(parse_credits_from_text("4,500 积分"), Some(4500));
        assert_eq!(parse_credits_from_text("2,400 クレジット"), Some(2400));
        assert_eq!(parse_credits_from_text("Credits: 850"), Some(850));
        assert_eq!(parse_credits_from_text("0 credits"), Some(0));
        assert_eq!(parse_credits_from_text("New project 2027"), None);
    }

    #[test]
    fn nb3_helpers_handle_variants_alpha_and_segment_matching() {
        assert_eq!(variant_suffix(OutputVariant::K2), "-2k");
        assert_eq!(variant_suffix(OutputVariant::K4), "-4k");
        assert_eq!(variant_suffix(OutputVariant::K8), "-8k");
        assert_eq!(variant_suffix(OutputVariant::Transparent), "-alpha");
        assert_eq!(variant_suffix(OutputVariant::Layer), "-layer");
        assert_eq!(variant_suffix(OutputVariant::Removed), "-clean");
        assert_eq!(variant_suffix(OutputVariant::Recolored), "-color");
        assert_eq!(variant_suffix(OutputVariant::Transformed), "-move");

        assert!(prompt_with_alpha_hint("wooden mug", Some(true)).contains("transparent alpha"));
        assert_eq!(
            prompt_with_alpha_hint("wooden mug with transparent background", Some(true)),
            "wooden mug with transparent background"
        );

        let items = vec![
            SegmentItemState {
                id: "seg-0".into(),
                label: "Sky".into(),
                x: 500.0,
                y: 120.0,
                w: 800.0,
                h: 240.0,
                x_pm: 0,
                y_pm: 0,
                w_pm: 1000,
                h_pm: 350,
                selected: false,
            },
            SegmentItemState {
                id: "seg-1".into(),
                label: "Cabin".into(),
                x: 420.0,
                y: 480.0,
                w: 220.0,
                h: 210.0,
                x_pm: 320,
                y_pm: 450,
                w_pm: 260,
                h_pm: 300,
                selected: false,
            },
        ];
        let spec = SegmentEditSpec {
            action: SegmentAction::Recolor,
            target_label: "cabin".into(),
            target_box: None,
            color_hex: Some("#10B981".into()),
            transform: None,
        };
        assert_eq!(pick_segment_item(&items, &spec).unwrap().id, "seg-1");
    }
}
