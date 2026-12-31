use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use flowdock_chrome::SentRequest;
use flowdock_domain::{
    light_eligible, poll_delay_ms, FlowKind, FlowOutputRef, FlowRefs, JobSpec, TrackingMode,
    CAPTURE_MS, DEADLINE_MS, DETACHED_MAX_MS, REQUEST_TIMEOUT_MS,
};
use serde_json::Value;

use crate::driver::{FailureKind, FlowError};
use crate::flowread::{
    browser_read_expression, covers_media, is_read_only_request, lookup_url, media_lookup, read_h2,
    read_rpc, read_verdict, retry_after_ms, status_facts, ReadAnswer, ReadRequest, ReadRoute,
    ReadVia, ReadVerdict,
};
use crate::protocol::{is_batch_execute, is_failed_status, is_status_rpc, MediaState};

/// Tiny same-origin Flow manifest (448 bytes) that keeps session origin alive with minimal RAM.
pub const LIGHT_URL: &str = "https://flow.google.com/_/AiSandboxAngularFrontend/manifest.json";

pub const LIGHT_RETRY_DELAYS_MS: &[u64] = &[5_000, 15_000];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightMode {
    Light,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchResult {
    Done,
    Browser,
}

#[derive(Debug, Clone, Copy)]
pub struct LightTiming {
    pub capture_ms: u64,
    pub detached_max_ms: u64,
    pub deadline_ms: u64,
    pub request_timeout_ms: u64,
    pub capture_poll_ms: u64,
    pub scale_poll_override_ms: Option<u64>,
}

impl Default for LightTiming {
    fn default() -> Self {
        Self {
            capture_ms: CAPTURE_MS,
            detached_max_ms: DETACHED_MAX_MS,
            deadline_ms: DEADLINE_MS,
            request_timeout_ms: REQUEST_TIMEOUT_MS,
            capture_poll_ms: 500,
            scale_poll_override_ms: None,
        }
    }
}

#[async_trait]
pub trait WatchTab: Send + Sync {
    fn is_closed(&self) -> bool;
    async fn evaluate(&self, expression: &str) -> Result<Value, FlowError>;
    async fn navigate(&self, url: &str) -> Result<(), FlowError>;
}

pub trait NetworkLease: Send + Sync {
    fn route(&self) -> ReadRoute;
    fn port(&self) -> Option<u16>;
    fn taken_over(&self) -> bool;
    fn release(&self);
}

#[async_trait]
pub trait H2Reader: Send + Sync {
    async fn read(&self, req: &ReadRequest, route: ReadRoute, timeout_ms: u64) -> ReadAnswer;
}

pub struct DefaultH2Reader;

#[async_trait]
impl H2Reader for DefaultH2Reader {
    async fn read(&self, req: &ReadRequest, route: ReadRoute, timeout_ms: u64) -> ReadAnswer {
        read_h2(req, route, timeout_ms, None)
            .await
            .unwrap_or(ReadAnswer {
                code: 0,
                body: String::new(),
                retry_after: None,
                via: ReadVia::None,
            })
    }
}

#[async_trait]
pub trait LightWatchHost: Send + Sync {
    fn lease(&self) -> Option<Arc<dyn NetworkLease>>;
    async fn close_chrome(&self) -> bool;
    fn enabled(&self) -> bool {
        true
    }
    fn accepted_at(&self) -> i64;
    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
    fn note(&self, _text: &str) {}
}

fn light_recover(reason: &str) -> FlowError {
    FlowError::new(
        format!("{reason} — handing job back to Flow tab (never re-submitting)"),
        FailureKind::Transient,
        "light_recover",
    )
}

/// Cloneable sink for feeding outgoing `SentRequest` templates into `LightWatch` without locking `LightWatch` itself.
#[derive(Clone)]
pub struct LightTemplateSink(Arc<Mutex<Vec<ReadRequest>>>);

impl LightTemplateSink {
    pub fn observe_sent_request(&self, req: &SentRequest) {
        push_sent_request(&self.0, req);
    }
}

fn push_sent_request(templates: &Mutex<Vec<ReadRequest>>, req: &SentRequest) {
    if !is_batch_execute(&req.url) {
        return;
    }
    if !is_read_only_request(&req.url, &req.body) {
        return;
    }
    if !read_rpc(&req.url, &req.body)
        .as_deref()
        .is_some_and(is_status_rpc)
    {
        return;
    }
    let mut guard = templates.lock().expect("templates mutex poisoned");
    guard.push(ReadRequest {
        url: req.url.clone(),
        body: req.body.clone(),
        headers: req.headers.clone(),
    });
    if guard.len() > 8 {
        guard.remove(0);
    }
}

/// State machine for light/closed waiting (`Browser` -> `Light` / `Closed` -> `light_recover`).
/// Never builds or submits any generation RPC.
pub struct LightWatch {
    mode: LightMode,
    spec: JobSpec,
    tab: Arc<dyn WatchTab>,
    host: Arc<dyn LightWatchHost>,
    reader: Arc<dyn H2Reader>,
    timing: LightTiming,
    tracking: TrackingMode,
    templates: Arc<Mutex<Vec<ReadRequest>>>,
    active_template: Option<ReadRequest>,
    lease_held: Option<Arc<dyn NetworkLease>>,
}

impl LightWatch {
    pub fn new(
        mode: LightMode,
        spec: JobSpec,
        tab: Arc<dyn WatchTab>,
        host: Arc<dyn LightWatchHost>,
    ) -> Self {
        Self {
            mode,
            spec,
            tab,
            host,
            reader: Arc::new(DefaultH2Reader),
            timing: LightTiming::default(),
            tracking: TrackingMode::Browser,
            templates: Arc::new(Mutex::new(Vec::new())),
            active_template: None,
            lease_held: None,
        }
    }

    pub fn with_reader(mut self, reader: Arc<dyn H2Reader>) -> Self {
        self.reader = reader;
        self
    }

    pub fn with_timing(mut self, timing: LightTiming) -> Self {
        self.timing = timing;
        self
    }

    pub fn tracking(&self) -> TrackingMode {
        self.tracking
    }

    pub fn template_sink(&self) -> LightTemplateSink {
        LightTemplateSink(Arc::clone(&self.templates))
    }

    pub fn download_port(&self) -> Option<Option<u16>> {
        if self.tracking == TrackingMode::Closed {
            self.lease_held.as_ref().map(|l| l.port())
        } else {
            None
        }
    }

    /// Feeds an observed POST from the browser tab; only read-only status RPCs are stored in memory.
    pub fn observe_sent_request(&self, req: &SentRequest) {
        push_sent_request(&self.templates, req);
    }

    pub async fn watch(
        &mut self,
        media_ids: &[String],
        kind: FlowKind,
        known: &mut HashMap<String, MediaState>,
        saved: &HashSet<String>,
        project_id: &str,
    ) -> Result<WatchResult, FlowError> {
        let refs = FlowRefs {
            project_id: project_id.to_string(),
            outputs: media_ids
                .iter()
                .map(|id| FlowOutputRef {
                    media_id: id.clone(),
                    item_id: None,
                })
                .collect(),
            scene_id: None,
        };
        let saved_vec: Vec<String> = saved.iter().cloned().collect();
        if !light_eligible(&self.spec, Some(&refs), &saved_vec) {
            return Ok(WatchResult::Browser);
        }

        let accepted = self.host.accepted_at();

        // 1. Capture a status read template covering all job media IDs.
        let Some(tpl) = self.capture_template(media_ids, accepted).await else {
            return Ok(WatchResult::Browser);
        };
        self.active_template = Some(tpl.clone());

        // 2. Verify control read through the browser before leaving Flow's page.
        let control = self.browser_read(&tpl).await;
        let mut probe_map = HashMap::new();
        let cv = read_verdict(&status_facts(&control, media_ids, kind, &mut probe_map));
        if !matches!(cv, ReadVerdict::Running | ReadVerdict::Done) {
            return Ok(WatchResult::Browser);
        }

        // 3. In Closed mode, verify the same read works over HTTP/2 through the profile's route.
        let mut want_closed = false;
        if self.mode == LightMode::Closed {
            if let Some(lease) = self.host.lease() {
                let via_node = self
                    .reader
                    .read(&tpl, lease.route(), self.timing.request_timeout_ms)
                    .await;
                let mut h2_map = HashMap::new();
                let nv = read_verdict(&status_facts(&via_node, media_ids, kind, &mut h2_map));
                if matches!(nv, ReadVerdict::Running | ReadVerdict::Done) {
                    self.lease_held = Some(lease);
                    want_closed = true;
                } else {
                    lease.release();
                }
            }
        }

        // 4. Leave Flow's heavy page. From here on, any doubt triggers `light_recover` (never re-submits).
        if self.tab.is_closed() {
            return Ok(WatchResult::Browser);
        }
        self.tab.navigate(LIGHT_URL).await?;
        self.tracking = TrackingMode::Light;

        if want_closed {
            if self.host.close_chrome().await {
                self.tracking = TrackingMode::Closed;
            } else if let Some(lease) = self.lease_held.take() {
                lease.release();
            }
        }

        let left_at = self.host.now_ms();
        self.poll_until_done(&tpl, media_ids, kind, known, accepted, left_at)
            .await?;
        self.resolve_urls(&tpl, media_ids, kind, known).await?;
        Ok(WatchResult::Done)
    }

    pub async fn refresh_url(&self, media_id: &str, kind: FlowKind) -> Option<String> {
        let tpl = self.active_template.as_ref()?;
        if self.tracking == TrackingMode::Browser {
            return None;
        }
        let req = media_lookup(tpl, media_id).ok()?;
        let ans = self.read(&req).await;
        lookup_url(&ans, media_id, kind)
    }

    pub fn dispose(&mut self) {
        if let Some(lease) = self.lease_held.take() {
            lease.release();
        }
        self.templates
            .lock()
            .expect("templates mutex poisoned")
            .clear();
        self.active_template = None;
    }

    async fn capture_template(&self, ids: &[String], accepted: i64) -> Option<ReadRequest> {
        loop {
            let hit = {
                let guard = self.templates.lock().expect("templates mutex poisoned");
                guard.iter().rev().find(|r| covers_media(r, ids)).cloned()
            };
            if hit.is_some() {
                return hit;
            }
            if self.host.now_ms() - accepted > self.timing.capture_ms as i64 || self.tab.is_closed()
            {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(self.timing.capture_poll_ms)).await;
        }
    }

    async fn browser_read(&self, req: &ReadRequest) -> ReadAnswer {
        if self.tab.is_closed() {
            return ReadAnswer {
                code: 0,
                body: String::new(),
                retry_after: None,
                via: ReadVia::None,
            };
        }
        let Ok(expr) = browser_read_expression(req) else {
            return ReadAnswer {
                code: 0,
                body: String::new(),
                retry_after: None,
                via: ReadVia::None,
            };
        };
        match self.tab.evaluate(&expr).await {
            Ok(val) => ReadAnswer {
                code: val.get("code").and_then(Value::as_u64).unwrap_or(0) as u16,
                body: val
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                retry_after: val
                    .get("retryAfter")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                via: ReadVia::Browser,
            },
            Err(_) => ReadAnswer {
                code: 0,
                body: String::new(),
                retry_after: None,
                via: ReadVia::None,
            },
        }
    }

    async fn read(&self, req: &ReadRequest) -> ReadAnswer {
        if self.tracking == TrackingMode::Closed {
            if let Some(lease) = &self.lease_held {
                return self
                    .reader
                    .read(req, lease.route(), self.timing.request_timeout_ms)
                    .await;
            }
        }
        self.browser_read(req).await
    }

    async fn poll_until_done(
        &self,
        tpl: &ReadRequest,
        ids: &[String],
        kind: FlowKind,
        known: &mut HashMap<String, MediaState>,
        accepted: i64,
        left_at: i64,
    ) -> Result<(), FlowError> {
        let mut attempt = 0usize;
        let mut retries = 0usize;
        let mut wait_ms = self
            .timing
            .scale_poll_override_ms
            .unwrap_or_else(|| poll_delay_ms(attempt, 0.5));
        attempt += 1;

        loop {
            let label = match self.tracking {
                TrackingMode::Browser => "Full browser",
                TrackingMode::Light => "Light tab",
                TrackingMode::Closed => "Chrome closed (H2)",
            };
            self.host.note(&format!("{label} · checking status"));
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;

            if self
                .lease_held
                .as_ref()
                .is_some_and(|l| l.taken_over())
            {
                return Err(light_recover("User opened profile Chrome"));
            }
            if !self.host.enabled() {
                return Err(light_recover("Light wait disabled"));
            }
            let now = self.host.now_ms();
            if now - accepted > self.timing.deadline_ms as i64 {
                return Err(light_recover("Light watch deadline reached"));
            }
            if self.tracking == TrackingMode::Closed
                && now - left_at > self.timing.detached_max_ms as i64
            {
                return Err(light_recover("Detached Chrome wait limit reached"));
            }
            if self.tracking == TrackingMode::Light && self.tab.is_closed() {
                return Err(light_recover("Light tab closed"));
            }

            let ans = self.read(tpl).await;
            let verdict = read_verdict(&status_facts(&ans, ids, kind, known));
            match verdict {
                ReadVerdict::Done => return Ok(()),
                ReadVerdict::Running => {
                    retries = 0;
                    wait_ms = self
                        .timing
                        .scale_poll_override_ms
                        .unwrap_or_else(|| poll_delay_ms(attempt, 0.5));
                    attempt += 1;
                }
                ReadVerdict::Failed => {
                    return Err(FlowError::new(
                        "Flow reported generation failed",
                        FailureKind::Generation,
                        "status_failed",
                    ));
                }
                ReadVerdict::Rate => {
                    wait_ms = retry_after_ms(ans.retry_after.as_deref(), self.host.now_ms());
                }
                ReadVerdict::Retry => {
                    if retries >= LIGHT_RETRY_DELAYS_MS.len() {
                        return Err(light_recover("Repeated status read failures"));
                    }
                    wait_ms = self
                        .timing
                        .scale_poll_override_ms
                        .unwrap_or(LIGHT_RETRY_DELAYS_MS[retries]);
                    retries += 1;
                }
                ReadVerdict::Auth => {
                    return Err(light_recover("Flow rejected light session read"));
                }
                ReadVerdict::Unknown => {
                    return Err(light_recover("Unexpected status response"));
                }
            }
        }
    }

    async fn resolve_urls(
        &self,
        tpl: &ReadRequest,
        ids: &[String],
        kind: FlowKind,
        known: &mut HashMap<String, MediaState>,
    ) -> Result<(), FlowError> {
        for id in ids {
            let already_has_or_failed = known
                .get(id)
                .is_some_and(|m| m.urls.get(kind).is_some() || is_failed_status(m.status));
            if already_has_or_failed {
                continue;
            }
            let req = media_lookup(tpl, id).map_err(|_| light_recover("Media lookup failed"))?;
            let ans = self.read(&req).await;
            if let Some(url) = lookup_url(&ans, id, kind) {
                if let Some(m) = known.get_mut(id) {
                    match kind {
                        FlowKind::Image => m.urls.image = Some(url),
                        FlowKind::Video => m.urls.video = Some(url),
                    }
                }
            } else if self.tracking == TrackingMode::Closed {
                return Err(light_recover("Could not resolve signed download URL"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowdock_domain::JobMode;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct MockTab {
        closed: AtomicBool,
        navigated: Mutex<Vec<String>>,
        answers: Mutex<Vec<Value>>,
    }

    #[async_trait]
    impl WatchTab for MockTab {
        fn is_closed(&self) -> bool {
            self.closed.load(Ordering::SeqCst)
        }
        async fn evaluate(&self, _expression: &str) -> Result<Value, FlowError> {
            let mut g = self.answers.lock().unwrap();
            if g.is_empty() {
                Ok(serde_json::json!({"code": 0, "body": "", "retryAfter": null}))
            } else {
                Ok(g.remove(0))
            }
        }
        async fn navigate(&self, url: &str) -> Result<(), FlowError> {
            self.navigated.lock().unwrap().push(url.to_string());
            Ok(())
        }
    }

    struct MockLease {
        released: AtomicBool,
        taken_over: AtomicBool,
    }

    impl NetworkLease for MockLease {
        fn route(&self) -> ReadRoute {
            ReadRoute::Direct
        }
        fn port(&self) -> Option<u16> {
            None
        }
        fn taken_over(&self) -> bool {
            self.taken_over.load(Ordering::SeqCst)
        }
        fn release(&self) {
            self.released.store(true, Ordering::SeqCst);
        }
    }

    struct MockHost {
        lease: Arc<MockLease>,
        closed_chrome: AtomicBool,
    }

    #[async_trait]
    impl LightWatchHost for MockHost {
        fn lease(&self) -> Option<Arc<dyn NetworkLease>> {
            Some(self.lease.clone())
        }
        async fn close_chrome(&self) -> bool {
            self.closed_chrome.store(true, Ordering::SeqCst);
            true
        }
        fn accepted_at(&self) -> i64 {
            1_000
        }
        fn now_ms(&self) -> i64 {
            1_100
        }
    }

    struct SequenceH2Reader {
        answers: Mutex<Vec<ReadAnswer>>,
        calls: AtomicUsize,
    }

    #[async_trait]
    impl H2Reader for SequenceH2Reader {
        async fn read(&self, _req: &ReadRequest, _route: ReadRoute, _timeout_ms: u64) -> ReadAnswer {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let mut g = self.answers.lock().unwrap();
            if g.is_empty() {
                ReadAnswer {
                    code: 0,
                    body: String::new(),
                    retry_after: None,
                    via: ReadVia::None,
                }
            } else {
                g.remove(0)
            }
        }
    }

    fn status_response(media_id: &str, status_code: i64, with_video_url: bool) -> String {
        let project = "ad1656e5-0d41-459f-88a8-ef118a8a68a0";
        let item = "ac8e4bfd-2200-4c31-8352-257b6db9a9c4";
        let url_field = if with_video_url {
            Value::String(format!("https://flow-content.google/video/{media_id}?sig=ok"))
        } else {
            Value::Null
        };
        let inner = serde_json::json!([
            Value::Null,
            900,
            [[
                media_id,
                project,
                item,
                url_field,
                Value::Null,
                [null, null, null, null, null, null, null, null, [status_code]]
            ]]
        ])
        .to_string();
        let outer = serde_json::json!([["wrb.fr", "jwpduf", inner, null, null, null, "generic"]]);
        format!(")]}}'\n\n{outer}")
    }

    fn test_spec() -> JobSpec {
        JobSpec {
            mode: JobMode::VideoText,
            prompt: "ocean waves".into(),
            model: "veo-3.1-lite".into(),
            aspect: "16:9".into(),
            count: 1,
            resolution: None,
            duration_sec: None,
            start_image: None,
            end_image: None,
            ref_images: None,
            characters: None,
            source: None,
            upscale_to: None,
            edit_video: None,
            thinking_level: None,
            image_upscale_to: None,
            transparent_bg: None,
            segment_edit: None,
        }
    }

    #[tokio::test]
    async fn light_watch_transitions_browser_to_closed_and_completes_or_recovers_without_resubmit() {
        let mid = "cdc25f22-9bbd-484b-aa91-2fa83a6864ad".to_string();
        let running_body = status_response(&mid, 2, false);
        let done_body = status_response(&mid, 3, true);

        let tab = Arc::new(MockTab {
            closed: AtomicBool::new(false),
            navigated: Mutex::new(Vec::new()),
            answers: Mutex::new(vec![serde_json::json!({
                "code": 200,
                "body": running_body,
                "retryAfter": null,
            })]),
        });
        let lease = Arc::new(MockLease {
            released: AtomicBool::new(false),
            taken_over: AtomicBool::new(false),
        });
        let host = Arc::new(MockHost {
            lease: lease.clone(),
            closed_chrome: AtomicBool::new(false),
        });
        let reader = Arc::new(SequenceH2Reader {
            answers: Mutex::new(vec![
                // H2 control read -> running
                ReadAnswer {
                    code: 200,
                    body: running_body.clone(),
                    retry_after: None,
                    via: ReadVia::H2,
                },
                // First poll -> done with video URL
                ReadAnswer {
                    code: 200,
                    body: done_body,
                    retry_after: None,
                    via: ReadVia::H2,
                },
            ]),
            calls: AtomicUsize::new(0),
        });

        let mut watch = LightWatch::new(LightMode::Closed, test_spec(), tab.clone(), host.clone())
            .with_reader(reader.clone())
            .with_timing(LightTiming {
                capture_poll_ms: 5,
                scale_poll_override_ms: Some(5),
                ..Default::default()
            });

        let f_req = serde_json::json!([[["jwpduf", serde_json::to_string(&[&mid]).unwrap(), null, "generic"]]]).to_string();
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("f.req", &f_req)
            .finish();
        watch.observe_sent_request(&SentRequest {
            url: "https://flow.google.com/_/AiSandboxAngularFrontend/data/batchexecute?rpcids=jwpduf".into(),
            body,
            headers: HashMap::new(),
        });

        let mut known = HashMap::new();
        let res = watch
            .watch(
                &[mid.clone()],
                FlowKind::Video,
                &mut known,
                &HashSet::new(),
                "ad1656e5-0d41-459f-88a8-ef118a8a68a0",
            )
            .await
            .unwrap();
        assert_eq!(res, WatchResult::Done);
        assert_eq!(watch.tracking(), TrackingMode::Closed);
        assert!(host.closed_chrome.load(Ordering::SeqCst));
        assert_eq!(tab.navigated.lock().unwrap().as_slice(), &[LIGHT_URL]);
        assert!(known.get(&mid).unwrap().urls.video.is_some());

        // Now verify auth rejection during detached poll yields `light_recover` (never re-submitting).
        let tab2 = Arc::new(MockTab {
            closed: AtomicBool::new(false),
            navigated: Mutex::new(Vec::new()),
            answers: Mutex::new(vec![serde_json::json!({
                "code": 200,
                "body": running_body,
                "retryAfter": null,
            })]),
        });
        let reader2 = Arc::new(SequenceH2Reader {
            answers: Mutex::new(vec![
                ReadAnswer {
                    code: 200,
                    body: running_body.clone(),
                    retry_after: None,
                    via: ReadVia::H2,
                },
                ReadAnswer {
                    code: 401,
                    body: "unauthorized".into(),
                    retry_after: None,
                    via: ReadVia::H2,
                },
            ]),
            calls: AtomicUsize::new(0),
        });
        let mut watch2 = LightWatch::new(LightMode::Closed, test_spec(), tab2, host)
            .with_reader(reader2)
            .with_timing(LightTiming {
                capture_poll_ms: 5,
                scale_poll_override_ms: Some(5),
                ..Default::default()
            });
        let body2 = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("f.req", &f_req)
            .finish();
        watch2.observe_sent_request(&SentRequest {
            url: "https://flow.google.com/_/AiSandboxAngularFrontend/data/batchexecute?rpcids=jwpduf".into(),
            body: body2,
            headers: HashMap::new(),
        });
        let err = watch2
            .watch(
                &[mid],
                FlowKind::Video,
                &mut HashMap::new(),
                &HashSet::new(),
                "ad1656e5-0d41-459f-88a8-ef118a8a68a0",
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, "light_recover");
        assert_eq!(err.kind, FailureKind::Transient);
    }
}
