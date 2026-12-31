use crate::keys::{bearer_key, hash_api_key, RateLimiter};
use crate::links::{has_link_query, LinkSigner, LinkVerifyError};
use crate::mcp::{handle_mcp, handle_mcp_sse};
use crate::oauth::{
    bearer_access, is_oauth_path, oauth_authorize_get, oauth_authorize_post, oauth_register,
    oauth_revoke, oauth_token, options_cors, well_known_auth_server, well_known_protected_resource,
    OAuthState,
};
use crate::openapi::open_api_document;
use crate::ops::{ApiKeyRecord, ApiOps, AuditEntry, Caller, TransportKind};
use crate::problem::ApiProblem;
use crate::rest::{
    cancel_job, edit_output, extend_output, get_characters, get_events, get_job, get_models,
    get_output_content, get_output_segments, get_status, get_voices, list_jobs, patch_character,
    post_character, post_job, post_output_layer, post_reference, upscale_output, wait_job,
    RequestCtx, RestState,
};
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::Router;
use flowdock_domain::{API_PORT_DEFAULT, API_RATE_PER_MIN, REMOTE_PORT_DEFAULT};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenerKind {
    Local,
    Remote,
}

#[derive(Debug, Clone)]
pub struct ApiServerConfig {
    pub api_port: u16,
    pub remote_port: u16,
    pub version: String,
    pub public_host: Option<String>,
}

impl Default for ApiServerConfig {
    fn default() -> Self {
        Self {
            api_port: API_PORT_DEFAULT,
            remote_port: REMOTE_PORT_DEFAULT,
            version: env!("CARGO_PKG_VERSION").to_string(),
            public_host: None,
        }
    }
}

#[derive(Clone)]
struct GuardState {
    via: ListenerKind,
    ops: Arc<dyn ApiOps>,
    signer: LinkSigner,
    limiter: Arc<RateLimiter>,
    now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    bound_port: Arc<RwLock<u16>>,
    public_host: Arc<RwLock<Option<String>>>,
    instance_id: String,
    version: String,
}

struct RunningListener {
    addr: SocketAddr,
    shutdown: oneshot::Sender<()>,
}

pub struct ApiController {
    ops: Arc<dyn ApiOps>,
    signer: LinkSigner,
    limiter: Arc<RateLimiter>,
    now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    instance_id: String,
    version: String,
    public_host: Arc<RwLock<Option<String>>>,
    local_port: Arc<RwLock<u16>>,
    remote_port: Arc<RwLock<u16>>,
    local_listener: Option<RunningListener>,
    remote_listener: Option<RunningListener>,
}

impl ApiController {
    pub fn new(ops: Arc<dyn ApiOps>, config: ApiServerConfig) -> Self {
        Self::with_clock(
            ops,
            config,
            LinkSigner::random(),
            Arc::new(|| chrono::Utc::now().timestamp_millis()),
        )
    }

