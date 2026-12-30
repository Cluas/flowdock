use crate::keys::{bearer_key, hash_api_key};
use crate::ops::{ApiOps, OAuthClientRecord, OAuthGrantRecord};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use bytes::Bytes;
use flowdock_domain::ApiScope;
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use url::Url;
use uuid::Uuid;

pub const ACCESS_PREFIX: &str = "fso_";
pub const REFRESH_PREFIX: &str = "fsr_";
pub const OAUTH_ACCESS_TTL_SEC: i64 = 3600;
pub const OAUTH_REFRESH_TTL_SEC: i64 = 30 * 24 * 3600;
pub const OAUTH_CODE_TTL_SEC: i64 = 300;
pub const OAUTH_CONSENT_TTL_SEC: i64 = 600;
pub const OAUTH_REFRESH_GRACE_SEC: i64 = 30;

fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

fn random_token(prefix: &str) -> String {
    let mut buf = [0u8; 32];
    rand::rng().fill_bytes(&mut buf);
    format!("{prefix}{}", URL_SAFE_NO_PAD.encode(buf))
}

pub fn pkce_s256(verifier: &str) -> Option<String> {
    if !(43..=128).contains(&verifier.len())
        || !verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-'))
    {
        return None;
    }
    Some(URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())))
}

pub fn bearer_access(header: Option<&str>) -> Option<&str> {
    let h = header?.trim();
    let (scheme, tok) = h.split_once(char::is_whitespace)?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let tok = tok.trim();
    if tok.starts_with(ACCESS_PREFIX) && tok.len() == ACCESS_PREFIX.len() + 43 {
        Some(tok)
    } else {
        None
    }
}

pub fn is_oauth_path(path: &str) -> bool {
    let p = path.trim_end_matches('/');
    matches!(
        p,
        "/.well-known/oauth-protected-resource"
            | "/.well-known/oauth-protected-resource/mcp"
            | "/.well-known/oauth-authorization-server"
            | "/.well-known/openid-configuration"
            | "/oauth/register"
            | "/oauth/authorize"
            | "/oauth/token"
            | "/oauth/revoke"
    )
}

pub fn protected_resource_metadata(base: &str) -> Value {
    let base = base.trim_end_matches('/');
    json!({
        "resource": format!("{base}/mcp"),
        "authorization_servers": [base],
        "bearer_methods_supported": ["header"],
        "scopes_supported": ["read", "generate", "characters"],
        "resource_name": "FlowDock"
    })
}

pub fn authorization_server_metadata(base: &str) -> Value {
    let base = base.trim_end_matches('/');
    json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "revocation_endpoint": format!("{base}/oauth/revoke"),
        "scopes_supported": ["read", "generate", "characters"],
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "authorization_response_iss_parameter_supported": true
    })
}

#[derive(Clone)]
struct ConsentSession {
    client_id: String,
    redirect_uri: String,
    state: Option<String>,
    challenge: String,
    scopes: Vec<ApiScope>,
    expires_ms: i64,
}

#[derive(Clone)]
struct AuthCode {
    client_id: String,
    key_id: String,
    scopes: Vec<ApiScope>,
    redirect_uri: String,
    challenge: String,
    expires_ms: i64,
    used: bool,
}

#[derive(Clone)]
pub struct OAuthState {
    pub ops: Arc<dyn ApiOps>,
    pub now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    consents: Arc<Mutex<HashMap<String, ConsentSession>>>,
    codes: Arc<Mutex<HashMap<String, AuthCode>>>,
}

