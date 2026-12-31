//! FlowDock native Rust bridge exposed to NSH TSX via `flowdock/native`.

use flowdock_domain::{
    ApiKeyDraft, ChromeMode, FollowUpKind, ImageUpscaleTarget, LiveInput, ProfileInput, RemoteMode,
    SegmentEditSpec, Settings, ThinkingLevel,
};
use flowdock_service::{BatchJobInput, ServiceConfig, ServiceEvent, StudioService};
use nsh_core::prelude::*;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::runtime::Runtime;

#[native_module("flowdock/native")]
fn native(registry: &mut Registry) {
    registry.class::<FlowDockEngine>();
}

fn resolve_data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("FLOWDOCK_DATA_DIR")
        && !custom.trim().is_empty()
    {
        return PathBuf::from(custom);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("FlowDock")
}

fn resolve_library_dir(data_dir: &std::path::Path) -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        let movies = PathBuf::from(home).join("Movies").join("FlowDock");
        if movies.parent().is_some_and(|p| p.exists()) {
            return movies;
        }
    }
    data_dir.join("library")
}

fn js_err(msg: impl ToString) -> JsError {
    JsError::Error(msg.to_string())
}

/// Core FlowDock engine running on a dedicated multi-threaded Tokio runtime.
#[class]
pub struct FlowDockEngine {
    rt: Arc<Runtime>,
    svc: Arc<StudioService>,
    change_seq: Arc<AtomicU64>,
}

#[class]
impl FlowDockEngine {
    /// Initializes SQLite store, Keychain vault, queue recovery, and background loops.
    pub fn new() -> Result<Self, JsError> {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .worker_threads(4)
                .build()
                .map_err(|e| js_err(format!("Failed to start Tokio runtime: {e}")))?,
        );

        let use_memory_vault = std::env::var("FLOWDOCK_TEST_VAULT")
            .is_ok_and(|v| v == "memory" || v == "1" || v == "true");
        let data_dir = if use_memory_vault
            && std::env::var("FLOWDOCK_DATA_DIR")
                .map(|v| v.trim().is_empty())
                .unwrap_or(true)
        {
            std::env::temp_dir().join(format!("flowdock-test-{}", std::process::id()))
        } else {
            resolve_data_dir()
        };
        let library_dir = if use_memory_vault {
            data_dir.join("library")
        } else {
            resolve_library_dir(&data_dir)
        };

        let svc = StudioService::open(ServiceConfig {
            data_dir,
            library_dir,
            use_memory_vault,
            version: env!("CARGO_PKG_VERSION").to_string(),
        })
        .map_err(js_err)?;

