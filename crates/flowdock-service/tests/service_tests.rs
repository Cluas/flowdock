use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use flowdock_api::{ApiController, ApiServerConfig, ListenerKind};
use flowdock_domain::{
    ApiKeyDraft, ApiScope, JobMode, JobStatus, NetworkPrefs, ProfileInput, ProxyChange,
};
use flowdock_service::{BatchJobInput, ServiceConfig, StudioService};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

fn temp_config() -> ServiceConfig {
    let base = std::env::temp_dir().join(format!("flowdock-svc-test-{}", Uuid::new_v4()));
    ServiceConfig {
        data_dir: base.join("data"),
        library_dir: base.join("library"),
        use_memory_vault: true,
        version: "0.1.0-test".into(),
    }
}

#[tokio::test]
async fn service_profile_queue_and_live_api_mcp() {
    let cfg = temp_config();
    let svc = StudioService::open(cfg.clone()).unwrap();

    // 1. Create a profile with an encrypted proxy
    let p = svc
        .create_profile(ProfileInput {
            name: "Main US".into(),
            avatar: 1,
            note: "test".into(),
            proxy: ProxyChange::Set {
                raw: "http://user1:secret@127.0.0.1:8888".into(),
            },
            network: Some(NetworkPrefs::default()),
        })
        .unwrap();
    assert_eq!(p.name, "Main US");
    assert!(p.proxy.as_ref().unwrap().has_password);

    // 2. Enqueue a job & cancel it
    let jobs = svc
        .add_batch_jobs(BatchJobInput {
            mode: JobMode::Image,
            model: "nano-banana-2.1".into(),
            aspect: "16:9".into(),
            count: 1,
            resolution: None,
            duration_sec: None,
            start_image: None,
            end_image: None,
            ref_images: None,
            characters: None,
            edit_video: None,
            thinking_level: None,
            transparent_bg: None,
            prompts: vec!["Paper boat in rain".into()],
            profile_ids: vec![p.id.clone()],
            distribute: "spread".into(),
            origin: None,
        })
        .unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].status, JobStatus::Queued);
    svc.queue.cancel(&jobs[0].id).unwrap();
    let cancelled = svc.store.get_job(&jobs[0].id).unwrap().unwrap();
    assert_eq!(cancelled.job.status, JobStatus::Cancelled);

    // 3. Create API key & test live router wired to real StudioService
    let key_res = svc
        .create_api_key(ApiKeyDraft {
            name: "Claude Test".into(),
            scopes: vec![ApiScope::Read, ApiScope::Generate, ApiScope::Characters],
            daily_cap: 100,
            remote: false,
        })
        .unwrap();
    assert!(key_res.key.starts_with("fsk_"));

    let ctrl = ApiController::new(
        svc.clone(),
        ApiServerConfig {
            api_port: 47831,
            remote_port: 47832,
            version: "0.1.0-test".into(),
            public_host: None,
        },
    );
    let router = ctrl.router(ListenerKind::Local);

    // Origin header rejected with 403
    let origin_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/status")
                .header(header::HOST, "127.0.0.1:47831")
                .header(header::ORIGIN, "https://evil.example")
                .header(header::AUTHORIZATION, format!("Bearer {}", key_res.key))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(origin_res.status(), StatusCode::FORBIDDEN);

    // GET /v1/status
    let status_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/status")
                .header(header::HOST, "127.0.0.1:47831")
                .header(header::AUTHORIZATION, format!("Bearer {}", key_res.key))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_res.status(), StatusCode::OK);
    let body_bytes = status_res.into_body().collect().await.unwrap().to_bytes();
    let status_json: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(status_json["profiles"]["total"], 1);

    // POST /mcp tools/list -> 18 tools
    let mcp_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": {}
    });
    let mcp_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header(header::HOST, "127.0.0.1:47831")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, format!("Bearer {}", key_res.key))
                .body(Body::from(mcp_req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mcp_res.status(), StatusCode::OK);
    let mcp_bytes = mcp_res.into_body().collect().await.unwrap().to_bytes();
    let mcp_json: Value = serde_json::from_slice(&mcp_bytes).unwrap();
    assert_eq!(mcp_json["result"]["tools"].as_array().unwrap().len(), 18);

    // Verify audit entries were recorded in SQLite (P1-1)
    assert!(!svc.list_api_audit().unwrap().is_empty());

    // Verify VideoExtend without a source fails closed at enqueue time
    let extend_res = svc.add_batch_jobs(BatchJobInput {
        mode: JobMode::VideoExtend,
        model: "omni-1.2-flash".into(),
        aspect: "16:9".into(),
        count: 1,
        resolution: Some("360p".into()),
        duration_sec: Some(4),
        start_image: None,
        end_image: None,
        ref_images: None,
        characters: None,
        edit_video: None,
        thinking_level: None,
        transparent_bg: None,
        prompts: vec!["extend shot".into()],
        profile_ids: vec![p.id.clone()],
        distribute: "spread".into(),
        origin: None,
    });
    assert!(extend_res.is_err());

    // Verify native follow-up ImageEdit, VideoEdit, and VideoExtend link parent_output_id cleanly
    let img_parent_id = Uuid::new_v4().to_string();
    let img_out_id = Uuid::new_v4().to_string();
    let now_f = chrono::Utc::now().timestamp_millis();
    let img_spec = flowdock_domain::validate_spec(&flowdock_domain::JobSpec {
        mode: JobMode::Image,
        prompt: "alpine cabin".into(),
        model: "nano-banana-2.1".into(),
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
    })
    .unwrap();
    svc.queue
        .enqueue(&[flowdock_store::NewJob {
            id: img_parent_id.clone(),
            batch_id: "b-parent".into(),
            profile_id: Some(p.id.clone()),
            pool: vec![p.id.clone()],
            pinned: true,
            spec: img_spec,
            estimate: 0,
            owner: "ui".into(),
            turn_id: None,
            idempotency_key: None,
            request_hash: None,
            parent_output_id: None,
            origin: None,
            owner_label: None,
            character_ids: None,
        }])
        .unwrap();
    svc.store
        .update_job(
            &img_parent_id,
            &flowdock_store::JobPatch {
                status: Some(JobStatus::Done),
                flow_refs: Some(Some(flowdock_domain::FlowRefs {
                    project_id: "11111111-1111-1111-1111-111111111111".into(),
                    outputs: vec![flowdock_domain::FlowOutputRef {
                        media_id: "22222222-2222-2222-2222-222222222222".into(),
                        item_id: Some("33333333-3333-3333-3333-333333333333".into()),
                    }],
                    scene_id: None,
                })),
                finished_at: Some(Some(now_f)),
                updated_at: now_f,
                ..Default::default()
            },
        )
        .unwrap();
    svc.store
        .insert_output(&flowdock_store::OutputRecord {
            id: img_out_id.clone(),
            job_id: img_parent_id.clone(),
            index: 0,
            kind: flowdock_domain::FlowKind::Image,
            name: "cabin.png".into(),
            local_path: "/tmp/cabin.png".into(),
            bytes: 1234,
            sha256: "abc".into(),
            mime: "image/png".into(),
            media_id: "22222222-2222-2222-2222-222222222222".into(),
            created_at: now_f,
            project_id: Some("11111111-1111-1111-1111-111111111111".into()),
            width: Some(1280),
            height: Some(720),
            duration_ms: None,
            variant: flowdock_domain::OutputVariant::Original,
            favorite: false,
            deleted_at: None,
            logo_state: None,
            logo_note: None,
            has_original: false,
            original_path: None,
            in_flow: true,
            follow_ups: None,
            has_alpha: false,
        })
        .unwrap();
    let img_edit_job = svc
        .follow_up_output_with_options(
            &img_parent_id,
            0,
            flowdock_domain::FollowUpKind::Edit,
            "add northern lights",
            Some("nano-banana-3".into()),
            None,
            "ui".into(),
            None,
            None,
        )
        .unwrap();
    assert_eq!(img_edit_job.spec.mode, JobMode::ImageEdit);
    assert_eq!(img_edit_job.spec.model, "nano-banana-3");
    assert_eq!(img_edit_job.parent_output_id.as_deref(), Some(img_out_id.as_str()));
    assert_eq!(
        img_edit_job.spec.source.as_ref().unwrap().item_id,
        "33333333-3333-3333-3333-333333333333"
    );

    // Verify NB3 ImageUpscale (4K/8K), ImageSegment (RemoveBG/Recolor/Transform), and snapshot segment hydration
    let up_job = svc
        .upscale_image_output(
            &img_parent_id,
            0,
            flowdock_domain::ImageUpscaleTarget::K8,
            "ui".into(),
        )
        .unwrap();
    assert_eq!(up_job.spec.mode, JobMode::ImageUpscale);
    assert_eq!(
        up_job.spec.image_upscale_to,
        Some(flowdock_domain::ImageUpscaleTarget::K8)
    );
    assert_eq!(up_job.parent_output_id.as_deref(), Some(img_out_id.as_str()));

    let seg_job = svc
        .segment_edit_output(
            &img_parent_id,
            0,
            "",
            flowdock_domain::SegmentEditSpec {
                action: flowdock_domain::SegmentAction::Transform,
                target_label: "Cabin".into(),
                target_box: Some(flowdock_domain::ImageSegmentBox {
                    id: "seg-0".into(),
                    label: "Cabin".into(),
                    x_pm: 300,
                    y_pm: 420,
                    w_pm: 250,
                    h_pm: 280,
                }),
                color_hex: None,
                transform: Some(flowdock_domain::SpatialTransform {
                    dx_pm: 80,
                    dy_pm: -40,
                    scale_pct: 120,
                    rotation_deg: 12,
                }),
            },
            Some("nano-banana-3".into()),
            Some("2k".into()),
            Some(flowdock_domain::ThinkingLevel::High),
            "ui".into(),
        )
        .unwrap();
    assert_eq!(seg_job.spec.mode, JobMode::ImageSegment);
    assert_eq!(seg_job.spec.resolution.as_deref(), Some("2k"));
    assert_eq!(
        seg_job.spec.thinking_level,
        Some(flowdock_domain::ThinkingLevel::High)
    );
    assert_eq!(seg_job.parent_output_id.as_deref(), Some(img_out_id.as_str()));

    svc.store
        .set_output_segments(
            &img_out_id,
            &[flowdock_domain::ImageSegmentBox {
                id: "seg-0".into(),
                label: "Cabin".into(),
                x_pm: 300,
                y_pm: 420,
                w_pm: 250,
                h_pm: 280,
            }],
            now_f,
        )
        .unwrap();
    let hydrated_snap = svc.snapshot();
    let parent_job_snap = hydrated_snap
        .jobs
        .iter()
        .find(|j| j.id == img_parent_id)
        .unwrap();
    assert_eq!(
        parent_job_snap.outputs[0]
            .segments
            .as_ref()
            .unwrap()[0]
            .label,
        "Cabin"
    );

    // MCP v2 end-to-end checks on real StudioService (scoped to key_res owner):
    let mcp_owner = format!("key:{}", key_res.view.id);
    let mcp_parent_id = Uuid::new_v4().to_string();
    let mcp_out_id = Uuid::new_v4().to_string();
    let mcp_spec = flowdock_domain::validate_spec(&flowdock_domain::JobSpec {
        mode: JobMode::Image,
        prompt: "mcp alpine cabin".into(),
        model: "nano-banana-3".into(),
        aspect: "16:9".into(),
        count: 1,
        resolution: Some("2k".into()),
        duration_sec: None,
        start_image: None,
        end_image: None,
        ref_images: None,
        characters: None,
        source: None,
        upscale_to: None,
        edit_video: None,
        thinking_level: Some(flowdock_domain::ThinkingLevel::High),
        image_upscale_to: None,
        transparent_bg: None,
        segment_edit: None,
    })
    .unwrap();
    svc.queue
        .enqueue(&[flowdock_store::NewJob {
            id: mcp_parent_id.clone(),
            batch_id: "b-mcp-parent".into(),
            profile_id: Some(p.id.clone()),
            pool: vec![p.id.clone()],
            pinned: true,
            spec: mcp_spec,
            estimate: 0,
            owner: mcp_owner.clone(),
            turn_id: None,
            idempotency_key: None,
            request_hash: None,
            parent_output_id: None,
            origin: Some(flowdock_domain::JobOrigin::Mcp),
            owner_label: Some("Claude Test".into()),
            character_ids: None,
        }])
        .unwrap();
    svc.notify_change();
    svc.store
        .update_job(
            &mcp_parent_id,
            &flowdock_store::JobPatch {
                status: Some(JobStatus::Done),
                flow_refs: Some(Some(flowdock_domain::FlowRefs {
                    project_id: "11111111-1111-1111-1111-111111111111".into(),
                    outputs: vec![flowdock_domain::FlowOutputRef {
                        media_id: "44444444-4444-4444-4444-444444444444".into(),
                        item_id: Some("55555555-5555-5555-5555-555555555555".into()),
                    }],
                    scene_id: None,
                })),
                finished_at: Some(Some(now_f)),
                updated_at: now_f,
                ..Default::default()
            },
        )
        .unwrap();
    svc.store
        .insert_output(&flowdock_store::OutputRecord {
            id: mcp_out_id.clone(),
            job_id: mcp_parent_id.clone(),
            index: 0,
            kind: flowdock_domain::FlowKind::Image,
            name: "mcp_cabin.png".into(),
            local_path: "/tmp/mcp_cabin.png".into(),
            bytes: 1234,
            sha256: "def".into(),
            mime: "image/png".into(),
            media_id: "44444444-4444-4444-4444-444444444444".into(),
            created_at: now_f,
            project_id: Some("11111111-1111-1111-1111-111111111111".into()),
            width: Some(1280),
            height: Some(720),
            duration_ms: None,
            variant: flowdock_domain::OutputVariant::Original,
            favorite: false,
            deleted_at: None,
            logo_state: None,
            logo_note: None,
            has_original: false,
            original_path: None,
            in_flow: true,
            follow_ups: None,
            has_alpha: false,
        })
        .unwrap();
    svc.store
        .set_output_segments(
            &mcp_out_id,
            &[flowdock_domain::ImageSegmentBox {
                id: "seg-0".into(),
                label: "Cabin".into(),
                x_pm: 300,
                y_pm: 420,
                w_pm: 250,
                h_pm: 280,
            }],
            now_f,
        )
        .unwrap();
    svc.notify_change();

    // 1) flow_poll_events captures ONLY this key's workspace job events with advancing cursor
    let poll_req = json!({
        "jsonrpc": "2.0",
        "id": 101,
        "method": "tools/call",
        "params": {
            "name": "flow_poll_events",
            "arguments": { "cursor": 0, "timeout_sec": 1 }
        }
    });
    let poll_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header(header::HOST, "127.0.0.1:47831")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, format!("Bearer {}", key_res.key))
                .body(Body::from(poll_req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(poll_res.status(), StatusCode::OK);
    let poll_json: Value = serde_json::from_slice(
        &poll_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    let events = poll_json["result"]["structuredContent"]["events"]
        .as_array()
        .unwrap();
    assert!(!events.is_empty(), "expected job lifecycle events");
    assert!(events.iter().all(|e| e["owner"].is_null() || e["owner"].as_str() == Some(mcp_owner.as_str())));
    assert!(poll_json["result"]["structuredContent"]["cursor"].as_u64().unwrap() >= events.len() as u64);

    // 2) GET /v1/events?cursor=0&once=1 streams SSE frames
    let sse_events_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/events?cursor=0&once=1")
                .header(header::HOST, "127.0.0.1:47831")
                .header(header::AUTHORIZATION, format!("Bearer {}", key_res.key))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(sse_events_res.status(), StatusCode::OK);
    assert!(sse_events_res
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    let sse_events_body = String::from_utf8(
        sse_events_res
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(sse_events_body.contains("event: job_stage"));
    assert!(sse_events_body.contains("event: job_done"));
    assert!(sse_events_body.contains("data: "));

    // 3) Dynamic MCP resources: flowdock://queue, flowdock://accounts, flowdock://jobs/{id}
    for uri in [
        "flowdock://queue".to_string(),
        "flowdock://accounts".to_string(),
        format!("flowdock://jobs/{mcp_parent_id}"),
    ] {
        let r_res = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::HOST, "127.0.0.1:47831")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::AUTHORIZATION, format!("Bearer {}", key_res.key))
                    .body(Body::from(
                        json!({
                            "jsonrpc": "2.0",
                            "id": 102,
                            "method": "resources/read",
                            "params": { "uri": uri }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r_res.status(), StatusCode::OK);
        let r_json: Value =
            serde_json::from_slice(&r_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert!(r_json["error"].is_null(), "resource read failed: {r_json}");
        let txt = r_json["result"]["contents"][0]["text"].as_str().unwrap();
        let _: Value = serde_json::from_str(txt).unwrap();
    }

    // 4) REST GET /v1/outputs/{id}/segments returns cached segments without launching Chrome
    let seg_rest_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(&format!("/v1/outputs/{mcp_out_id}/segments"))
                .header(header::HOST, "127.0.0.1:47831")
                .header(header::AUTHORIZATION, format!("Bearer {}", key_res.key))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(seg_rest_res.status(), StatusCode::OK);
    let seg_rest_json: Value = serde_json::from_slice(
        &seg_rest_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_eq!(seg_rest_json["objects"][0]["label"], "Cabin");
    assert_eq!(seg_rest_json["cached"], true);

    // 5) MCP NB3 tools: flow_edit_image, flow_layer_edit, flow_upscale(target="4k")
    let mcp_edit_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header(header::HOST, "127.0.0.1:47831")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, format!("Bearer {}", key_res.key))
                .body(Body::from(
                    json!({
                        "jsonrpc": "2.0",
                        "id": 103,
                        "method": "tools/call",
                        "params": {
                            "name": "flow_edit_image",
                            "arguments": {
                                "output_id": mcp_out_id,
                                "prompt": "add warm campfire glow",
                                "model": "nano-banana-3",
                                "request_id": "mcp-img-edit-1"
                            }
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let mcp_edit_json: Value = serde_json::from_slice(
        &mcp_edit_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_ne!(mcp_edit_json["result"]["isError"], true, "flow_edit_image failed: {mcp_edit_json}");
    assert_eq!(mcp_edit_json["result"]["structuredContent"]["spec"]["mode"], "image_edit");

    let mcp_layer_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header(header::HOST, "127.0.0.1:47831")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, format!("Bearer {}", key_res.key))
                .body(Body::from(
                    json!({
                        "jsonrpc": "2.0",
                        "id": 104,
                        "method": "tools/call",
                        "params": {
                            "name": "flow_layer_edit",
                            "arguments": {
                                "output_id": mcp_out_id,
                                "segmentEdit": {
                                    "action": "remove_background",
                                    "targetLabel": "Cabin"
                                },
                                "resolution": "2k",
                                "thinkingLevel": "high",
                                "request_id": "mcp-layer-1"
                            }
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let mcp_layer_json: Value = serde_json::from_slice(
        &mcp_layer_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_ne!(mcp_layer_json["result"]["isError"], true, "flow_layer_edit failed: {mcp_layer_json}");
    assert_eq!(mcp_layer_json["result"]["structuredContent"]["spec"]["mode"], "image_segment");

    let mcp_up_res = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header(header::HOST, "127.0.0.1:47831")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::AUTHORIZATION, format!("Bearer {}", key_res.key))
                .body(Body::from(
                    json!({
                        "jsonrpc": "2.0",
                        "id": 105,
                        "method": "tools/call",
                        "params": {
                            "name": "flow_upscale",
                            "arguments": {
                                "output_id": mcp_out_id,
                                "target": "4k",
                                "request_id": "mcp-up-4k-1"
                            }
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let mcp_up_json: Value = serde_json::from_slice(
        &mcp_up_res.into_body().collect().await.unwrap().to_bytes(),
    )
    .unwrap();
    assert_ne!(mcp_up_json["result"]["isError"], true, "flow_upscale failed: {mcp_up_json}");
    assert_eq!(mcp_up_json["result"]["structuredContent"]["spec"]["mode"], "image_upscale");
    assert_eq!(mcp_up_json["result"]["structuredContent"]["spec"]["imageUpscaleTo"], "4k");

    // Verify owner_committed_today includes Done jobs so daily caps hold after completion (P1-2)
    let owner = format!("key:{}", key_res.view.id);
    let now_ms = chrono::Utc::now().timestamp_millis();
    let done_id = Uuid::new_v4().to_string();
    let spec = flowdock_domain::validate_spec(&flowdock_domain::JobSpec {
        mode: JobMode::Image,
        prompt: "done job spend".into(),
        model: "nano-banana-2.1".into(),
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
    })
    .unwrap();
    svc.queue
        .enqueue(&[flowdock_store::NewJob {
            id: done_id.clone(),
            batch_id: "b-cap".into(),
            profile_id: Some(p.id.clone()),
            pool: vec![p.id.clone()],
            pinned: true,
            spec,
            estimate: 35,
            owner: owner.clone(),
            turn_id: None,
            idempotency_key: None,
            request_hash: None,
            parent_output_id: None,
            origin: None,
            owner_label: None,
            character_ids: None,
        }])
        .unwrap();
    svc.store
        .update_job(
            &done_id,
            &flowdock_store::JobPatch {
                status: Some(JobStatus::Done),
                charged: Some(Some(35)),
                finished_at: Some(Some(now_ms)),
                updated_at: now_ms,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(svc.owner_committed_today(&owner, now_ms - 60_000) >= 35);

    // Verify OAuth refresh rotation & revocation persist in SQLite via StudioService ApiOps (P1-1)
    let remote_key = svc
        .create_api_key(ApiKeyDraft {
            name: "Remote Test".into(),
            scopes: vec![ApiScope::Read],
            daily_cap: 50,
            remote: true,
        })
        .unwrap();
    let remote_router = ctrl.router(ListenerKind::Remote);
    ctrl.set_public_host(Some("api.flowdock.test".into()));
    let reg = remote_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/oauth/register")
                .header(header::HOST, "api.flowdock.test")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"client_name":"SvcOAuth","redirect_uris":["http://127.0.0.1:9999/cb"]}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reg.status(), StatusCode::CREATED);
    let reg_json: Value = serde_json::from_slice(&reg.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let client_id = reg_json["client_id"].as_str().unwrap().to_string();
    let verifier = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    use sha2::{Digest, Sha256};
    let challenge = base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        Sha256::digest(verifier.as_bytes()),
    );
    let auth_get = remote_router
        .clone()
        .oneshot(
            Request::builder()
                .uri(&format!(
                    "/oauth/authorize?client_id={client_id}&redirect_uri=http%3A%2F%2F127.0.0.1%3A9999%2Fcb&response_type=code&code_challenge={challenge}&code_challenge_method=S256"
                ))
                .header(header::HOST, "api.flowdock.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let auth_html = String::from_utf8(auth_get.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
    let marker = "name=\"consent_id\" value=\"";
    let start = auth_html.find(marker).unwrap() + marker.len();
    let cid = &auth_html[start..start + 36];
    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("consent_id", cid)
        .append_pair("api_key", &remote_key.key)
        .finish();
    let auth_post = remote_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/oauth/authorize")
                .header(header::HOST, "api.flowdock.test")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(form))
                .unwrap(),
        )
        .await
        .unwrap();
    let loc = auth_post.headers().get(header::LOCATION).unwrap().to_str().unwrap();
    let code = url::Url::parse(loc)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    let tok_form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", &code)
        .append_pair("code_verifier", verifier)
        .append_pair("redirect_uri", "http://127.0.0.1:9999/cb")
        .append_pair("client_id", &client_id)
        .finish();
    let tok_res = remote_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/oauth/token")
                .header(header::HOST, "api.flowdock.test")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(tok_form))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(tok_res.status(), StatusCode::OK);
    let tok_json: Value = serde_json::from_slice(&tok_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let refresh_tok = tok_json["refresh_token"].as_str().unwrap().to_string();

    let ref_form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "refresh_token")
        .append_pair("refresh_token", &refresh_tok)
        .finish();
    let ref_res = remote_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/oauth/token")
                .header(header::HOST, "api.flowdock.test")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(ref_form))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ref_res.status(), StatusCode::OK);
    let ref_json: Value = serde_json::from_slice(&ref_res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let rotated_access = ref_json["access_token"].as_str().unwrap().to_string();

    let revoke_form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("token", &rotated_access)
        .finish();
    let rev_res = remote_router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/oauth/revoke")
                .header(header::HOST, "api.flowdock.test")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(revoke_form))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rev_res.status(), StatusCode::OK);

    let after_revoke = remote_router
        .oneshot(
            Request::builder()
                .uri("/v1/status")
                .header(header::HOST, "api.flowdock.test")
                .header(header::AUTHORIZATION, format!("Bearer {rotated_access}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_revoke.status(), StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(cfg.data_dir.parent().unwrap());
}
