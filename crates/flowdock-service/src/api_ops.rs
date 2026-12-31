use crate::queue_host::stage_bytes_asset;
use crate::StudioService;
use async_trait::async_trait;
use flowdock_api::ops::{
    ApiKeyRecord, ApiOps, AuditEntry, Caller, CharacterCreateInput, CharacterUpdateInput,
    CreatedResult, FollowUpAction, ImageEditInput, JobCreateInput, LayerEditInput,
    OAuthClientRecord, OAuthGrantRecord, OutputFileInfo, WaitJobResult, WaitResultKind,
    WorkspaceEvent,
};
use flowdock_api::ApiProblem;
use flowdock_domain::{
    character_hash, estimate_credits, validate_spec, Character, ChromeState, FlowDockError,
    FlowKind, ImageUpscaleTarget, JobMode, JobOrigin, JobSpec, JobStatus, API_WAIT_MAX_SEC,
    IMAGE_ASPECTS, MODELS, VOICES,
};
use flowdock_media::probe::probe_video;
use flowdock_store::{ApiAuditRecord, NewJob};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use uuid::Uuid;

use axum::http::StatusCode;
use std::collections::BTreeMap;

fn map_err(e: FlowDockError) -> ApiProblem {
    ApiProblem::from(e)
}

fn map_grant(g: flowdock_store::OAuthGrantRecord) -> OAuthGrantRecord {
    OAuthGrantRecord {
        id: g.id,
        client_id: g.client_id,
        key_id: g.key_id,
        redirect_uri: g.redirect_uri,
        scopes: g.scopes,
        access_hash: g.access_sha256,
        access_expires: g.access_expires,
        refresh_hash: g.refresh_sha256,
        prev_refresh_hash: g.prev_refresh_sha256,
        refresh_expires: g.refresh_expires,
        created_at: g.created_at,
        last_used_at: g.last_used_at,
        revoked_at: g.revoked_at,
    }
}

fn canonical_json_hash(v: &Value) -> String {
    fn canon(v: &Value) -> String {
        match v {
            Value::Null => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => serde_json::to_string(s).unwrap(),
            Value::Array(arr) => {
                let parts: Vec<String> = arr.iter().map(canon).collect();
                format!("[{}]", parts.join(","))
            }
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                let parts: Vec<String> = keys
                    .into_iter()
                    .map(|k| format!("{}:{}", serde_json::to_string(k).unwrap(), canon(&map[k])))
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
        }
    }
    let mut h = Sha256::new();
    h.update(canon(v).as_bytes());
    hex::encode(h.finalize())
}

#[async_trait]
impl ApiOps for StudioService {
    async fn status(&self) -> Result<Value, ApiProblem> {
        let snap = self.snapshot();
        let ready = snap
            .profiles
            .iter()
            .filter(|p| {
                !snap.queue.holds.contains_key(&p.id)
                    && matches!(p.session.state, flowdock_domain::SessionState::SignedIn)
            })
            .count();
        let running = snap
            .profiles
            .iter()
            .filter(|p| p.chrome.state == ChromeState::Running)
            .count();
        let held = snap.queue.holds.len();
        let total_credits: i64 = snap
            .profiles
            .iter()
            .filter_map(|p| p.flow.credits)
            .sum();
        let queued = snap
            .jobs
            .iter()
            .filter(|j| j.status == JobStatus::Queued)
            .count();
        let active = snap
            .jobs
            .iter()
            .filter(|j| j.status == JobStatus::Running)
            .count();
        let action_required: Vec<Value> = snap
            .queue
            .holds
            .iter()
            .map(|(pid, reason)| {
                json!({
                    "kind": "verify_session",
                    "profileId": pid,
                    "reason": reason,
                    "hint": "Open FlowDock Engine Diagnostics to inspect/verify session, then resume."
                })
            })
            .collect();
        Ok(json!({
            "version": snap.env.version,
            "platform": snap.env.platform,
            "profiles": {
                "total": snap.profiles.len(),
                "ready": ready,
                "running": running,
                "held": held,
            },
            "queue": {
                "paused": snap.queue.paused,
                "queued": queued,
                "running": active,
            },
            "credits": total_credits,
            "eventCursor": self.event_seq.load(std::sync::atomic::Ordering::Relaxed),
            "actionRequired": action_required,
        }))
    }

