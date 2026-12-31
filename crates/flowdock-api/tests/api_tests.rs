use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use flowdock_api::keys::{hash_api_key, key_visible_prefix, new_api_key};
use flowdock_api::links::LinkSigner;
use flowdock_api::ops::{
    ApiKeyRecord, ApiOps, Caller, CharacterCreateInput, CharacterUpdateInput, CreatedResult,
    FollowUpAction, JobCreateInput, OAuthClientRecord, OAuthGrantRecord, OutputFileInfo,
    WaitJobResult, WaitResultKind,
};
use flowdock_api::problem::ApiProblem;
use flowdock_api::tunnel::{child_env, tunnel_binary_for, verify_binary_checksum};
use flowdock_api::{ApiController, ApiServerConfig};
use flowdock_domain::{ApiScope, API_RATE_PER_MIN, MCP_TOOL_NAMES};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::TcpStream;
use uuid::Uuid;

struct MockOps {
    keys: Mutex<HashMap<String, ApiKeyRecord>>,
    jobs: Mutex<HashMap<String, Value>>,
    idem_jobs: Mutex<HashMap<String, String>>,
    clients: Mutex<HashMap<String, OAuthClientRecord>>,
    grants: Mutex<HashMap<String, OAuthGrantRecord>>,
    output_id: String,
    output_path: PathBuf,
    private_dir: PathBuf,
    upload_dir: PathBuf,
}

impl MockOps {
    fn new(base_dir: &Path) -> Self {
        let private_dir = base_dir.join("private");
        let upload_dir = base_dir.join("uploads");
        std::fs::create_dir_all(&private_dir).unwrap();
        std::fs::create_dir_all(&upload_dir).unwrap();
        let output_id = Uuid::new_v4().to_string();
        let output_path = base_dir.join("output.mp4");
        std::fs::write(&output_path, b"0123456789ABCDEF").unwrap();
        Self {
            keys: Mutex::new(HashMap::new()),
            jobs: Mutex::new(HashMap::new()),
            idem_jobs: Mutex::new(HashMap::new()),
            clients: Mutex::new(HashMap::new()),
            grants: Mutex::new(HashMap::new()),
            output_id,
            output_path,
            private_dir,
            upload_dir,
        }
    }

    fn insert_key(&self, scopes: Vec<ApiScope>, remote: bool) -> (String, String) {
        let raw = new_api_key();
        let id = Uuid::new_v4().to_string();
        let rec = ApiKeyRecord {
            id: id.clone(),
            name: "test-key".into(),
            prefix: key_visible_prefix(&raw),
            sha256: hash_api_key(&raw),
            scopes,
            daily_cap: 100,
            created_at: 1000,
            last_used_at: None,
            revoked_at: None,
            remote,
        };
        self.keys.lock().unwrap().insert(id.clone(), rec);
        (id, raw)
    }
}

#[async_trait]
impl ApiOps for MockOps {
    async fn status(&self) -> Result<Value, ApiProblem> {
        Ok(json!({ "readyProfiles": 1, "queueDepth": 0 }))
    }

    async fn models(&self) -> Result<Value, ApiProblem> {
        Ok(json!({ "models": ["nano-banana-2.1", "veo-3.1-fast"] }))
    }

    async fn voices(&self) -> Result<Value, ApiProblem> {
        Ok(json!({ "voices": [] }))
    }

    async fn characters(&self) -> Result<Value, ApiProblem> {
        Ok(json!({ "characters": [] }))
    }

    async fn create_character(
        &self,
        _caller: &Caller,
        input: CharacterCreateInput,
    ) -> Result<Value, ApiProblem> {
        Ok(json!({ "id": "char-1", "name": input.name }))
    }

    async fn update_character(
        &self,
        _caller: &Caller,
        id: &str,
        _input: CharacterUpdateInput,
    ) -> Result<Value, ApiProblem> {
        Ok(json!({ "id": id }))
    }