    pub fn with_clock(
        ops: Arc<dyn ApiOps>,
        config: ApiServerConfig,
        signer: LinkSigner,
        now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Self {
        Self {
            ops,
            signer,
            limiter: Arc::new(RateLimiter::new(API_RATE_PER_MIN)),
            now_ms,
            instance_id: Uuid::new_v4().to_string(),
            version: config.version,
            public_host: Arc::new(RwLock::new(config.public_host)),
            local_port: Arc::new(RwLock::new(config.api_port)),
            remote_port: Arc::new(RwLock::new(config.remote_port)),
            local_listener: None,
            remote_listener: None,
        }
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    pub fn signer(&self) -> &LinkSigner {
        &self.signer
    }

    pub fn set_public_host(&self, host: Option<String>) {
        *self.public_host.write().unwrap() = host;
    }

    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_listener.as_ref().map(|l| l.addr)
    }

    pub fn remote_addr(&self) -> Option<SocketAddr> {
        self.remote_listener.as_ref().map(|l| l.addr)
    }

    pub fn router(&self, via: ListenerKind) -> Router {
        let rest_state = RestState {
            ops: Arc::clone(&self.ops),
            signer: self.signer.clone(),
            now_ms: Arc::clone(&self.now_ms),
        };
        let oauth_state = OAuthState::new(Arc::clone(&self.ops), Arc::clone(&self.now_ms));
        let bound_port = match via {
            ListenerKind::Local => Arc::clone(&self.local_port),
            ListenerKind::Remote => Arc::clone(&self.remote_port),
        };
        let guard_state = GuardState {
            via,
            ops: Arc::clone(&self.ops),
            signer: self.signer.clone(),
            limiter: Arc::clone(&self.limiter),
            now_ms: Arc::clone(&self.now_ms),
            bound_port,
            public_host: Arc::clone(&self.public_host),
            instance_id: self.instance_id.clone(),
            version: self.version.clone(),
        };

        let mut app = Router::new()
            .route("/v1/health", get(health_handler))
            .route("/v1/openapi.json", get(openapi_handler))
            .route("/v1/status", get(get_status))
            .route("/v1/events", get(get_events))
            .route("/v1/models", get(get_models))
            .route("/v1/voices", get(get_voices))
            .route("/v1/characters", get(get_characters).post(post_character))
            .route("/v1/characters/{id}", patch(patch_character))
            .route("/v1/references", post(post_reference))
            .route("/v1/jobs", post(post_job).get(list_jobs))
            .route("/v1/jobs/{id}", get(get_job))
            .route("/v1/jobs/{id}/wait", get(wait_job))
            .route("/v1/jobs/{id}/cancel", post(cancel_job))
            .route("/v1/outputs/{id}/extend", post(extend_output))
            .route("/v1/outputs/{id}/edit", post(edit_output))
            .route("/v1/outputs/{id}/upscale", post(upscale_output))
            .route("/v1/outputs/{id}/segments", get(get_output_segments))
            .route("/v1/outputs/{id}/layer", post(post_output_layer))
            .route("/v1/outputs/{id}/content", get(get_output_content).head(get_output_content))
            .route("/mcp", post(handle_mcp).get(handle_mcp_sse))
            .with_state(rest_state);

        if via == ListenerKind::Remote {
            let oauth_routes = Router::new()
                .route(
                    "/.well-known/oauth-protected-resource",
                    get(well_known_protected_resource).options(options_cors),
                )
                .route(
                    "/.well-known/oauth-protected-resource/mcp",
                    get(well_known_protected_resource).options(options_cors),
                )
                .route(
                    "/.well-known/oauth-authorization-server",
                    get(well_known_auth_server).options(options_cors),
                )
                .route(
                    "/.well-known/openid-configuration",
                    get(well_known_auth_server).options(options_cors),
                )
                .route("/oauth/register", post(oauth_register).options(options_cors))
                .route(
                    "/oauth/authorize",
                    get(oauth_authorize_get)
                        .post(oauth_authorize_post)
                        .options(options_cors),
                )
                .route("/oauth/token", post(oauth_token).options(options_cors))
                .route("/oauth/revoke", post(oauth_revoke).options(options_cors))
                .with_state(oauth_state);
            app = app.merge(oauth_routes);
        }

        app.layer(middleware::from_fn_with_state(guard_state, security_middleware))
    }

    pub async fn start_local(&mut self, port: u16) -> std::io::Result<SocketAddr> {
        self.stop_local().await;
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).await?;
        let addr = listener.local_addr()?;
        *self.local_port.write().unwrap() = addr.port();
        let router = self.router(ListenerKind::Local);
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = rx.await;
                })
                .await;
        });
        self.local_listener = Some(RunningListener { addr, shutdown: tx });
        Ok(addr)
    }

    pub async fn start_remote(
        &mut self,
        port: u16,
        public_host: Option<String>,
    ) -> std::io::Result<SocketAddr> {
        self.stop_remote().await;
        if let Some(h) = public_host {
            *self.public_host.write().unwrap() = Some(h);
        }
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).await?;
        let addr = listener.local_addr()?;
        *self.remote_port.write().unwrap() = addr.port();
        let router = self.router(ListenerKind::Remote);
        let (tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = rx.await;
                })
                .await;
        });
        self.remote_listener = Some(RunningListener { addr, shutdown: tx });
        Ok(addr)
    }

    pub async fn stop_local(&mut self) {
        if let Some(l) = self.local_listener.take() {
            let _ = l.shutdown.send(());
        }
    }

    pub async fn stop_remote(&mut self) {
        if let Some(l) = self.remote_listener.take() {
            let _ = l.shutdown.send(());
        }
    }

    pub async fn stop(&mut self) {
        self.stop_local().await;
        self.stop_remote().await;
    }
}

