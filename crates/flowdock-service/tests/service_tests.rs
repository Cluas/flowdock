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

    // POST /mcp tools/list -> 14 tools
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
    assert_eq!(mcp_json["result"]["tools"].as_array().unwrap().len(), 14);

    // Verify audit entries were recorded in SQLite (P1-1)
    assert!(!svc.list_api_audit().unwrap().is_empty());

    // Verify VideoExtend/VideoEdit fail closed at enqueue time (P0-1)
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
        prompts: vec!["extend shot".into()],
        profile_ids: vec![p.id.clone()],
        distribute: "spread".into(),
        origin: None,
    });
    assert!(extend_res.is_err());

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