    async fn upload_image(
        &self,
        _caller: &Caller,
        name: &str,
        data: Vec<u8>,
    ) -> Result<Value, ApiProblem> {
        Ok(json!({ "ref": format!("img:{}", name), "bytes": data.len() }))
    }

    async fn upload_video(
        &self,
        _caller: &Caller,
        name: &str,
        staged_path: &Path,
    ) -> Result<Value, ApiProblem> {
        let bytes = std::fs::metadata(staged_path).map(|m| m.len()).unwrap_or(0);
        Ok(json!({ "ref": format!("vid:{}", name), "bytes": bytes }))
    }

    async fn create_job(
        &self,
        caller: &Caller,
        input: JobCreateInput,
        idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem> {
        let k = format!("{}:{}", caller.key_id, idempotency_key);
        let mut idem = self.idem_jobs.lock().unwrap();
        if let Some(existing_id) = idem.get(&k) {
            let job = self.jobs.lock().unwrap().get(existing_id).unwrap().clone();
            return Ok(CreatedResult {
                value: job,
                created: false,
            });
        }
        let id = Uuid::new_v4().to_string();
        let job = json!({
            "id": id,
            "status": "done",
            "prompt": input.prompt,
            "outputs": [{
                "id": self.output_id,
                "contentUrl": format!("/v1/outputs/{}/content", self.output_id)
            }]
        });
        idem.insert(k, id.clone());
        self.jobs.lock().unwrap().insert(id, job.clone());
        Ok(CreatedResult {
            value: job,
            created: true,
        })
    }

    async fn get_job(&self, _caller: &Caller, id: &str) -> Result<Value, ApiProblem> {
        self.jobs
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| ApiProblem::not_found("Job not found"))
    }

    async fn wait_job(
        &self,
        caller: &Caller,
        id: &str,
        _timeout_sec: u64,
    ) -> Result<WaitJobResult, ApiProblem> {
        let job = self.get_job(caller, id).await?;
        Ok(WaitJobResult {
            job,
            result: WaitResultKind::Final,
        })
    }

    async fn list_jobs(
        &self,
        _caller: &Caller,
        _limit: Option<usize>,
        _cursor: Option<&str>,
    ) -> Result<Value, ApiProblem> {
        let jobs: Vec<Value> = self.jobs.lock().unwrap().values().cloned().collect();
        Ok(json!({ "jobs": jobs, "nextCursor": null }))
    }

    async fn cancel_job(&self, caller: &Caller, id: &str) -> Result<Value, ApiProblem> {
        self.get_job(caller, id).await
    }