async fn health_handler(axum::Extension(health): axum::Extension<HealthMeta>) -> impl IntoResponse {
    axum::Json(json!({
        "ok": true,
        "version": health.version,
        "instance": health.instance_id,
    }))
}

async fn openapi_handler(axum::Extension(health): axum::Extension<HealthMeta>) -> impl IntoResponse {
    axum::Json(open_api_document(
        health.port,
        &health.version,
        health.remote_base.as_deref(),
    ))
}

#[derive(Clone)]
struct HealthMeta {
    version: String,
    instance_id: String,
    port: u16,
    remote_base: Option<String>,
}

fn check_host_header(
    via: ListenerKind,
    headers: &HeaderMap,
    bound_port: u16,
    public_host: Option<&str>,
) -> Result<(), ApiProblem> {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .ok_or_else(|| {
            ApiProblem::new(
                StatusCode::MISDIRECTED_REQUEST,
                "invalid_host",
                "Missing Host header",
                Some("A valid Host header is required.".into()),
            )
        })?;

    match via {
        ListenerKind::Local => {
            let expected = [
                format!("127.0.0.1:{bound_port}"),
                format!("localhost:{bound_port}"),
                format!("[::1]:{bound_port}"),
            ];
            let ok = expected.iter().any(|e| host.eq_ignore_ascii_case(e))
                || (bound_port == 80
                    && matches!(
                        host.to_ascii_lowercase().as_str(),
                        "127.0.0.1" | "localhost" | "[::1]"
                    ));
            if !ok {
                return Err(ApiProblem::new(
                    StatusCode::MISDIRECTED_REQUEST,
                    "invalid_host",
                    "Invalid Host header",
                    Some(format!(
                        "Host '{host}' is not allowed on loopback port {bound_port}."
                    )),
                ));
            }
        }
        ListenerKind::Remote => {
            let Some(expected) = public_host else {
                return Err(ApiProblem::new(
                    StatusCode::MISDIRECTED_REQUEST,
                    "invalid_host",
                    "Remote host not configured",
                    None,
                ));
            };
            let normalized = host.strip_suffix(":443").unwrap_or(host);
            if !normalized.eq_ignore_ascii_case(expected) {
                return Err(ApiProblem::new(
                    StatusCode::MISDIRECTED_REQUEST,
                    "invalid_host",
                    "Invalid Host header",
                    Some(format!("Host '{host}' does not match '{expected}'.")),
                ));
            }
        }
    }
    Ok(())
}

fn check_origin_absent(headers: &HeaderMap) -> Result<(), ApiProblem> {
    if headers.contains_key(header::ORIGIN) {
        return Err(ApiProblem::forbidden(
            "origin_forbidden",
            "Browser Origin header is not allowed",
            "API requests with an Origin header are rejected.",
        ));
    }
    Ok(())
}