    async fn models(&self) -> Result<Value, ApiProblem> {
        Ok(json!({
            "models": MODELS,
            "imageAspects": IMAGE_ASPECTS,
            "nb3": {
                "resolutions": ["1k", "2k"],
                "upscaleTargets": ["2k", "4k", "8k"],
                "thinkingLevels": ["low", "medium", "high", "extra_thorough"],
                "layerActions": ["edit", "remove_background", "extract_layer", "recolor", "remove_object", "transform"]
            }
        }))
    }

    async fn voices(&self) -> Result<Value, ApiProblem> {
        Ok(json!({ "voices": VOICES }))
    }

    async fn characters(&self) -> Result<Value, ApiProblem> {
        let list = self.store.list_characters(false).map_err(map_err)?;
        Ok(json!({ "characters": list }))
    }

    async fn create_character(
        &self,
        caller: &Caller,
        input: CharacterCreateInput,
    ) -> Result<Value, ApiProblem> {
        let portrait = input
            .portrait
            .ok_or_else(|| ApiProblem::invalid("portrait asset token is required", BTreeMap::new()))?;
        if !self
            .store
            .asset_owned_by(&portrait, &caller.owner)
            .map_err(map_err)?
        {
            return Err(ApiProblem::not_found("Portrait asset not found"));
        }
        if let Some(ref body_tok) = input.body
            && !self
                .store
                .asset_owned_by(body_tok, &caller.owner)
                .map_err(map_err)?
        {
            return Err(ApiProblem::not_found("Body asset not found"));
        }
        let now = chrono::Utc::now().timestamp_millis();
        let id = Uuid::new_v4().to_string();
        let hash = character_hash(
            &input.name,
            &input.personality,
            &portrait,
            input.body.as_deref(),
            &input.voice,
        );
        let ch = Character {
            id,
            name: input.name,
            personality: input.personality,
            portrait_token: portrait,
            portrait_path: None,
            body_token: input.body,
            voice: input.voice,
            content_hash: hash,
            created_at: now,
            updated_at: now,
        };
        self.store.save_character(&ch).map_err(map_err)?;
        self.notify_change();
        Ok(serde_json::to_value(ch).unwrap())
    }

