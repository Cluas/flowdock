use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{Datelike, TimeZone, Timelike};
use flowdock_chrome::{modifiers, ObservedResponse, TabControl};
use flowdock_domain::{
    estimate_credits, is_omni, kind_of, model_by_id, parse_prompt_segments, upscaled_media_id,
    FlowDockError, FlowKind, FlowOutputRef, FlowRefs, JobMode, JobSpec, JobStage, OutputVariant,
    PromptSegment, TrackingMode, UpscaleTarget, MAX_ATTEMPTS,
};
use regex::Regex;
use serde_json::Value;
use thiserror::Error;

use crate::characters::{
    create_character, finish_character, insert_mention, rename_character, store_title_for,
    CharacterAct, CharacterBuild,
};
use crate::download::DownloadResult;
use crate::lightwatch::{LightTemplateSink, LightWatch, WatchResult};
use crate::protocol::{
    asb_full, credits_from, describe_flow_error, extract_media, is_asb_url, is_batch_execute,
    is_failed_status, is_media_ready, is_submit_rpc, merge_media, parse_batch_execute,
    public_error, rpc_ids_of, scene_id_from, signed_urls, MediaState, RpcFrame, SignedKind,
    UPSCALE_RPC,
};
use crate::ui::{
    aspect_icon, menu_item_aspect, menu_item_price, menu_item_upscale, probe_expression,
    radio_by_duration, radio_by_icon, radio_by_label, ComposerState, Ctl, DialogButton,
    DialogState, EditViewState, MenuItemState, PageState, PickerOption, PickerState, Query,
    SettingsState,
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
        OutputVariant::Extended => "-ext",
        OutputVariant::Edited => "-edit",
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
    credits: Arc<Mutex<Option<i64>>>,
}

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
        let req_task = tokio::spawn(async move {
            loop {
                match req_rx.recv().await {
                    Ok(url) => {
                        if is_batch_execute(&url) {
                            requested
                                .lock()
                                .expect("requested poisoned")
                                .push(rpc_ids_of(&url));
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
        if matches!(
            self.job.spec.mode,
            JobMode::VideoExtend | JobMode::VideoEdit
        ) {
            return Err(FlowError::new(
                "Video extend/edit automation is not yet supported in this build",
                FailureKind::Content,
                "unsupported_mode",
            ));
        }

        self.tab.enable_network().await?;
        let listener_tasks = self.spawn_network_listeners();

        let res = async {
            let _ = self.tab.activate().await;
            let _ = self.tab.ensure_window_shown().await;
            self.hooks.stage(JobStage::Opening, None);
            self.check_cancelled()?;

            if self.job.spec.mode == JobMode::VideoUpscale {
                return self.upscale().await;
            }
            if self.job.spec.mode == JobMode::CharacterSync {
                let _ = self.prepare_characters().await?;
                return Ok(());
            }

            // Strict never-resubmit invariant: if `self.job.flow` is already set, skip submission
            // completely and ONLY wait for / download outputs.
            let (refs, mut known) = match &self.job.flow {
                Some(existing) => (existing.clone(), HashMap::new()),
                None => {
                    let chars = self.prepare_characters().await?;
                    let pid = self.open_work().await?;
                    self.generate(&pid, &chars).await?
                }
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
            let s: PageState = self.probe(&Query::Page).await?;
            self.assert_account(&s)?;
            if s.composer
                .as_ref()
                .is_some_and(|c| c.textbox.is_some() && c.trigger.is_some())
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
        self.tab
            .navigate(&format!("{FLOW_ORIGIN}/"), flowdock_chrome::NAV_REPLY_MS)
            .await?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(self.timeouts.open_ms);
        let home = loop {
            let s: PageState = self.probe(&Query::Page).await?;
            self.assert_account(&s)?;
            let is_home = (s.home || s.new_project.is_some())
                && s.composer.as_ref().is_none_or(|c| c.textbox.is_none());
            if is_home && (s.new_project.is_some() || s.projects_tab.is_some()) {
                break s;
            }
            if tokio::time::Instant::now() > deadline {
                return Err(FlowError::ui_changed("New project button not visible"));
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        };

        if home.new_project.is_none() {
            if let Some(tab_btn) = &home.projects_tab {
                if !tab_btn.checked {
                    self.click_ctl(tab_btn, 700).await?;
                }
            }
        }
        let tile: Ctl = self
            .probe::<Option<Ctl>>(&Query::NewProject)
            .await?
            .filter(|b| b.in_view && !b.disabled)
            .ok_or_else(|| FlowError::ui_changed("New project button missing"))?;
        self.click_ctl(&tile, 800).await?;

        let page_deadline =
            tokio::time::Instant::now() + Duration::from_millis(self.timeouts.page_ms);
        let pid = loop {
            let s: PageState = self.probe(&Query::Page).await?;
            if let Some(cap) = PROJECT_IN_URL_RE.captures(&s.url) {
                if s.composer.as_ref().is_some_and(|c| {
                    c.textbox.is_some() && (c.trigger.is_some() || c.agent.is_some())
                }) {
                    break cap[1].to_string();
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

        self.hooks.stage(JobStage::Settings, None);
        let shown_cost = self.apply_settings(spec, model.menu).await?;

        self.attach_job_images(spec).await?;

        self.hooks.stage(JobStage::Prompt, None);
        let char_pairs: Vec<(String, String)> = self
            .characters
            .iter()
            .map(|ch| (ch.id.clone(), ch.name.clone()))
            .collect();
        let segs = parse_prompt_segments(&spec.prompt, &char_pairs);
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

    async fn apply_settings(&self, spec: &JobSpec, model_menu: &str) -> Result<Option<i64>, FlowError> {
        let c = self.composer(true).await?;
        self.click_ctl(c.trigger.as_ref().unwrap(), 600).await?;

        let kind_icon = if kind_of(spec.mode) == FlowKind::Image {
            "image"
        } else {
            "videocam"
        };
        self.pick_radio(|s| radio_by_icon(s, kind_icon), "media kind", None)
            .await?;

        if kind_of(spec.mode) == FlowKind::Video {
            let mode_icon = if spec.mode == JobMode::VideoIngredients {
                "chrome_extension"
            } else {
                "crop_free"
            };
            self.pick_radio(|s| radio_by_icon(s, mode_icon), "video mode", None)
                .await?;
            self.pick_aspect(&spec.aspect).await?;
        }

        let st: SettingsState = self.probe(&Query::Settings).await?;
        let model_btn = st
            .model
            .ok_or_else(|| FlowError::ui_changed("model dropdown missing"))?;
        if !model_btn.text.contains(model_menu) {
            self.click_ctl(&model_btn, 500).await?;
            let items: Vec<MenuItemState> = self.probe(&Query::Menu).await?;
            let item = items
                .iter()
                .find(|i| i.label == model_menu)
                .or_else(|| items.iter().find(|i| i.label.starts_with(model_menu)))
                .ok_or_else(|| {
                    FlowError::new(
                        format!("Model '{model_menu}' not available on this Flow account"),
                        FailureKind::Content,
                        "model_missing",
                    )
                })?;
            self.click_ctl(&item.ctl, 600).await?;
        }

        if kind_of(spec.mode) == FlowKind::Image {
            self.pick_aspect(&spec.aspect).await?;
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
            JobMode::VideoIngredients | JobMode::Image => {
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
        let feed_mark = self.feed.lock().expect("feed poisoned").len();
        let req_mark = self.requested.lock().expect("requested poisoned").len();
        self.hooks.pressing(price);
        self.click_ctl(&gen_btn, 200).await?;

        let frame = self.await_submit(feed_mark, req_mark).await?;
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
        self.hooks.submitted(&refs, credits_from(&frame));
        let known = media
            .into_iter()
            .map(|m| (m.media_id.clone(), m))
            .collect();
        Ok((refs, known))
    }

    async fn await_submit(&self, feed_mark: usize, req_mark: usize) -> Result<RpcFrame, FlowError> {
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
                        return Ok(f.clone());
                    }
                }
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
                        url = Some(if is_asb_url(u) {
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
            let result = match self.hooks.download(&download_url, &dest).await {
                Ok(r) => r,
                Err(e) => {
                    if let Some(light_mutex) = &self.light {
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