impl OAuthState {
    pub fn new(ops: Arc<dyn ApiOps>, now_ms: Arc<dyn Fn() -> i64 + Send + Sync>) -> Self {
        Self {
            ops,
            now_ms,
            consents: Arc::new(Mutex::new(HashMap::new())),
            codes: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

fn cors_response(status: StatusCode, val: Value) -> Response {
    let bytes = serde_json::to_vec(&val).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = (status, bytes).into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type, mcp-protocol-version"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn oauth_err(status: StatusCode, err: &str, desc: &str) -> Response {
    cors_response(status, json!({ "error": err, "error_description": desc }))
}

pub async fn options_cors() -> Response {
    let mut resp = StatusCode::NO_CONTENT.into_response();
    let h = resp.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type, mcp-protocol-version"),
    );
    resp
}

pub async fn well_known_protected_resource(
    axum::Extension(base): axum::Extension<String>,
) -> Response {
    cors_response(StatusCode::OK, protected_resource_metadata(&base))
}

pub async fn well_known_auth_server(
    axum::Extension(base): axum::Extension<String>,
) -> Response {
    cors_response(StatusCode::OK, authorization_server_metadata(&base))
}

fn valid_redirect_uri(uri: &str) -> bool {
    let Ok(u) = Url::parse(uri) else {
        return false;
    };
    if u.fragment().is_some() {
        return false;
    }
    match u.scheme() {
        "https" => true,
        "http" => matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
        _ => false,
    }
}

#[derive(Deserialize)]
pub struct RegisterBody {
    pub client_name: Option<String>,
    pub redirect_uris: Vec<String>,
    pub token_endpoint_auth_method: Option<String>,
}

pub async fn oauth_register(
    State(st): State<OAuthState>,
    body: Bytes,
) -> Response {
    let Ok(req) = serde_json::from_slice::<RegisterBody>(&body) else {
        return oauth_err(StatusCode::BAD_REQUEST, "invalid_client_metadata", "Invalid JSON");
    };
    if req.redirect_uris.is_empty()
        || req.redirect_uris.len() > 10
        || !req.redirect_uris.iter().all(|u| valid_redirect_uri(u))
    {
        return oauth_err(
            StatusCode::BAD_REQUEST,
            "invalid_redirect_uri",
            "redirect_uris must be 1-10 valid https or loopback http URIs without fragments",
        );
    }
    if req
        .token_endpoint_auth_method
        .as_deref()
        .is_some_and(|m| m != "none")
    {
        return oauth_err(
            StatusCode::BAD_REQUEST,
            "invalid_client_metadata",
            "Only public clients (token_endpoint_auth_method=none) supported",
        );
    }
    let now = (st.now_ms)();
    let client = OAuthClientRecord {
        id: Uuid::new_v4().to_string(),
        name: req
            .client_name
            .unwrap_or_else(|| "MCP Client".into())
            .chars()
            .take(80)
            .collect(),
        redirect_uris: req.redirect_uris,
        created_at: now,
    };
    if let Err(e) = st.ops.register_oauth_client(client.clone()).await {
        return oauth_err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            &e.title,
        );
    }
    cors_response(
        StatusCode::CREATED,
        json!({
            "client_id": client.id,
            "client_id_issued_at": now / 1000,
            "client_name": client.name,
            "redirect_uris": client.redirect_uris,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none"
        }),
    )
}

fn parse_scopes(raw: Option<&str>) -> Vec<ApiScope> {
    let mut out = Vec::new();
    for part in raw.unwrap_or("read").split_whitespace() {
        let s = match part {
            "read" => ApiScope::Read,
            "generate" => ApiScope::Generate,
            "characters" => ApiScope::Characters,
            _ => continue,
        };
        if !out.contains(&s) {
            out.push(s);
        }
    }
    if out.is_empty() {
        out.push(ApiScope::Read);
    }
    out
}

const MAX_PENDING_OAUTH_STATES: usize = 1024;

fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

pub async fn oauth_authorize_get(
    State(st): State<OAuthState>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let client_id = q.get("client_id").map(String::as_str).unwrap_or("");
    let redirect_uri = q.get("redirect_uri").map(String::as_str).unwrap_or("");
    let response_type = q.get("response_type").map(String::as_str).unwrap_or("");
    let challenge = q.get("code_challenge").map(String::as_str).unwrap_or("");
    let method = q.get("code_challenge_method").map(String::as_str).unwrap_or("");

    let Ok(Some(client)) = st.ops.lookup_oauth_client(client_id).await else {
        return (StatusCode::BAD_REQUEST, Html("<h1>Unknown OAuth client</h1>")).into_response();
    };
    if !client.redirect_uris.iter().any(|u| u == redirect_uri) {
        return (StatusCode::BAD_REQUEST, Html("<h1>Redirect URI mismatch</h1>")).into_response();
    }
    if response_type != "code" || method != "S256" || challenge.len() != 43 {
        return (StatusCode::BAD_REQUEST, Html("<h1>PKCE S256 required</h1>")).into_response();
    }

    let now = (st.now_ms)();
    let cid = Uuid::new_v4().to_string();
    {
        let mut consents = st.consents.lock().unwrap();
        consents.retain(|_, v| v.expires_ms >= now);
        if consents.len() >= MAX_PENDING_OAUTH_STATES {
            return oauth_err(
                StatusCode::SERVICE_UNAVAILABLE,
                "temporarily_unavailable",
                "Too many pending authorization sessions",
            );
        }
        consents.insert(
            cid.clone(),
            ConsentSession {
                client_id: client.id,
                redirect_uri: redirect_uri.to_string(),
                state: q.get("state").cloned(),
                challenge: challenge.to_string(),
                scopes: parse_scopes(q.get("scope").map(String::as_str)),
                expires_ms: now + OAUTH_CONSENT_TTL_SEC * 1000,
            },
        );
    }

    let safe_name = html_escape(&client.name);
    let safe_cid = html_escape(&cid);
    let html = format!(
        "<!doctype html><html><body><h2>Authorize {safe_name}</h2>\
        <form method=\"POST\" action=\"/oauth/authorize\">\
        <input type=\"hidden\" name=\"consent_id\" value=\"{safe_cid}\">\
        <input type=\"password\" name=\"api_key\" placeholder=\"fsk_...\" required>\
        <button type=\"submit\">Approve</button></form></body></html>"
    );
    let mut resp = Html(html).into_response();
    let h = resp.headers_mut();
    h.insert(
        header::HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; form-action 'self'"),
    );
    h.insert(
        header::HeaderName::from_static("x-frame-options"),
        HeaderValue::from_static("DENY"),
    );
    h.insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub async fn oauth_authorize_post(
    State(st): State<OAuthState>,
    axum::Extension(base): axum::Extension<String>,
    body: Bytes,
) -> Response {
    let params: HashMap<String, String> =
        url::form_urlencoded::parse(&body).into_owned().collect();
    let consent_id = params.get("consent_id").map(String::as_str).unwrap_or("");
    let api_key = params.get("api_key").map(String::as_str).unwrap_or("");
    let now = (st.now_ms)();

    let session = st.consents.lock().unwrap().remove(consent_id);
    let Some(session) = session else {
        return (StatusCode::BAD_REQUEST, Html("<h1>Consent expired</h1>")).into_response();
    };
    if session.expires_ms < now {
        return (StatusCode::BAD_REQUEST, Html("<h1>Consent expired</h1>")).into_response();
    }

    let valid_fmt = bearer_key(Some(&format!("Bearer {api_key}"))).is_some();
    let key_rec = if valid_fmt {
        st.ops
            .lookup_key_by_hash(&hash_api_key(api_key))
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let Some(key_rec) = key_rec.filter(|k| k.revoked_at.is_none() && k.remote) else {
        return (StatusCode::FORBIDDEN, Html("<h1>Invalid or non-remote API key</h1>"))
            .into_response();
    };

    let code = random_token("");
    {
        let mut codes = st.codes.lock().unwrap();
        codes.retain(|_, v| !v.used && v.expires_ms >= now);
        if codes.len() >= MAX_PENDING_OAUTH_STATES {
            return oauth_err(
                StatusCode::SERVICE_UNAVAILABLE,
                "temporarily_unavailable",
                "Too many pending authorization codes",
            );
        }
        codes.insert(
            code.clone(),
            AuthCode {
                client_id: session.client_id,
                key_id: key_rec.id,
                scopes: session
                    .scopes
                    .into_iter()
                    .filter(|s| key_rec.scopes.contains(s))
                    .collect(),
                redirect_uri: session.redirect_uri.clone(),
                challenge: session.challenge,
                expires_ms: now + OAUTH_CODE_TTL_SEC * 1000,
                used: false,
            },
        );
    }

    let mut redirect = Url::parse(&session.redirect_uri).unwrap();
    {
        let mut qp = redirect.query_pairs_mut();
        qp.append_pair("code", &code);
        qp.append_pair("iss", base.trim_end_matches('/'));
        if let Some(s) = session.state {
            qp.append_pair("state", &s);
        }
    }
    let mut resp = StatusCode::FOUND.into_response();
    resp.headers_mut().insert(
        header::LOCATION,
        HeaderValue::from_str(redirect.as_str()).unwrap(),
    );
    resp
}

pub async fn oauth_token(
    State(st): State<OAuthState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let params = parse_form_or_json(&headers, &body);
    let grant_type = params.get("grant_type").map(String::as_str).unwrap_or("");
    let now = (st.now_ms)();

    match grant_type {
        "authorization_code" => {
            let code = params.get("code").map(String::as_str).unwrap_or("");
            let verifier = params.get("code_verifier").map(String::as_str).unwrap_or("");
            let redirect_uri = params.get("redirect_uri").map(String::as_str).unwrap_or("");
            let client_id = params.get("client_id").map(String::as_str).unwrap_or("");

            let entry = {
                let mut map = st.codes.lock().unwrap();
                map.get_mut(code).map(|c| {
                    let was_used = c.used;
                    c.used = true;
                    (was_used, c.clone())
                })
            };
            let Some((was_used, entry)) = entry else {
                return oauth_err(StatusCode::BAD_REQUEST, "invalid_grant", "Unknown code");
            };
            if was_used || entry.expires_ms < now {
                return oauth_err(StatusCode::BAD_REQUEST, "invalid_grant", "Code expired or used");
            }
            if entry.client_id != client_id || entry.redirect_uri != redirect_uri {
                return oauth_err(StatusCode::BAD_REQUEST, "invalid_grant", "Client or redirect_uri mismatch");
            }
            if pkce_s256(verifier).as_deref() != Some(entry.challenge.as_str()) {
                return oauth_err(StatusCode::BAD_REQUEST, "invalid_grant", "PKCE verification failed");
            }

            let access_tok = random_token(ACCESS_PREFIX);
            let refresh_tok = random_token(REFRESH_PREFIX);
            let grant = OAuthGrantRecord {
                id: Uuid::new_v4().to_string(),
                client_id: entry.client_id,
                key_id: entry.key_id,
                redirect_uri: entry.redirect_uri,
                scopes: entry.scopes.clone(),
                access_hash: sha256_hex(&access_tok),
                access_expires: now + OAUTH_ACCESS_TTL_SEC * 1000,
                refresh_hash: sha256_hex(&refresh_tok),
                prev_refresh_hash: None,
                refresh_expires: now + OAUTH_REFRESH_TTL_SEC * 1000,
                created_at: now,
                last_used_at: Some(now),
                revoked_at: None,
            };
            if st.ops.create_oauth_grant(grant).await.is_err() {
                return oauth_err(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Failed to store grant");
            }

            cors_response(
                StatusCode::OK,
                json!({
                    "access_token": access_tok,
                    "token_type": "Bearer",
                    "expires_in": OAUTH_ACCESS_TTL_SEC,
                    "refresh_token": refresh_tok,
                    "scope": scope_string(&entry.scopes)
                }),
            )
        }
        "refresh_token" => {
            let refresh_tok = params.get("refresh_token").map(String::as_str).unwrap_or("");
            let rhash = sha256_hex(refresh_tok);
            let Ok(Some(grant)) = st.ops.lookup_oauth_grant_by_refresh_hash(&rhash).await else {
                return oauth_err(StatusCode::BAD_REQUEST, "invalid_grant", "Unknown refresh token");
            };
            if grant.revoked_at.is_some() || grant.refresh_expires <= now {
                return oauth_err(StatusCode::BAD_REQUEST, "invalid_grant", "Refresh token expired or revoked");
            }
            let new_access = random_token(ACCESS_PREFIX);
            let new_refresh = random_token(REFRESH_PREFIX);
            if st
                .ops
                .rotate_oauth_grant(
                    &grant.id,
                    &sha256_hex(&new_access),
                    now + OAUTH_ACCESS_TTL_SEC * 1000,
                    &sha256_hex(&new_refresh),
                    now + OAUTH_REFRESH_TTL_SEC * 1000,
                    Some(&grant.refresh_hash),
                    now,
                )
                .await
                .is_err()
            {
                return oauth_err(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Failed to rotate token");
            }
            cors_response(
                StatusCode::OK,
                json!({
                    "access_token": new_access,
                    "token_type": "Bearer",
                    "expires_in": OAUTH_ACCESS_TTL_SEC,
                    "refresh_token": new_refresh,
                    "scope": scope_string(&grant.scopes)
                }),
            )
        }
        _ => oauth_err(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            "Supported: authorization_code, refresh_token",
        ),
    }
}

pub async fn oauth_revoke(
    State(st): State<OAuthState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let params = parse_form_or_json(&headers, &body);
    let now = (st.now_ms)();
    if let Some(tok) = params.get("token") {
        let h = sha256_hex(tok);
        if let Ok(Some(g)) = st.ops.lookup_oauth_grant_by_access_hash(&h).await {
            let _ = st.ops.revoke_oauth_grant(&g.id, now).await;
        } else if let Ok(Some(g)) = st.ops.lookup_oauth_grant_by_refresh_hash(&h).await {
            let _ = st.ops.revoke_oauth_grant(&g.id, now).await;
        }
    }
    cors_response(StatusCode::OK, json!({}))
}

fn parse_form_or_json(headers: &HeaderMap, body: &Bytes) -> HashMap<String, String> {
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if ct.to_ascii_lowercase().contains("application/json") {
        serde_json::from_slice::<HashMap<String, Value>>(body)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
            .collect()
    } else {
        url::form_urlencoded::parse(body).into_owned().collect()
    }
}

fn scope_string(scopes: &[ApiScope]) -> String {
    scopes
        .iter()
        .map(|s| match s {
            ApiScope::Read => "read",
            ApiScope::Generate => "generate",
            ApiScope::Characters => "characters",
        })
        .collect::<Vec<_>>()
        .join(" ")
}