async fn authenticate_request(
    st: &GuardState,
    headers: &HeaderMap,
    base_url: &str,
) -> Result<Caller, ApiProblem> {
    let raw_auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());

    if st.via == ListenerKind::Remote
        && let Some(access_tok) = bearer_access(raw_auth)
    {
        let access_hash = hex::encode(Sha256::digest(access_tok.as_bytes()));
        let now = (st.now_ms)();
        let grant = st
            .ops
            .lookup_oauth_grant_by_access_hash(&access_hash)
            .await?
            .filter(|g| g.revoked_at.is_none() && g.access_expires > now)
            .ok_or_else(|| ApiProblem::unauthorized("OAuth access token is invalid or expired."))?;
        let key = st
            .ops
            .lookup_key_by_id(&grant.key_id)
            .await?
            .filter(|k| k.revoked_at.is_none() && k.remote)
            .ok_or_else(|| ApiProblem::unauthorized("Backing API key is revoked or not remote."))?;
        st.ops.touch_key(&key.id, now).await;
        st.ops.touch_oauth_grant(&grant.id, now).await;
        let scopes = grant
            .scopes
            .into_iter()
            .filter(|s| key.scopes.contains(s))
            .collect();
        return Ok(Caller {
            key_id: key.id.clone(),
            owner: format!("key:{}", key.id),
            name: key.name,
            scopes,
            daily_cap: key.daily_cap,
            transport: TransportKind::Rest,
            remote: true,
            grant_id: Some(grant.id),
        });
    }

    let key = bearer_key(raw_auth).ok_or_else(|| {
        let mut p = ApiProblem::unauthorized("Send Authorization: Bearer fsk_...");
        if st.via == ListenerKind::Remote {
            let hdr = format!(
                "Bearer realm=\"flowdock\", resource_metadata=\"{base_url}/.well-known/oauth-protected-resource/mcp\""
            );
            if let Ok(v) = HeaderValue::from_str(&hdr) {
                p = p.with_header(header::WWW_AUTHENTICATE, v);
            }
        }
        p
    })?;

    let rec = st
        .ops
        .lookup_key_by_hash(&hash_api_key(key))
        .await?
        .filter(|k| k.revoked_at.is_none())
        .ok_or_else(|| ApiProblem::unauthorized("API key is invalid or revoked."))?;

    if st.via == ListenerKind::Remote && !rec.remote {
        return Err(ApiProblem::forbidden(
            "remote_not_allowed",
            "API key is local-only",
            "Enable remote use on this API key to call over the remote ingress.",
        ));
    }
    let now = (st.now_ms)();
    st.ops.touch_key(&rec.id, now).await;
    Ok(caller_from_record(rec, st.via == ListenerKind::Remote, TransportKind::Rest))
}

fn caller_from_record(rec: ApiKeyRecord, remote: bool, transport: TransportKind) -> Caller {
    Caller {
        owner: format!("key:{}", rec.id),
        key_id: rec.id,
        name: rec.name,
        scopes: rec.scopes,
        daily_cap: rec.daily_cap,
        transport,
        remote,
        grant_id: None,
    }
}

fn extract_output_id_from_content_path(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/v1/outputs/")?;
    let id = rest.strip_suffix("/content")?;
    if Uuid::parse_str(id).is_ok() {
        Some(id)
    } else {
        None
    }
}