        let change_seq = Arc::new(AtomicU64::new(1));
        let mut rx = svc.events.subscribe();
        let seq_clone = change_seq.clone();
        rt.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ServiceEvent::SnapshotChanged) => {
                        seq_clone.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(ServiceEvent::FrameUpdated(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        seq_clone.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        let svc_loops = svc.clone();
        rt.spawn(async move {
            svc_loops.start_background_loops().await;
        });

        Ok(Self {
            rt,
            svc,
            change_seq,
        })
    }

    /// Monotonic counter incremented whenever profiles, queue, outputs, or settings change.
    #[getter]
    pub fn change_seq(&self) -> u64 {
        self.change_seq.load(Ordering::Relaxed)
    }

    /// Returns the full current `StudioSnapshot` serialized as JSON.
    pub fn snapshot_json(&self) -> Result<String, JsError> {
        let snap = self.svc.snapshot();
        serde_json::to_string(&snap).map_err(js_err)
    }

    /// Executes any studio command (`action` + JSON `payload`) on the Tokio runtime and returns JSON.
    pub async fn invoke_json(
        this: Instance<Self>,
        action: String,
        payload_json: String,
    ) -> Result<String, JsError> {
        let (rt, svc) = this.with(|s| (s.rt.clone(), s.svc.clone()));
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
        rt.spawn(async move {
            let res = dispatch_action(&svc, &action, &payload_json).await;
            let _ = tx.send(res);
        });
        let out = rx.await.map_err(|_| js_err("Engine task dropped"))?;
        out.map_err(js_err)
    }

    /// Captures the latest JPEG frame (`FrameSnapshot` JSON or `"null"`) for a running controlled profile.
    pub async fn capture_frame_json(
        this: Instance<Self>,
        profile_id: String,
    ) -> Result<String, JsError> {
        let (rt, svc) = this.with(|s| (s.rt.clone(), s.svc.clone()));
        let (tx, rx) = tokio::sync::oneshot::channel::<Option<flowdock_service::FrameSnapshot>>();
        rt.spawn(async move {
            let frame = svc.capture_frame(&profile_id).await;
            let _ = tx.send(frame);
        });
        let frame = rx.await.map_err(|_| js_err("Capture task dropped"))?;
        serde_json::to_string(&frame).map_err(js_err)
    }

    /// Reveals a file or opens a folder inside FlowDock's data or library directory in macOS Finder.
    pub fn open_in_finder(&self, target_path: String) -> Result<(), JsError> {
        let stripped = target_path
            .strip_prefix("file://")
            .unwrap_or(&target_path)
            .to_string();
        let lib_dir = self.svc.library_dir();
        if PathBuf::from(&stripped) == lib_dir {
            let _ = std::fs::create_dir_all(&lib_dir);
        }
        let target = std::fs::canonicalize(PathBuf::from(&stripped))
            .map_err(|e| js_err(format!("Invalid Finder target path: {e}")))?;
        let allowed_roots = [
            std::fs::canonicalize(&self.svc.data_dir).ok(),
            std::fs::canonicalize(self.svc.library_dir()).ok(),
        ];
        if !allowed_roots
            .into_iter()
            .flatten()
            .any(|root| target.starts_with(&root))
        {
            return Err(js_err(
                "Path must reside within FlowDock data or library directory",
            ));
        }
        let mut cmd = std::process::Command::new("open");
        if target.is_file() {
            cmd.arg("-R").arg(&target);
        } else {
            cmd.arg(&target);
        }
        let mut child = cmd.spawn().map_err(js_err)?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    /// Shuts down background queue, running Chrome instances, forwarders, API listeners, and tunnel cleanly.
    pub fn shutdown(&self) {
        self.svc.queue.shutdown();
        let svc = self.svc.clone();
        let stop_fut = async move {
            let pids: Vec<String> = {
                let map = svc.runtimes.lock().unwrap();
                map.keys().cloned().collect()
            };
            for pid in pids {
                let udir = svc.data_dir.join("profiles").join(&pid);
                let _ = flowdock_service::runtime::stop_chrome_for_profile(
                    &svc.store,
                    &svc.runtimes,
                    &svc.events,
                    &pid,
                    &udir,
                )
                .await;
                flowdock_service::runtime::close_resting_forwarder(&svc.runtimes, &pid).await;
            }
            if let Some(cef) = svc.cef_host.lock().await.take() {
                cef.shutdown().await;
            }
            if let Some(ctrl) = svc.api.lock().await.as_mut() {
                ctrl.stop().await;
            }
            svc.tunnel.stop().await;
        };
        if tokio::runtime::Handle::try_current().is_ok() {
            self.rt.spawn(stop_fut);
        } else {
            let _ = self
                .rt
                .block_on(tokio::time::timeout(std::time::Duration::from_secs(5), stop_fut));
        }
    }
}

async fn dispatch_action(
    svc: &Arc<StudioService>,
    action: &str,
    payload_json: &str,
) -> Result<String, String> {
    let payload: Value = if payload_json.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(payload_json).map_err(|e| format!("Invalid JSON payload: {e}"))?
    };

    let val: Value = match action {
        "createProfile" => {
            let input: ProfileInput =
                serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let p = svc.create_profile(input).map_err(|e| e.to_string())?;
            serde_json::to_value(p).map_err(|e| e.to_string())?
        }
        "updateProfile" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                input: ProfileInput,
            }
            let args: Args = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let p = svc
                .update_profile(&args.id, args.input)
                .map_err(|e| e.to_string())?;
            serde_json::to_value(p).map_err(|e| e.to_string())?
        }
        "deleteProfile" => {
            let id = str_field(&payload, "id")?;
            svc.delete_profile(&id).map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "bulkAddProfiles" => {
            let raw = str_field(&payload, "raw")?;
            let prefix = payload
                .get("prefix")
                .and_then(Value::as_str)
                .unwrap_or("Profile");
            let list = svc
                .bulk_add_profiles(&raw, prefix)
                .map_err(|e| e.to_string())?;
            serde_json::to_value(list).map_err(|e| e.to_string())?
        }
        "checkProxy" => {
            if let Some(pid) = payload.get("profileId").and_then(Value::as_str) {
                let chk = svc
                    .check_proxy_for_profile(pid)
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::to_value(chk).map_err(|e| e.to_string())?
            } else {
                let raw = str_field(&payload, "raw")?;
                let chk = svc.check_raw_proxy(&raw).await.map_err(|e| e.to_string())?;
                serde_json::to_value(chk).map_err(|e| e.to_string())?
            }
        }
        "startChrome" => {
            let id = str_field(&payload, "id")?;
            let mode = match payload.get("mode").and_then(Value::as_str) {
                Some("plain") => ChromeMode::Plain,
                _ => ChromeMode::Control,
            };
            let url = payload.get("url").and_then(Value::as_str);
            svc.start_chrome(&id, mode, url)
                .await
                .map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "stopChrome" => {
            let id = str_field(&payload, "id")?;
            svc.stop_chrome(&id).await.map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "focusChrome" => {
            let id = str_field(&payload, "id")?;
            svc.focus_chrome(&id).await.map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "parkChrome" => {
            let id = str_field(&payload, "id")?;
            svc.park_chrome(&id).map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "takeOverBrowser" => {
            let id = str_field(&payload, "id")?;
            let reason = payload
                .get("reason")
                .and_then(Value::as_str)
                .map(String::from);
            svc.take_over_browser(&id, reason)
                .await
                .map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "handBackBrowser" => {
            let id = str_field(&payload, "id")?;
            svc.hand_back_browser(&id)
                .await
                .map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "openUrl" => {
            let id = str_field(&payload, "id")?;
            let url = str_field(&payload, "url")?;
            let new_tab = payload
                .get("newTab")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            svc.open_url(&id, &url, new_tab)
                .await
                .map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "activateTab" => {
            let id = str_field(&payload, "id")?;
            let tab_id = str_field(&payload, "tabId")?;
            svc.activate_tab(&id, &tab_id)
                .await
                .map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "closeTab" => {
            let id = str_field(&payload, "id")?;
            let tab_id = str_field(&payload, "tabId")?;
            svc.close_tab(&id, &tab_id)
                .await
                .map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "refreshSession" => {
            let id = str_field(&payload, "id")?;
            let state = svc.refresh_session(&id).await.map_err(|e| e.to_string())?;
            serde_json::to_value(state).map_err(|e| e.to_string())?
        }
        "sendInput" => {
            #[derive(Deserialize)]
            struct Args {
                id: String,
                input: LiveInput,
            }
            let args: Args = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            svc.send_input(&args.id, args.input)
                .await
                .map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "addJobs" => {
            let input: BatchJobInput =
                serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let jobs = svc.add_batch_jobs(input).map_err(|e| e.to_string())?;
            serde_json::to_value(jobs).map_err(|e| e.to_string())?
        }
        "cancelJob" => {
            let id = str_field(&payload, "id")?;
            svc.queue.cancel(&id).map_err(|e| e.to_string())?;
            svc.notify_change();
            json!({ "ok": true })
        }
        "retryJob" => {
            let id = str_field(&payload, "id")?;
            let force = payload
                .get("force")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            svc.queue.retry(&id, force).map_err(|e| e.to_string())?;
            svc.notify_change();
            json!({ "ok": true })
        }
        "removeJobs" => {
            let ids: Vec<String> = serde_json::from_value(
                payload.get("ids").cloned().unwrap_or_else(|| json!([])),
            )
            .map_err(|e| e.to_string())?;
            svc.store.delete_jobs(&ids).map_err(|e| e.to_string())?;
            svc.notify_change();
            json!({ "ok": true })
        }
        "setQueuePaused" => {
            let paused = payload
                .get("paused")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            svc.queue.set_paused(paused).map_err(|e| e.to_string())?;
            svc.notify_change();
            json!({ "ok": true })
        }
        "releaseHold" => {
            let id = str_field(&payload, "profileId")?;
            svc.queue.release_hold(&id);
            svc.notify_change();
            json!({ "ok": true })
        }
        "setOutputFavorite" => {
            let id = str_field(&payload, "outputId")?;
            let fav = payload
                .get("favorite")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            svc.store
                .set_output_favorite(&id, fav)
                .map_err(|e| e.to_string())?;
            svc.notify_change();
            json!({ "ok": true })
        }
        "followUpOutput" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                job_id: String,
                index: u32,
                kind: FollowUpKind,
                prompt: String,
                #[serde(default)]
                model: Option<String>,
                #[serde(default)]
                duration_sec: Option<u8>,
                #[serde(default)]
                aspect: Option<String>,
                #[serde(default)]
                resolution: Option<String>,
                #[serde(default)]
                thinking_level: Option<ThinkingLevel>,
                #[serde(default)]
                transparent_bg: Option<bool>,
            }
            let args: Args = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let job = svc
                .follow_up_output_with_nb3_options(
                    &args.job_id,
                    args.index,
                    args.kind,
                    &args.prompt,
                    args.model,
                    args.duration_sec,
                    args.aspect,
                    args.resolution,
                    args.thinking_level,
                    args.transparent_bg,
                    "ui".into(),
                    None,
                    None,
                )
                .map_err(|e| e.to_string())?;
            serde_json::to_value(job).map_err(|e| e.to_string())?
        }
        "upscaleImageOutput" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                job_id: String,
                index: u32,
                target: ImageUpscaleTarget,
            }
            let args: Args = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let job = svc
                .upscale_image_output(&args.job_id, args.index, args.target, "ui".into())
                .map_err(|e| e.to_string())?;
            serde_json::to_value(job).map_err(|e| e.to_string())?
        }
        "segmentEditOutput" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                job_id: String,
                index: u32,
                #[serde(default)]
                prompt: String,
                segment_edit: SegmentEditSpec,
                #[serde(default)]
                model: Option<String>,
                #[serde(default)]
                resolution: Option<String>,
                #[serde(default)]
                thinking_level: Option<ThinkingLevel>,
            }
            let args: Args = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let job = svc
                .segment_edit_output(
                    &args.job_id,
                    args.index,
                    &args.prompt,
                    args.segment_edit,
                    args.model,
                    args.resolution,
                    args.thinking_level,
                    "ui".into(),
                )
                .map_err(|e| e.to_string())?;
            serde_json::to_value(job).map_err(|e| e.to_string())?
        }
        "inspectImageSegments" => {
            let oid = str_field(&payload, "outputId")?;
            let segs = svc
                .inspect_image_segments(&oid)
                .await
                .map_err(|e| e.to_string())?;
            serde_json::to_value(segs).map_err(|e| e.to_string())?
        }
        "upscaleOutput" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                job_id: String,
                index: u32,
            }
            let args: Args = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let job = svc
                .upscale_output_internal(&args.job_id, args.index, "ui".into(), None, None)
                .map_err(|e| e.to_string())?;
            serde_json::to_value(job).map_err(|e| e.to_string())?
        }
        "extractLastFrame" => {
            let oid = str_field(&payload, "outputId")?;
            let asset = svc
                .extract_output_last_frame(&oid)
                .await
                .map_err(|e| e.to_string())?;
            serde_json::to_value(asset).map_err(|e| e.to_string())?
        }
        "cleanOutputLogo" => {
            let oid = str_field(&payload, "outputId")?;
            svc.clean_output_logo(&oid)
                .await
                .map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "stageFile" => {
            let path = str_field(&payload, "path")?;
            let asset = svc
                .stage_local_file(std::path::Path::new(&path))
                .map_err(|e| e.to_string())?;
            serde_json::to_value(asset).map_err(|e| e.to_string())?
        }
        "stageBytes" => {
            let name = str_field(&payload, "name")?;
            let data_base64 = str_field(&payload, "dataBase64")?;
            let asset = svc
                .stage_base64_asset(&name, &data_base64)
                .map_err(|e| e.to_string())?;
            serde_json::to_value(asset).map_err(|e| e.to_string())?
        }
        "saveCharacter" => {
            #[derive(Deserialize)]
            struct Args {
                id: Option<String>,
                input: flowdock_domain::CharacterInput,
            }
            let args: Args = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let ch = svc
                .save_character(args.input, args.id)
                .map_err(|e| e.to_string())?;
            serde_json::to_value(ch).map_err(|e| e.to_string())?
        }
        "deleteCharacter" => {
            let id = str_field(&payload, "id")?;
            svc.delete_character(&id).map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "syncCharacters" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Args {
                character_ids: Vec<String>,
                profile_ids: Vec<String>,
            }
            let args: Args = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let jobs = svc
                .sync_characters(args.character_ids, args.profile_ids)
                .map_err(|e| e.to_string())?;
            serde_json::to_value(jobs).map_err(|e| e.to_string())?
        }
        "updateSettings" => {
            let next: Settings = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let saved = svc.update_settings(next).map_err(|e| e.to_string())?;
            serde_json::to_value(saved).map_err(|e| e.to_string())?
        }
        "setApiServer" => {
            let enabled = payload
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let port = payload
                .get("port")
                .and_then(Value::as_u64)
                .unwrap_or(47831) as u16;
            let view = svc
                .set_api_server(enabled, port)
                .await
                .map_err(|e| e.to_string())?;
            serde_json::to_value(view).map_err(|e| e.to_string())?
        }
        "createApiKey" => {
            let draft: ApiKeyDraft =
                serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let created = svc.create_api_key(draft).map_err(|e| e.to_string())?;
            serde_json::to_value(created).map_err(|e| e.to_string())?
        }
        "revokeApiKey" => {
            let id = str_field(&payload, "id")?;
            svc.revoke_api_key(&id).map_err(|e| e.to_string())?;
            json!({ "ok": true })
        }
        "listApiAudit" => {
            let logs = svc.list_api_audit().map_err(|e| e.to_string())?;
            serde_json::to_value(logs).map_err(|e| e.to_string())?
        }
        "setRemoteAccess" => {
            #[derive(Deserialize)]
            struct Args {
                mode: RemoteMode,
                hostname: Option<String>,
                token: Option<String>,
                port: Option<u16>,
            }
            let args: Args = serde_json::from_value(payload).map_err(|e| e.to_string())?;
            let view = svc
                .set_remote_access(args.mode, args.hostname, args.token, args.port)
                .await
                .map_err(|e| e.to_string())?;
            serde_json::to_value(view).map_err(|e| e.to_string())?
        }
        "agentGuide" => {
            let port = svc.store.get_settings().unwrap_or_default().api_port;
            let remote = svc.tunnel.status().url;
            json!({ "markdown": svc.build_agent_guide(port, remote.as_deref()) })
        }
        other => return Err(format!("Unknown action: {other}")),
    };

    serde_json::to_string(&val).map_err(|e| e.to_string())
}

fn str_field(v: &Value, key: &str) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| format!("Missing string field '{key}'"))
}