    async fn update_character(
        &self,
        caller: &Caller,
        id: &str,
        input: CharacterUpdateInput,
    ) -> Result<Value, ApiProblem> {
        let mut ch = self
            .store
            .get_character(id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Character not found"))?;
        if !self
            .store
            .asset_owned_by(&ch.portrait_token, &caller.owner)
            .map_err(map_err)?
        {
            return Err(ApiProblem::not_found("Character not found"));
        }
        if let Some(n) = input.name {
            ch.name = n;
        }
        if let Some(p) = input.personality {
            ch.personality = p;
        }
        if let Some(port) = input.portrait {
            if !self
                .store
                .asset_owned_by(&port, &caller.owner)
                .map_err(map_err)?
            {
                return Err(ApiProblem::not_found("Portrait asset not found"));
            }
            ch.portrait_token = port;
        }
        if let Some(body) = input.body {
            if !self
                .store
                .asset_owned_by(&body, &caller.owner)
                .map_err(map_err)?
            {
                return Err(ApiProblem::not_found("Body asset not found"));
            }
            ch.body_token = Some(body);
        }
        if let Some(v) = input.voice {
            ch.voice = v;
        }
        ch.content_hash = character_hash(
            &ch.name,
            &ch.personality,
            &ch.portrait_token,
            ch.body_token.as_deref(),
            &ch.voice,
        );
        ch.updated_at = chrono::Utc::now().timestamp_millis();
        self.store.save_character(&ch).map_err(map_err)?;
        self.notify_change();
        Ok(serde_json::to_value(ch).unwrap())
    }

    async fn upload_image(
        &self,
        caller: &Caller,
        name: &str,
        data: Vec<u8>,
    ) -> Result<Value, ApiProblem> {
        let rec = stage_bytes_asset(
            &self.store,
            &self.data_dir.join("assets"),
            name,
            &data,
            &caller.owner,
            true,
        )
        .map_err(map_err)?;
        Ok(json!({
            "ref": rec.token,
            "name": rec.name,
            "bytes": rec.bytes,
            "mime": rec.mime,
        }))
    }

    async fn upload_video(
        &self,
        caller: &Caller,
        name: &str,
        staged_path: &Path,
    ) -> Result<Value, ApiProblem> {
        let data = tokio::fs::read(staged_path)
            .await
            .map_err(|e| ApiProblem::internal(e.to_string()))?;
        let meta = probe_video(staged_path)
            .await
            .map_err(|e| ApiProblem::invalid(e.to_string(), BTreeMap::new()))?;
        let mut rec = stage_bytes_asset(
            &self.store,
            &self.data_dir.join("assets"),
            name,
            &data,
            &caller.owner,
            true,
        )
        .map_err(map_err)?;
        rec.duration_ms = Some(meta.duration_ms);
        self.store.upsert_asset(&rec).map_err(map_err)?;
        Ok(json!({
            "ref": rec.token,
            "name": rec.name,
            "bytes": rec.bytes,
            "durationMs": rec.duration_ms,
        }))
    }

    async fn create_job(
        &self,
        caller: &Caller,
        input: JobCreateInput,
        idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem> {
        let req_hash = canonical_json_hash(&serde_json::to_value(&input).unwrap());

        for tok in input
            .start_image
            .iter()
            .chain(input.end_image.iter())
            .chain(input.edit_video.iter())
            .chain(input.ref_images.iter().flatten())
        {
            if !self
                .store
                .asset_owned_by(tok, &caller.owner)
                .map_err(map_err)?
            {
                return Err(ApiProblem::not_found("Referenced asset not found"));
            }
        }

        let spec = validate_spec(&JobSpec {
            mode: input.mode,
            prompt: input.prompt,
            model: input.model,
            aspect: input.aspect,
            count: input.count,
            resolution: input.resolution,
            duration_sec: input.duration_sec,
            start_image: input.start_image,
            end_image: input.end_image,
            ref_images: input.ref_images,
            characters: input.characters,
            source: None,
            upscale_to: None,
            edit_video: input.edit_video,
            thinking_level: input.thinking_level,
            image_upscale_to: None,
            transparent_bg: input.transparent_bg,
            segment_edit: None,
        })
        .map_err(|errs| ApiProblem::invalid("Invalid job parameters", errs))?;

        let estimate = estimate_credits(&spec);
        let now = chrono::Utc::now().timestamp_millis();
        let job_id = Uuid::new_v4().to_string();

        if let Some(existing) = self
            .store
            .reserve_idempotency_key(&flowdock_store::IdempotencyRecord {
                key_id: caller.key_id.clone(),
                idem_key: idempotency_key.to_string(),
                request_hash: req_hash.clone(),
                job_id: job_id.clone(),
                created_at: now,
            })
            .map_err(map_err)?
        {
            if existing.request_hash != req_hash {
                return Err(ApiProblem::new(
                    StatusCode::CONFLICT,
                    "idempotency_conflict",
                    "Idempotency conflict",
                    Some("Idempotency-Key already used with a different request body".into()),
                ));
            }
            let job = self
                .store
                .get_job(&existing.job_id)
                .map_err(map_err)?
                .ok_or_else(|| ApiProblem::not_found("Job missing"))?;
            return Ok(CreatedResult {
                value: serde_json::to_value(job.job).unwrap(),
                created: false,
            });
        }

        if caller.daily_cap > 0 {
            let day_start = chrono::Local::now()
                .date_naive()
                .and_hms_opt(0, 0, 0)
                .map(|dt| dt.and_local_timezone(chrono::Local).unwrap().timestamp_millis())
                .unwrap_or(0);
            let committed = self.owner_committed_today(&caller.owner, day_start);
            if committed + estimate > caller.daily_cap {
                let _ = self
                    .store
                    .delete_idempotency_key(&caller.key_id, idempotency_key);
                return Err(ApiProblem::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "daily_cap",
                    "API key daily credit cap reached",
                    Some(format!(
                        "Committed {committed} + need {estimate} > cap {}",
                        caller.daily_cap
                    )),
                ));
            }
        }

        let profiles = match self.store.list_profiles() {
            Ok(p) => p,
            Err(e) => {
                let _ = self
                    .store
                    .delete_idempotency_key(&caller.key_id, idempotency_key);
                return Err(map_err(e));
            }
        };
        if profiles.is_empty() {
            let _ = self
                .store
                .delete_idempotency_key(&caller.key_id, idempotency_key);
            return Err(ApiProblem::new(
                StatusCode::CONFLICT,
                "no_profiles",
                "No profiles configured",
                Some("Add at least one profile before creating jobs".into()),
            ));
        }
        let pool: Vec<String> = profiles.into_iter().map(|p| p.id).collect();
        let batch_id = Uuid::new_v4().to_string();

        if let Err(e) = self.queue.enqueue(&[NewJob {
            id: job_id.clone(),
            batch_id,
            profile_id: None,
            pool,
            pinned: false,
            spec,
            estimate,
            owner: caller.owner.clone(),
            turn_id: None,
            idempotency_key: Some(idempotency_key.to_string()),
            request_hash: Some(req_hash),
            parent_output_id: None,
            origin: Some(match caller.transport {
                flowdock_api::ops::TransportKind::Mcp => JobOrigin::Mcp,
                flowdock_api::ops::TransportKind::Rest => JobOrigin::Api,
            }),
            owner_label: Some(caller.name.clone()),
            character_ids: None,
        }]) {
            let _ = self
                .store
                .delete_idempotency_key(&caller.key_id, idempotency_key);
            return Err(map_err(e));
        }

        let job = self
            .store
            .get_job(&job_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::internal("Inserted job missing"))?;
        self.notify_change();
        Ok(CreatedResult {
            value: serde_json::to_value(job.job).unwrap(),
            created: true,
        })
    }

    async fn get_job(&self, caller: &Caller, id: &str) -> Result<Value, ApiProblem> {
        let rec = self
            .store
            .get_job(id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Job not found"))?;
        if rec.owner != caller.owner {
            return Err(ApiProblem::not_found("Job not found"));
        }
        Ok(serde_json::to_value(rec.job).unwrap())
    }

    async fn wait_job(
        &self,
        caller: &Caller,
        id: &str,
        timeout_sec: u64,
    ) -> Result<WaitJobResult, ApiProblem> {
        let initial = self
            .store
            .get_job(id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Job not found"))?;
        if initial.owner != caller.owner {
            return Err(ApiProblem::not_found("Job not found"));
        }
        if matches!(
            initial.job.status,
            JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled
        ) {
            return Ok(WaitJobResult {
                job: serde_json::to_value(initial.job).unwrap(),
                result: WaitResultKind::Final,
            });
        }

        let mut rx = self.events.subscribe();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(timeout_sec);
        loop {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            if rem.is_zero() {
                let latest = self.store.get_job(id).map_err(map_err)?.unwrap_or(initial);
                return Ok(WaitJobResult {
                    job: serde_json::to_value(latest.job).unwrap(),
                    result: WaitResultKind::Timeout,
                });
            }
            let _ = tokio::time::timeout(rem, rx.recv()).await;
            let latest = self
                .store
                .get_job(id)
                .map_err(map_err)?
                .ok_or_else(|| ApiProblem::not_found("Job not found"))?;
            if matches!(
                latest.job.status,
                JobStatus::Done | JobStatus::Failed | JobStatus::Cancelled
            ) {
                return Ok(WaitJobResult {
                    job: serde_json::to_value(latest.job).unwrap(),
                    result: WaitResultKind::Final,
                });
            }
            if latest.job.status != initial.job.status || latest.job.stage != initial.job.stage {
                return Ok(WaitJobResult {
                    job: serde_json::to_value(latest.job).unwrap(),
                    result: WaitResultKind::Changed,
                });
            }
        }
    }

    async fn list_jobs(
        &self,
        caller: &Caller,
        limit: Option<usize>,
        _cursor: Option<&str>,
    ) -> Result<Value, ApiProblem> {
        let lim = limit.unwrap_or(20).clamp(1, 100);
        let page = self.store.load_jobs(lim * 2, None).map_err(map_err)?;
        let jobs: Vec<_> = page
            .jobs
            .into_iter()
            .filter(|j| {
                self.store
                    .get_job(&j.id)
                    .ok()
                    .flatten()
                    .is_some_and(|r| r.owner == caller.owner)
            })
            .take(lim)
            .collect();
        Ok(json!({ "jobs": jobs, "nextCursor": Value::Null }))
    }

    async fn cancel_job(&self, caller: &Caller, id: &str) -> Result<Value, ApiProblem> {
        let rec = self
            .store
            .get_job(id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Job not found"))?;
        if rec.owner != caller.owner {
            return Err(ApiProblem::not_found("Job not found"));
        }
        self.queue.cancel(id).map_err(map_err)?;
        self.notify_change();
        let updated = self.store.get_job(id).map_err(map_err)?.unwrap_or(rec);
        Ok(serde_json::to_value(updated.job).unwrap())
    }

    async fn follow_up(
        &self,
        caller: &Caller,
        output_id: &str,
        action: FollowUpAction,
        prompt: &str,
        idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem> {
        let kind = match action {
            FollowUpAction::Extend => flowdock_domain::FollowUpKind::Extend,
            FollowUpAction::Edit => flowdock_domain::FollowUpKind::Edit,
        };
        let out = self
            .store
            .get_output(output_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Output not found"))?;
        let parent_job = self
            .store
            .get_job(&out.job_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Parent job not found"))?;
        if parent_job.owner != caller.owner {
            return Err(ApiProblem::not_found("Output not found"));
        }
        let job = self
            .follow_up_output_internal(
                &out.job_id,
                out.index,
                kind,
                prompt,
                caller.owner.clone(),
                Some(idempotency_key.to_string()),
                Some(caller.key_id.clone()),
            )
            .map_err(map_err)?;
        Ok(CreatedResult {
            value: serde_json::to_value(job).unwrap(),
            created: true,
        })
    }

    async fn upscale(
        &self,
        caller: &Caller,
        output_id: &str,
        idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem> {
        let out = self
            .store
            .get_output(output_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Output not found"))?;
        let parent_job = self
            .store
            .get_job(&out.job_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Parent job not found"))?;
        if parent_job.owner != caller.owner {
            return Err(ApiProblem::not_found("Output not found"));
        }
        let req_hash = canonical_json_hash(&json!({
            "op": "upscale",
            "outputId": output_id,
        }));
        let now = chrono::Utc::now().timestamp_millis();
        let placeholder_job_id = Uuid::new_v4().to_string();
        if let Some(existing) = self
            .store
            .reserve_idempotency_key(&flowdock_store::IdempotencyRecord {
                key_id: caller.key_id.clone(),
                idem_key: idempotency_key.to_string(),
                request_hash: req_hash.clone(),
                job_id: placeholder_job_id.clone(),
                created_at: now,
            })
            .map_err(map_err)?
        {
            if existing.request_hash != req_hash {
                return Err(ApiProblem::new(
                    StatusCode::CONFLICT,
                    "idempotency_conflict",
                    "Idempotency conflict",
                    Some("Idempotency-Key already used with a different request body".into()),
                ));
            }
            let job = self
                .store
                .get_job(&existing.job_id)
                .map_err(map_err)?
                .ok_or_else(|| ApiProblem::not_found("Job missing"))?;
            return Ok(CreatedResult {
                value: serde_json::to_value(job.job).unwrap(),
                created: false,
            });
        }

        let estimate = estimate_credits(&parent_job.job.spec);
        if caller.daily_cap > 0 {
            let day_start = chrono::Local::now()
                .date_naive()
                .and_hms_opt(0, 0, 0)
                .map(|dt| dt.and_local_timezone(chrono::Local).unwrap().timestamp_millis())
                .unwrap_or(0);
            let committed = self.owner_committed_today(&caller.owner, day_start);
            if committed + estimate > caller.daily_cap {
                let _ = self
                    .store
                    .delete_idempotency_key(&caller.key_id, idempotency_key);
                return Err(ApiProblem::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "daily_cap",
                    "API key daily credit cap reached",
                    Some(format!(
                        "Committed {committed} + need {estimate} > cap {}",
                        caller.daily_cap
                    )),
                ));
            }
        }

        let job = match self.upscale_output_internal_with_id(
            &out.job_id,
            out.index,
            caller.owner.clone(),
            Some(idempotency_key.to_string()),
            Some(caller.key_id.clone()),
            Some(placeholder_job_id),
            Some(req_hash),
        ) {
            Ok(j) => j,
            Err(e) => {
                let _ = self
                    .store
                    .delete_idempotency_key(&caller.key_id, idempotency_key);
                return Err(map_err(e));
            }
        };
        Ok(CreatedResult {
            value: serde_json::to_value(job).unwrap(),
            created: true,
        })
    }

    async fn upscale_with_target(
        &self,
        caller: &Caller,
        output_id: &str,
        target: Option<ImageUpscaleTarget>,
        idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem> {
        let out = self
            .store
            .get_output(output_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Output not found"))?;
        if out.kind == FlowKind::Image {
            let parent_job = self
                .store
                .get_job(&out.job_id)
                .map_err(map_err)?
                .ok_or_else(|| ApiProblem::not_found("Parent job not found"))?;
            if parent_job.owner != caller.owner {
                return Err(ApiProblem::not_found("Output not found"));
            }
            let t = target.unwrap_or(ImageUpscaleTarget::K2);
            let job = self
                .upscale_image_output(&out.job_id, out.index, t, caller.owner.clone())
                .map_err(map_err)?;
            return Ok(CreatedResult {
                value: serde_json::to_value(job).unwrap(),
                created: true,
            });
        }
        self.upscale(caller, output_id, idempotency_key).await
    }

    async fn edit_image(
        &self,
        caller: &Caller,
        input: ImageEditInput,
        idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem> {
        let out = self
            .store
            .get_output(&input.output_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Output not found"))?;
        let parent_job = self
            .store
            .get_job(&out.job_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Parent job not found"))?;
        if parent_job.owner != caller.owner {
            return Err(ApiProblem::not_found("Output not found"));
        }
        let job = self
            .follow_up_output_with_nb3_options(
                &out.job_id,
                out.index,
                flowdock_domain::FollowUpKind::Edit,
                &input.prompt,
                input.model,
                None,
                input.aspect,
                input.resolution,
                input.thinking_level,
                input.transparent_bg,
                caller.owner.clone(),
                Some(idempotency_key.to_string()),
                Some(caller.key_id.clone()),
            )
            .map_err(map_err)?;
        Ok(CreatedResult {
            value: serde_json::to_value(job).unwrap(),
            created: true,
        })
    }

    async fn detect_objects(
        &self,
        caller: &Caller,
        output_id: &str,
    ) -> Result<Value, ApiProblem> {
        let out = self
            .store
            .get_output(output_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Output not found"))?;
        let parent_job = self
            .store
            .get_job(&out.job_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Parent job not found"))?;
        if parent_job.owner != caller.owner {
            return Err(ApiProblem::not_found("Output not found"));
        }
        if let Ok(Some(cached)) = self.store.get_output_segments(output_id)
            && !cached.is_empty()
        {
            return Ok(json!({
                "outputId": output_id,
                "objects": cached,
                "cached": true,
            }));
        }
        let segs = self
            .inspect_image_segments(output_id)
            .await
            .map_err(map_err)?;
        Ok(json!({
            "outputId": output_id,
            "objects": segs,
            "cached": false,
        }))
    }

    async fn layer_edit(
        &self,
        caller: &Caller,
        input: LayerEditInput,
        _idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem> {
        let out = self
            .store
            .get_output(&input.output_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Output not found"))?;
        let parent_job = self
            .store
            .get_job(&out.job_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Parent job not found"))?;
        if parent_job.owner != caller.owner {
            return Err(ApiProblem::not_found("Output not found"));
        }
        let job = self
            .segment_edit_output(
                &out.job_id,
                out.index,
                &input.prompt,
                input.segment_edit,
                input.model,
                input.resolution,
                input.thinking_level,
                caller.owner.clone(),
            )
            .map_err(map_err)?;
        Ok(CreatedResult {
            value: serde_json::to_value(job).unwrap(),
            created: true,
        })
    }

    fn subscribe_events(&self) -> Option<tokio::sync::broadcast::Receiver<WorkspaceEvent>> {
        Some(self.api_events.subscribe())
    }

    async fn poll_events(
        &self,
        caller: &Caller,
        cursor: u64,
        timeout_sec: u64,
    ) -> Result<Value, ApiProblem> {
        self.emit_workspace_deltas();
        let filter_ev = |ev: &WorkspaceEvent| -> bool {
            ev.seq > cursor
                && (ev.owner.is_none() || ev.owner.as_deref() == Some(caller.owner.as_str()))
        };
        let collect_now = || -> (u64, Vec<WorkspaceEvent>) {
            let log = self.event_log.lock().unwrap();
            let evs: Vec<WorkspaceEvent> = log.iter().filter(|e| filter_ev(e)).cloned().collect();
            let next_cursor = evs
                .last()
                .map(|e| e.seq)
                .unwrap_or_else(|| self.event_seq.load(std::sync::atomic::Ordering::Relaxed).max(cursor));
            (next_cursor, evs)
        };

        let (next_cursor, evs) = collect_now();
        if !evs.is_empty() || timeout_sec == 0 {
            return Ok(json!({ "cursor": next_cursor, "events": evs }));
        }

        let mut rx = self.api_events.subscribe();
        let deadline = tokio::time::Instant::now()
            + std::time::Duration::from_secs(timeout_sec.min(API_WAIT_MAX_SEC));
        loop {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            if rem.is_zero() {
                let (nc, evs) = collect_now();
                return Ok(json!({ "cursor": nc, "events": evs }));
            }
            match tokio::time::timeout(rem, rx.recv()).await {
                Ok(Ok(ev)) if filter_ev(&ev) => {
                    let (nc, evs) = collect_now();
                    return Ok(json!({ "cursor": nc.max(ev.seq), "events": if evs.is_empty() { vec![ev] } else { evs } }));
                }
                Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                _ => {
                    let (nc, evs) = collect_now();
                    return Ok(json!({ "cursor": nc, "events": evs }));
                }
            }
        }
    }

    async fn read_resource(
        &self,
        caller: &Caller,
        uri: &str,
    ) -> Result<Option<Value>, ApiProblem> {
        if uri == "flowdock://queue" {
            let snap = self.snapshot();
            let own_jobs: Vec<_> = snap
                .jobs
                .into_iter()
                .filter(|j| {
                    self.store
                        .get_job(&j.id)
                        .ok()
                        .flatten()
                        .is_some_and(|r| r.owner == caller.owner)
                })
                .take(50)
                .collect();
            return Ok(Some(json!({
                "paused": snap.queue.paused,
                "active": snap.queue.active,
                "holds": snap.queue.holds,
                "jobs": own_jobs,
                "eventCursor": self.event_seq.load(std::sync::atomic::Ordering::Relaxed),
            })));
        }
        if uri == "flowdock://accounts" {
            let snap = self.snapshot();
            let accounts: Vec<Value> = snap
                .profiles
                .into_iter()
                .map(|p| {
                    json!({
                        "id": p.id,
                        "name": p.name,
                        "sessionState": p.session.state,
                        "chromeState": p.chrome.state,
                        "controlMode": p.chrome.control_mode,
                        "credits": p.flow.credits,
                        "held": snap.queue.holds.get(&p.id),
                    })
                })
                .collect();
            return Ok(Some(json!({ "accounts": accounts })));
        }
        if let Some(job_id) = uri.strip_prefix("flowdock://jobs/") {
            let job = self.get_job(caller, job_id).await?;
            return Ok(Some(job));
        }
        Ok(None)
    }

    async fn output_file(
        &self,
        caller: &Caller,
        output_id: &str,
    ) -> Result<OutputFileInfo, ApiProblem> {
        let out = self
            .store
            .get_output(output_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Output not found"))?;
        let job = self
            .store
            .get_job(&out.job_id)
            .map_err(map_err)?
            .ok_or_else(|| ApiProblem::not_found("Output not found"))?;
        if job.owner != caller.owner {
            return Err(ApiProblem::not_found("Output not found"));
        }
        Ok(OutputFileInfo {
            path: PathBuf::from(out.local_path),
            mime: out.mime,
            bytes: out.bytes,
            name: out.name,
        })
    }

    fn agent_guide(&self, remote_url: Option<&str>) -> String {
        let s = self.store.get_settings().unwrap_or_default();
        self.build_agent_guide(s.api_port, remote_url)
    }

    async fn lookup_key_by_hash(&self, sha256_hex: &str) -> Result<Option<ApiKeyRecord>, ApiProblem> {
        let rec = self.store.api_key_by_hash(sha256_hex).map_err(map_err)?;
        Ok(rec.map(|k| ApiKeyRecord {
            id: k.id,
            name: k.name,
            prefix: k.prefix,
            sha256: k.sha256,
            scopes: k.scopes,
            daily_cap: k.daily_cap,
            created_at: k.created_at,
            last_used_at: k.last_used_at,
            revoked_at: k.revoked_at,
            remote: k.remote,
        }))
    }

    async fn lookup_key_by_id(&self, key_id: &str) -> Result<Option<ApiKeyRecord>, ApiProblem> {
        let keys = self.store.list_api_keys().map_err(map_err)?;
        Ok(keys.into_iter().find(|k| k.id == key_id).map(|k| ApiKeyRecord {
            id: k.id,
            name: k.name,
            prefix: k.prefix,
            sha256: k.sha256,
            scopes: k.scopes,
            daily_cap: k.daily_cap,
            created_at: k.created_at,
            last_used_at: k.last_used_at,
            revoked_at: k.revoked_at,
            remote: k.remote,
        }))
    }

    async fn touch_key(&self, key_id: &str, now_ms: i64) {
        let _ = self.store.touch_api_key(key_id, now_ms);
    }

    async fn lookup_oauth_client(
        &self,
        client_id: &str,
    ) -> Result<Option<OAuthClientRecord>, ApiProblem> {
        let rec = self.store.get_oauth_client(client_id).map_err(map_err)?;
        Ok(rec.map(|c| OAuthClientRecord {
            id: c.id,
            name: c.name,
            redirect_uris: c.redirect_uris,
            created_at: c.created_at,
        }))
    }

    async fn register_oauth_client(&self, client: OAuthClientRecord) -> Result<(), ApiProblem> {
        if self.store.count_oauth_clients().map_err(map_err)? >= 200 {
            return Err(ApiProblem::new(
                StatusCode::TOO_MANY_REQUESTS,
                "client_limit_reached",
                "Maximum number of registered OAuth clients reached",
                None,
            ));
        }
        self.store
            .add_oauth_client(&flowdock_store::OAuthClientRecord {
                id: client.id,
                name: client.name,
                redirect_uris: client.redirect_uris,
                created_at: client.created_at,
                granted_at: None,
            })
            .map_err(map_err)
    }

    async fn lookup_oauth_grant_by_access_hash(
        &self,
        access_sha256: &str,
    ) -> Result<Option<OAuthGrantRecord>, ApiProblem> {
        let rec = self.store.grant_by_access(access_sha256).map_err(map_err)?;
        Ok(rec.map(map_grant))
    }

    async fn lookup_oauth_grant_by_refresh_hash(
        &self,
        refresh_sha256: &str,
    ) -> Result<Option<OAuthGrantRecord>, ApiProblem> {
        let rec = self.store.grant_by_refresh(refresh_sha256).map_err(map_err)?;
        Ok(rec.map(map_grant))
    }

    async fn create_oauth_grant(&self, grant: OAuthGrantRecord) -> Result<(), ApiProblem> {
        self.store
            .add_oauth_grant(&flowdock_store::OAuthGrantRecord {
                id: grant.id,
                client_id: grant.client_id,
                key_id: grant.key_id,
                scopes: grant.scopes,
                redirect_uri: grant.redirect_uri,
                access_sha256: grant.access_hash,
                access_expires: grant.access_expires,
                refresh_sha256: grant.refresh_hash,
                refresh_expires: grant.refresh_expires,
                prev_refresh_sha256: grant.prev_refresh_hash,
                prev_refresh_until: None,
                created_at: grant.created_at,
                last_used_at: grant.last_used_at,
                revoked_at: grant.revoked_at,
            })
            .map_err(map_err)
    }

    async fn rotate_oauth_grant(
        &self,
        grant_id: &str,
        new_access_hash: &str,
        new_access_expires: i64,
        new_refresh_hash: &str,
        new_refresh_expires: i64,
        prev_refresh_hash: Option<&str>,
        now_ms: i64,
    ) -> Result<(), ApiProblem> {
        self.store
            .rotate_oauth_grant(
                grant_id,
                new_access_hash,
                new_access_expires,
                new_refresh_hash,
                new_refresh_expires,
                prev_refresh_hash,
                now_ms,
            )
            .map_err(map_err)
    }

    async fn revoke_oauth_grant(&self, grant_id: &str, now_ms: i64) -> Result<(), ApiProblem> {
        self.store
            .revoke_oauth_grant(grant_id, now_ms)
            .map_err(map_err)
    }

    async fn touch_oauth_grant(&self, grant_id: &str, now_ms: i64) {
        let _ = self.store.touch_oauth_grant(grant_id, now_ms);
    }

    fn private_dirs(&self) -> Vec<PathBuf> {
        vec![self.data_dir.clone(), self.library_dir()]
    }

    fn upload_dir(&self) -> PathBuf {
        self.data_dir.join("uploads")
    }

    async fn record_audit(&self, entry: AuditEntry) {
        let _ = self.store.add_audit(&ApiAuditRecord {
            ts: entry.ts,
            key_id: entry.key_id,
            transport: entry.transport.to_string(),
            method: entry.method,
            route: entry.route,
            status: entry.status,
            ms: entry.ms,
            remote: entry.remote,
            ip: None,
        });
    }
}

#[allow(dead_code)]
fn _keep_job_mode(_: JobMode) {}