    async fn follow_up(
        &self,
        _caller: &Caller,
        output_id: &str,
        _action: FollowUpAction,
        prompt: &str,
        _idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem> {
        Ok(CreatedResult {
            value: json!({ "id": Uuid::new_v4().to_string(), "sourceOutputId": output_id, "prompt": prompt }),
            created: true,
        })
    }

    async fn upscale(
        &self,
        _caller: &Caller,
        output_id: &str,
        _idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem> {
        Ok(CreatedResult {
            value: json!({ "id": Uuid::new_v4().to_string(), "sourceOutputId": output_id }),
            created: true,
        })
    }

    async fn output_file(
        &self,
        _caller: &Caller,
        output_id: &str,
    ) -> Result<OutputFileInfo, ApiProblem> {
        if output_id != self.output_id {
            return Err(ApiProblem::not_found("Output not found"));
        }
        Ok(OutputFileInfo {
            path: self.output_path.clone(),
            mime: "video/mp4".into(),
            bytes: 16,
            name: "output.mp4".into(),
        })
    }

    fn agent_guide(&self, remote_url: Option<&str>) -> String {
        format!("# FlowDock Guide\nremote={:?}", remote_url)
    }

    async fn lookup_key_by_hash(&self, sha256_hex: &str) -> Result<Option<ApiKeyRecord>, ApiProblem> {
        Ok(self
            .keys
            .lock()
            .unwrap()
            .values()
            .find(|k| k.sha256 == sha256_hex)
            .cloned())
    }

    async fn lookup_key_by_id(&self, key_id: &str) -> Result<Option<ApiKeyRecord>, ApiProblem> {
        Ok(self.keys.lock().unwrap().get(key_id).cloned())
    }

    async fn lookup_oauth_client(
        &self,
        client_id: &str,
    ) -> Result<Option<OAuthClientRecord>, ApiProblem> {
        Ok(self.clients.lock().unwrap().get(client_id).cloned())
    }

    async fn register_oauth_client(&self, client: OAuthClientRecord) -> Result<(), ApiProblem> {
        self.clients
            .lock()
            .unwrap()
            .insert(client.id.clone(), client);
        Ok(())
    }

    async fn lookup_oauth_grant_by_access_hash(
        &self,
        access_sha256: &str,
    ) -> Result<Option<OAuthGrantRecord>, ApiProblem> {
        Ok(self
            .grants
            .lock()
            .unwrap()
            .values()
            .find(|g| g.access_hash == access_sha256)
            .cloned())
    }

    async fn lookup_oauth_grant_by_refresh_hash(
        &self,
        refresh_sha256: &str,
    ) -> Result<Option<OAuthGrantRecord>, ApiProblem> {
        Ok(self
            .grants
            .lock()
            .unwrap()
            .values()
            .find(|g| g.refresh_hash == refresh_sha256)
            .cloned())
    }

    async fn create_oauth_grant(&self, grant: OAuthGrantRecord) -> Result<(), ApiProblem> {
        self.grants.lock().unwrap().insert(grant.id.clone(), grant);
        Ok(())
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
        let mut grants = self.grants.lock().unwrap();
        let g = grants
            .get_mut(grant_id)
            .ok_or_else(|| ApiProblem::not_found("Grant not found"))?;
        g.access_hash = new_access_hash.to_string();
        g.access_expires = new_access_expires;
        g.refresh_hash = new_refresh_hash.to_string();
        g.refresh_expires = new_refresh_expires;
        g.prev_refresh_hash = prev_refresh_hash.map(String::from);
        g.last_used_at = Some(now_ms);
        Ok(())
    }

    async fn revoke_oauth_grant(&self, grant_id: &str, now_ms: i64) -> Result<(), ApiProblem> {
        if let Some(g) = self.grants.lock().unwrap().get_mut(grant_id) {
            g.revoked_at = Some(now_ms);
        }
        Ok(())
    }

    fn private_dirs(&self) -> Vec<PathBuf> {
        vec![self.private_dir.clone()]
    }

    fn upload_dir(&self) -> PathBuf {
        self.upload_dir.clone()
    }
}

async fn send_req(addr: SocketAddr, req: Request<Body>) -> hyper::Response<hyper::body::Incoming> {
    let stream = TcpStream::connect(addr).await.unwrap();
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await.unwrap();
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let (parts, body) = req.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    let hyper_req = hyper::Request::from_parts(parts, Full::new(bytes));
    sender.send_request(hyper_req).await.unwrap()
}

async fn body_json(resp: hyper::Response<hyper::body::Incoming>) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn temp_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("flowdock-api-test-{name}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[tokio::test]
async fn test_security_origin_host_auth_scopes_and_rate_limit() {
    let dir = temp_dir("sec");
    let ops = Arc::new(MockOps::new(&dir));
    let (_kid_read, key_read) = ops.insert_key(vec![ApiScope::Read], false);
    let (_kid_gen, key_gen) = ops.insert_key(vec![ApiScope::Read, ApiScope::Generate], true);
    let clock = Arc::new(AtomicI64::new(1_700_000_000_000));
    let c2 = Arc::clone(&clock);
    let mut ctrl = ApiController::with_clock(
        ops.clone(),
        ApiServerConfig {
            api_port: 0,
            remote_port: 0,
            version: "0.1.0".into(),
            public_host: Some("api.example.com".into()),
        },
        LinkSigner::random(),
        Arc::new(move || c2.load(Ordering::Relaxed)),
    );

    let local = ctrl.start_local(0).await.unwrap();
    let local_host = format!("127.0.0.1:{}", local.port());

    // 1. Origin header rejected (403 application/problem+json)
    let resp = send_req(
        local,
        Request::builder()
            .uri("/v1/health")
            .header(header::HOST, &local_host)
            .header(header::ORIGIN, "https://evil.example")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/problem+json"
    );

    // 2. Strict Host check (421 Misdirected Request)
    let resp = send_req(
        local,
        Request::builder()
            .uri("/v1/health")
            .header(header::HOST, format!("evil.com:{}", local.port()))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::MISDIRECTED_REQUEST);

    // 3. Missing / invalid Bearer key -> 401
    let resp = send_req(
        local,
        Request::builder()
            .uri("/v1/status")
            .header(header::HOST, &local_host)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 4. Scope check: Read-only key cannot POST /v1/jobs -> 403
    let resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/v1/jobs")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key_read}"))
            .header("idempotency-key", "req-1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 5. Local-only key rejected on remote listener -> 403
    let remote = ctrl.start_remote(0, Some("api.example.com".into())).await.unwrap();
    let resp = send_req(
        remote,
        Request::builder()
            .uri("/v1/status")
            .header(header::HOST, "api.example.com")
            .header(header::AUTHORIZATION, format!("Bearer {key_read}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 6. Rate limiting: 60 req/min allowed, 61st returns 429 + Retry-After
    for _ in 0..API_RATE_PER_MIN {
        let resp = send_req(
            local,
            Request::builder()
                .uri("/v1/status")
                .header(header::HOST, &local_host)
                .header(header::AUTHORIZATION, format!("Bearer {key_gen}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(resp.status(), StatusCode::OK);
    }
    let resp = send_req(
        local,
        Request::builder()
            .uri("/v1/status")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key_gen}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(resp.headers().contains_key(header::RETRY_AFTER));

    ctrl.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_rest_routes_idempotency_range_and_signed_links() {
    let dir = temp_dir("rest");
    let ops = Arc::new(MockOps::new(&dir));
    let (_kid, key) = ops.insert_key(vec![ApiScope::Read, ApiScope::Generate, ApiScope::Characters], true);
    let clock = Arc::new(AtomicI64::new(1_700_000_000_000));
    let c2 = Arc::clone(&clock);
    let mut ctrl = ApiController::with_clock(
        ops.clone(),
        ApiServerConfig {
            api_port: 0,
            remote_port: 0,
            version: "0.1.0".into(),
            public_host: None,
        },
        LinkSigner::random(),
        Arc::new(move || c2.load(Ordering::Relaxed)),
    );
    let local = ctrl.start_local(0).await.unwrap();
    let local_host = format!("127.0.0.1:{}", local.port());

    // OpenAPI
    let resp = send_req(
        local,
        Request::builder()
            .uri("/v1/openapi.json")
            .header(header::HOST, &local_host)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let doc = body_json(resp).await;
    assert_eq!(doc["openapi"], "3.1.0");

    // Video upload without X-Rights-Confirmed -> 422
    let resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/v1/references")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "video/mp4")
            .body(Body::from(vec![0u8; 16]))
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Video upload with X-Rights-Confirmed: true -> 201
    let resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/v1/references")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "video/mp4")
            .header("x-rights-confirmed", "true")
            .body(Body::from(vec![0u8; 16]))
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CREATED);

    // POST /v1/jobs -> 201, then replay with same Idempotency-Key -> 200 + idempotent-replayed
    let job_body = serde_json::to_string(&json!({
        "mode": "image",
        "prompt": "a sunset",
        "model": "nano-banana-2.1",
        "aspect": "16:9",
        "count": 1
    }))
    .unwrap();
    let resp1 = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/v1/jobs")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header("idempotency-key", "idem-123")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(job_body.clone()))
            .unwrap(),
    )
    .await;
    assert_eq!(resp1.status(), StatusCode::CREATED);
    let j1 = body_json(resp1).await;
    let download_url = j1["outputs"][0]["downloadUrl"].as_str().unwrap().to_string();

    let resp2 = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/v1/jobs")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header("idempotency-key", "idem-123")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(job_body))
            .unwrap(),
    )
    .await;
    assert_eq!(resp2.status(), StatusCode::OK);
    assert_eq!(resp2.headers().get("idempotent-replayed").unwrap(), "true");

    // Signed download URL works without Authorization header + supports Range!
    let parsed = url::Url::parse(&download_url).unwrap();
    let pq = format!("{}?{}", parsed.path(), parsed.query().unwrap());
    let resp = send_req(
        local,
        Request::builder()
            .uri(&pq)
            .header(header::HOST, &local_host)
            .header(header::RANGE, "bytes=0-3")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(resp.headers().get(header::CONTENT_RANGE).unwrap(), "bytes 0-3/16");
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&bytes[..], b"0123");

    // Tampered signature -> 401
    let bad_pq = format!("{}bad", &pq[..pq.len() - 3]);
    let resp = send_req(
        local,
        Request::builder()
            .uri(&bad_pq)
            .header(header::HOST, &local_host)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    ctrl.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_mcp_initialize_tools_list_18_and_calls() {
    let dir = temp_dir("mcp");
    let ops = Arc::new(MockOps::new(&dir));
    let (_kid, key) = ops.insert_key(vec![ApiScope::Read, ApiScope::Generate], true);
    let mut ctrl = ApiController::new(
        ops.clone(),
        ApiServerConfig {
            api_port: 0,
            remote_port: 0,
            version: "0.1.0".into(),
            public_host: Some("api.example.com".into()),
        },
    );
    let local = ctrl.start_local(0).await.unwrap();
    let local_host = format!("127.0.0.1:{}", local.port());

    // initialize
    let resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let init = body_json(resp).await;
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["capabilities"]["resources"]["subscribe"], true);
    assert!(init["result"]["capabilities"]["logging"].is_object());

    // tools/list -> 18 tools
    let resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    let list = body_json(resp).await;
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), MCP_TOOL_NAMES.len());
    assert_eq!(tools.len(), 18);

    // resources/list & resources/templates/list & resources/subscribe
    let resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"jsonrpc":"2.0","id":20,"method":"resources/list"}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    let rlist = body_json(resp).await;
    assert_eq!(rlist["result"]["resources"].as_array().unwrap().len(), 3);

    let resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"jsonrpc":"2.0","id":21,"method":"resources/templates/list"}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    let tlist = body_json(resp).await;
    assert_eq!(
        tlist["result"]["resourceTemplates"][0]["uriTemplate"],
        "flowdock://jobs/{id}"
    );

    let resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"jsonrpc":"2.0","id":22,"method":"resources/subscribe","params":{"uri":"flowdock://queue"}}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let sub_res = body_json(resp).await;
    assert!(sub_res["error"].is_null());

    // Streamable HTTP SSE progress on flow_wait_job when Accept: text/event-stream + _meta.progressToken
    let create_resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "jsonrpc":"2.0","id":23,"method":"tools/call",
                    "params":{"name":"flow_generate","arguments":{"mode":"image","prompt":"sse test","model":"nano-banana-3","aspect":"16:9","request_id":"sse-job-1"}}
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    let created_job = body_json(create_resp).await;
    let job_id = created_job["result"]["structuredContent"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    let sse_resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .body(Body::from(
                json!({
                    "jsonrpc":"2.0","id":24,"method":"tools/call",
                    "params":{
                        "name":"flow_wait_job",
                        "arguments":{"job_id": job_id, "timeout_sec": 5},
                        "_meta":{"progressToken":"tok-99"}
                    }
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(sse_resp.status(), StatusCode::OK);
    assert!(sse_resp
        .headers()
        .get(header::CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    let sse_text = String::from_utf8(
        sse_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(sse_text.contains("\"method\":\"notifications/progress\""));
    assert!(sse_text.contains("\"progressToken\":\"tok-99\""));
    assert!(sse_text.contains("\"id\":24"));

    // tools/call flow_status
    let resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"flow_status","arguments":{}}}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    let status_res = body_json(resp).await;
    assert_eq!(status_res["result"]["structuredContent"]["readyProfiles"], 1);

    // tools/call flow_upload_reference inside private dir -> isError: true (forbidden_path)
    let secret_file = ops.private_dir.join("secret.png");
    std::fs::write(&secret_file, b"\x89PNG\r\n\x1a\n").unwrap();
    let resp = send_req(
        local,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, &local_host)
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "jsonrpc":"2.0","id":4,"method":"tools/call",
                    "params":{"name":"flow_upload_reference","arguments":{"file_path": secret_file.to_str().unwrap()}}
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    let priv_res = body_json(resp).await;
    assert_eq!(priv_res["result"]["isError"], true);
    assert_eq!(priv_res["result"]["structuredContent"]["code"], "forbidden_path");

    // remote call with file_path -> isError: true (remote_file_path)
    let remote = ctrl.start_remote(0, Some("api.example.com".into())).await.unwrap();
    let resp = send_req(
        remote,
        Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::HOST, "api.example.com")
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "jsonrpc":"2.0","id":5,"method":"tools/call",
                    "params":{"name":"flow_upload_reference","arguments":{"file_path": "/tmp/any.png"}}
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    let rmt_res = body_json(resp).await;
    assert_eq!(rmt_res["result"]["isError"], true);
    assert_eq!(rmt_res["result"]["structuredContent"]["code"], "remote_file_path");

    ctrl.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_oauth_pkce_flow_and_tunnel_helpers() {
    let dir = temp_dir("oauth");
    let ops = Arc::new(MockOps::new(&dir));
    let (_kid, key) = ops.insert_key(vec![ApiScope::Read], true);
    let mut ctrl = ApiController::new(
        ops.clone(),
        ApiServerConfig {
            api_port: 0,
            remote_port: 0,
            version: "0.1.0".into(),
            public_host: Some("api.example.com".into()),
        },
    );
    let remote = ctrl.start_remote(0, Some("api.example.com".into())).await.unwrap();

    // 1. Metadata
    let resp = send_req(
        remote,
        Request::builder()
            .uri("/.well-known/oauth-authorization-server")
            .header(header::HOST, "api.example.com")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let meta = body_json(resp).await;
    assert_eq!(meta["issuer"], "https://api.example.com");

    // 2. Register
    let resp = send_req(
        remote,
        Request::builder()
            .method(Method::POST)
            .uri("/oauth/register")
            .header(header::HOST, "api.example.com")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"client_name":"TestAgent","redirect_uris":["http://127.0.0.1:9999/cb"]}).to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::CREATED);
    let reg = body_json(resp).await;
    let client_id = reg["client_id"].as_str().unwrap().to_string();

    // 3. Authorize GET -> consent_id, then POST with fsk_ key -> 302 with code
    let verifier = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let resp = send_req(
        remote,
        Request::builder()
            .uri(&format!(
                "/oauth/authorize?client_id={client_id}&redirect_uri=http%3A%2F%2F127.0.0.1%3A9999%2Fcb&response_type=code&code_challenge={challenge}&code_challenge_method=S256&scope=read"
            ))
            .header(header::HOST, "api.example.com")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let html_bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let html = String::from_utf8_lossy(&html_bytes);
    let marker = "name=\"consent_id\" value=\"";
    let start = html.find(marker).unwrap() + marker.len();
    let consent_id = &html[start..start + 36];

    let form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("consent_id", consent_id)
        .append_pair("api_key", &key)
        .finish();
    let resp = send_req(
        remote,
        Request::builder()
            .method(Method::POST)
            .uri("/oauth/authorize")
            .header(header::HOST, "api.example.com")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form))
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::FOUND);
    let loc = resp.headers().get(header::LOCATION).unwrap().to_str().unwrap();
    let loc_url = url::Url::parse(loc).unwrap();
    let code = loc_url
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();

    // 4. Token exchange
    let tok_form = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", &code)
        .append_pair("code_verifier", verifier)
        .append_pair("redirect_uri", "http://127.0.0.1:9999/cb")
        .append_pair("client_id", &client_id)
        .finish();
    let resp = send_req(
        remote,
        Request::builder()
            .method(Method::POST)
            .uri("/oauth/token")
            .header(header::HOST, "api.example.com")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(tok_form))
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let tok_json = body_json(resp).await;
    let access_token = tok_json["access_token"].as_str().unwrap().to_string();

    // 5. Call /v1/status using OAuth fso_... access token
    let resp = send_req(
        remote,
        Request::builder()
            .uri("/v1/status")
            .header(header::HOST, "api.example.com")
            .header(header::AUTHORIZATION, format!("Bearer {access_token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);

    // 6. Tunnel helpers: macOS binary lookup, allowlisted env, SHA-256 verification
    assert!(tunnel_binary_for("macos", "arm64").is_some());
    assert!(tunnel_binary_for("macos", "x86_64").is_some());
    let env = child_env(Some("secret-tunnel-token"));
    assert_eq!(env.get("TUNNEL_TOKEN").unwrap(), "secret-tunnel-token");
    assert!(!env.contains_key("HTTP_PROXY"));

    let dummy_bin = dir.join("cloudflared");
    std::fs::write(&dummy_bin, b"dummy-binary").unwrap();
    let expected = hex::encode(Sha256::digest(b"dummy-binary"));
    assert!(verify_binary_checksum(&dummy_bin, &expected).await.is_ok());
    assert!(verify_binary_checksum(&dummy_bin, "0000").await.is_err());
    assert!(verify_binary_checksum(&dummy_bin, &"0".repeat(64)).await.is_err());

    ctrl.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_oauth_authorize_xss_escaping_and_security_headers() {
    let dir = std::env::temp_dir().join(format!("flowdock-xss-test-{}", Uuid::new_v4()));
    let ops = Arc::new(MockOps::new(&dir));
    let mut ctrl = ApiController::new(
        ops,
        ApiServerConfig {
            api_port: 0,
            remote_port: 0,
            version: "0.1.0-test".into(),
            public_host: Some("api.example.com".into()),
        },
    );
    let remote = ctrl.start_remote(0, Some("api.example.com".into())).await.unwrap();
    let reg_resp = send_req(
        remote,
        Request::builder()
            .method(Method::POST)
            .uri("/oauth/register")
            .header(header::HOST, "api.example.com")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({
                    "client_name": "<script>alert(1)</script>Evil",
                    "redirect_uris": ["http://127.0.0.1:9999/cb"]
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(reg_resp.status(), StatusCode::CREATED);
    let client_id = body_json(reg_resp).await["client_id"]
        .as_str()
        .unwrap()
        .to_string();

    let verifier = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let resp = send_req(
        remote,
        Request::builder()
            .uri(&format!(
                "/oauth/authorize?client_id={client_id}&redirect_uri=http%3A%2F%2F127.0.0.1%3A9999%2Fcb&response_type=code&code_challenge={challenge}&code_challenge_method=S256"
            ))
            .header(header::HOST, "api.example.com")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers().contains_key("content-security-policy"));
    assert_eq!(
        resp.headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    let body = String::from_utf8(resp.into_body().collect().await.unwrap().to_bytes().to_vec())
        .unwrap();
    assert!(!body.contains("<script>"));
    assert!(body.contains("&lt;script&gt;alert(1)&lt;/script&gt;Evil"));

    ctrl.stop().await;
    let _ = std::fs::remove_dir_all(&dir);
}