async fn security_middleware(
    State(st): State<GuardState>,
    mut req: Request<Body>,
    next: Next,
) -> Response {
    let started = std::time::Instant::now();
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let port = *st.bound_port.read().unwrap();
    let pub_host = st.public_host.read().unwrap().clone();

    if let Err(prob) = check_host_header(st.via, req.headers(), port, pub_host.as_deref()) {
        return prob.into_response();
    }

    let base_url = match st.via {
        ListenerKind::Local => format!("http://127.0.0.1:{port}"),
        ListenerKind::Remote => format!("https://{}", pub_host.as_deref().unwrap_or("localhost")),
    };

    if st.via == ListenerKind::Remote && is_oauth_path(&path) {
        let now = (st.now_ms)();
        if let Err(retry_after) = st.limiter.take("oauth:remote", now) {
            return ApiProblem::rate_limited(
                format!("OAuth rate limit exceeded; retry after {retry_after}s."),
                retry_after,
            )
            .into_response();
        }
        req.extensions_mut().insert(base_url);
        return next.run(req).await;
    }

    if let Err(prob) = check_origin_absent(req.headers()) {
        return prob.into_response();
    }

    if path == "/v1/health" || path == "/v1/openapi.json" {
        req.extensions_mut().insert(HealthMeta {
            version: st.version.clone(),
            instance_id: st.instance_id.clone(),
            port,
            remote_base: if st.via == ListenerKind::Remote {
                Some(base_url)
            } else {
                None
            },
        });
        return next.run(req).await;
    }

    let query_map: HashMap<String, String> = req
        .uri()
        .query()
        .map(|q| url::form_urlencoded::parse(q.as_bytes()).into_owned().collect())
        .unwrap_or_default();

    let caller = if let Some(output_id) = extract_output_id_from_content_path(&path)
        && (method == Method::GET || method == Method::HEAD)
        && has_link_query(&query_map)
    {
        let now = (st.now_ms)();
        let key_id = match st.signer.verify(output_id, &query_map, now) {
            Ok(id) => id,
            Err(LinkVerifyError::Expired) => {
                return ApiProblem::unauthorized("Signed download link has expired.")
                    .into_response();
            }
            Err(LinkVerifyError::Bad) => {
                if let Err(retry_after) = st.limiter.take("auth:unauth", now) {
                    return ApiProblem::rate_limited(
                        format!("Too many failed auth attempts; retry after {retry_after}s."),
                        retry_after,
                    )
                    .into_response();
                }
                return ApiProblem::unauthorized("Invalid signed download link.").into_response();
            }
        };
        let rec = match st.ops.lookup_key_by_id(&key_id).await {
            Ok(Some(r))
                if r.revoked_at.is_none()
                    && (st.via != ListenerKind::Remote || r.remote) =>
            {
                r
            }
            Ok(_) => {
                return ApiProblem::unauthorized(
                    "Key for signed link is revoked or not allowed remotely.",
                )
                .into_response();
            }
            Err(p) => return p.into_response(),
        };
        caller_from_record(rec, st.via == ListenerKind::Remote, TransportKind::Rest)
    } else {
        let mut c = match authenticate_request(&st, req.headers(), &base_url).await {
            Ok(c) => c,
            Err(p) => {
                let now = (st.now_ms)();
                if let Err(retry_after) = st.limiter.take("auth:unauth", now) {
                    return ApiProblem::rate_limited(
                        format!("Too many failed auth attempts; retry after {retry_after}s."),
                        retry_after,
                    )
                    .into_response();
                }
                return p.into_response();
            }
        };
        if path == "/mcp" {
            c.transport = TransportKind::Mcp;
        }
        c
    };

    let now = (st.now_ms)();
    if let Err(retry_after) = st.limiter.take(&caller.key_id, now) {
        return ApiProblem::rate_limited(
            format!("Rate limit is {API_RATE_PER_MIN} requests/minute; retry after {retry_after}s."),
            retry_after,
        )
        .into_response();
    }

    let audit_key_id = caller.key_id.clone();
    let audit_transport = match caller.transport {
        TransportKind::Rest => "rest",
        TransportKind::Mcp => "mcp",
    };
    let audit_method = method.to_string();
    let audit_remote = st.via == ListenerKind::Remote;
    req.extensions_mut().insert(RequestCtx { caller, base_url });
    let resp = next.run(req).await;
    st.ops
        .record_audit(AuditEntry {
            ts: now,
            key_id: Some(audit_key_id),
            transport: audit_transport,
            method: audit_method,
            route: path,
            status: resp.status().as_u16(),
            ms: started.elapsed().as_millis() as u64,
            remote: audit_remote,
        })
        .await;
    resp
}
