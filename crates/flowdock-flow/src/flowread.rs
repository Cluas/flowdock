use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use bytes::Bytes;
use flowdock_domain::{FlowDockError, FlowKind};
use regex::Regex;
use rustls::pki_types::ServerName;
use serde_json::Value;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::protocol::{
    extract_media, is_failed_status, is_media_ready, is_status_rpc, merge_media,
    parse_batch_execute, public_error, signed_urls, MediaState, MEDIA_RPC,
};

/// Read-only RPC allowlist: credits, media lookup, status polls.
/// No generation/mutation RPC is ever permitted here.
pub const READ_RPCS: &[&str] = &["nzlxg", "as29s", "jwpduf", "iFxMud"];
use crate::driver::FLOW_ORIGIN;
pub const MAX_READ_BODY_BYTES: usize = 1_000_000;
pub const RATE_DEFAULT_MS: u64 = 60_000;
pub const RATE_MAX_MS: u64 = 5 * 60_000;

static FLOW_RPC_PATH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/_/[A-Za-z]+/data/batchexecute$").unwrap());

static HTML_HEAD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*<(!doctype|html)").unwrap());

static SIGNIN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"accounts\.google\.com/(ServiceLogin|v3/signin)").unwrap());

const NOT_REPLAYED_HEADERS: &[&str] = &[
    "content-length",
    "connection",
    "host",
    "accept-encoding",
    "keep-alive",
    "transfer-encoding",
    "te",
    "upgrade",
    "proxy-authorization",
    "proxy-connection",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRequest {
    pub url: String,
    pub body: String,
    /// Wire headers captured from Chrome (lower-case names, memory only).
    pub headers: HashMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadRoute {
    Direct,
    Proxied { port: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadVia {
    Browser,
    H2,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadAnswer {
    /// 0 = no answer (network error, timeout, or non-h2 protocol).
    pub code: u16,
    pub body: String,
    pub retry_after: Option<String>,
    pub via: ReadVia,
}

/// Validates that `req` targets Flow's `batchexecute`, asks for exactly ONE read-only RPC
/// from `READ_RPCS`, and every row inside `f.req` uses that exact same read-only RPC.
pub fn is_read_only_request(url: &str, body: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    if u.origin().ascii_serialization() != FLOW_ORIGIN {
        return false;
    }
    if !FLOW_RPC_PATH_RE.is_match(u.path()) {
        return false;
    }
    let rpcs: Vec<String> = u
        .query_pairs()
        .find(|(k, _)| k == "rpcids")
        .map(|(_, v)| {
            v.split(',')
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    if rpcs.len() != 1 || !READ_RPCS.contains(&rpcs[0].as_str()) {
        return false;
    }
    let target_rpc = &rpcs[0];

    let f_req = url::form_urlencoded::parse(body.as_bytes())
        .find(|(k, _)| k == "f.req")
        .map(|(_, v)| v.into_owned());
    let Some(f_req) = f_req else {
        return false;
    };
    let Ok(Value::Array(groups)) = serde_json::from_str::<Value>(&f_req) else {
        return false;
    };
    if groups.is_empty() {
        return false;
    }
    let mut rows = 0usize;
    for g in groups {
        let Some(group_arr) = g.as_array() else {
            return false;
        };
        for row in group_arr {
            let Some(row_arr) = row.as_array() else {
                return false;
            };
            if row_arr.first().and_then(Value::as_str) != Some(target_rpc.as_str())
                || row_arr.get(1).and_then(Value::as_str).is_none()
            {
                return false;
            }
            rows += 1;
        }
    }
    rows > 0
}

pub fn read_rpc(url: &str, body: &str) -> Option<String> {
    if !is_read_only_request(url, body) {
        return None;
    }
    let u = url::Url::parse(url).ok()?;
    u.query_pairs()
        .find(|(k, _)| k == "rpcids")
        .map(|(_, v)| v.into_owned())
}

/// Checks whether a captured status read template queries every one of `media_ids`.
pub fn covers_media(req: &ReadRequest, media_ids: &[String]) -> bool {
    let Some(rpc) = read_rpc(&req.url, &req.body) else {
        return false;
    };
    if !is_status_rpc(&rpc) || media_ids.is_empty() {
        return false;
    }
    let Some(f_req) = url::form_urlencoded::parse(req.body.as_bytes())
        .find(|(k, _)| k == "f.req")
        .map(|(_, v)| v.into_owned())
    else {
        return false;
    };
    let Ok(Value::Array(groups)) = serde_json::from_str::<Value>(&f_req) else {
        return false;
    };
    let mut asked = HashSet::new();
    fn walk(n: &Value, asked: &mut HashSet<String>) {
        match n {
            Value::String(s) => {
                asked.insert(s.clone());
            }
            Value::Array(arr) => {
                for c in arr {
                    walk(c, asked);
                }
            }
            _ => {}
        }
    }
    for g in groups {
        if let Some(g_arr) = g.as_array() {
            for row in g_arr {
                if let Some(inner) = row
                    .as_array()
                    .and_then(|r| r.get(1))
                    .and_then(Value::as_str)
                {
                    if let Ok(parsed) = serde_json::from_str::<Value>(inner) {
                        walk(&parsed, &mut asked);
                    }
                }
            }
        }
    }
    media_ids.iter().all(|id| asked.contains(id))
}

/// Builds a read-only `as29s [media_id]` lookup reusing the template's URL, `at` token, and wire headers.
pub fn media_lookup(template: &ReadRequest, media_id: &str) -> Result<ReadRequest, FlowDockError> {
    let mut u = url::Url::parse(&template.url)
        .map_err(|e| FlowDockError::flow(format!("Invalid template URL: {e}")))?;
    let pairs: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| k != "rpcids")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    {
        let mut qp = u.query_pairs_mut();
        qp.clear();
        for (k, v) in pairs {
            qp.append_pair(&k, &v);
        }
        qp.append_pair("rpcids", MEDIA_RPC);
    }

    let form_pairs: Vec<(String, String)> = url::form_urlencoded::parse(template.body.as_bytes())
        .filter(|(k, _)| k != "f.req")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let payload = serde_json::json!([[[
        MEDIA_RPC,
        serde_json::to_string(&[media_id]).unwrap(),
        Value::Null,
        "generic"
    ]]])
    .to_string();

    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in form_pairs {
        ser.append_pair(&k, &v);
    }
    ser.append_pair("f.req", &payload);

    Ok(ReadRequest {
        url: u.into(),
        body: ser.finish(),
        headers: template.headers.clone(),
    })
}

pub fn wire_headers(req: &ReadRequest) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in &req.headers {
        let name = k.to_ascii_lowercase();
        if !name.starts_with(':') && !NOT_REPLAYED_HEADERS.contains(&name.as_str()) {
            out.insert(name, v.clone());
        }
    }
    out
}

pub fn browser_read_expression(req: &ReadRequest) -> Result<String, FlowDockError> {
    if !is_read_only_request(&req.url, &req.body) {
        return Err(FlowDockError::forbidden(
            "refused: not a read-only Flow request",
        ));
    }
    let url_js = serde_json::to_string(&req.url).unwrap();
    let body_js = serde_json::to_string(&req.body).unwrap();
    Ok(format!(
        r#"(async () => {{ const c = new AbortController(); const t = setTimeout(() => c.abort(), 12000); try {{ const r = await fetch({url_js}, {{ method: "POST", credentials: "include", headers: {{ "content-type": "application/x-www-form-urlencoded;charset=UTF-8", "x-same-domain": "1" }}, body: {body_js}, signal: c.signal }}); const b = await r.text(); return {{ code: r.status, body: b.slice(0, {MAX_READ_BODY_BYTES}), retryAfter: r.headers.get("retry-after") }}; }} catch (e) {{ return {{ code: 0, body: "", retryAfter: null }}; }} finally {{ clearTimeout(t); }} }})()"#
    ))
}

pub fn h2_tls_config() -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("valid default TLS versions")
    .with_root_certificates(roots)
    .with_no_client_auth();
    cfg.alpn_protocols = vec![b"h2".to_vec()];
    Arc::new(cfg)
}

#[derive(Clone)]
pub struct H2TestOverride {
    pub connect_host: String,
    pub connect_port: u16,
    pub tls_config: Arc<rustls::ClientConfig>,
}

/// Performs a read-only Flow request over HTTP/2 (`h2` + `tokio-rustls` + `webpki-roots`),
/// routing through `flowdock_proxy::open_tunnel` when `ReadRoute::Proxied` (never falling back to direct).
/// Strictly enforces negotiated ALPN == `h2`.
pub async fn read_h2(
    req: &ReadRequest,
    route: ReadRoute,
    timeout_ms: u64,
    test_override: Option<H2TestOverride>,
) -> Result<ReadAnswer, FlowDockError> {
    if test_override.is_none() && !is_read_only_request(&req.url, &req.body) {
        return Err(FlowDockError::forbidden(
            "refused: not a read-only Flow request",
        ));
    }
    let parsed = url::Url::parse(&req.url)
        .map_err(|e| FlowDockError::validation(format!("Invalid request URL: {e}")))?;
    let target_host = parsed
        .host_str()
        .ok_or_else(|| FlowDockError::validation("Missing host in request URL"))?
        .to_string();
    let target_port = parsed.port_or_known_default().unwrap_or(443);

    let (connect_host, connect_port, tls_cfg) = match &test_override {
        Some(ov) => (
            ov.connect_host.clone(),
            ov.connect_port,
            ov.tls_config.clone(),
        ),
        None => (target_host.clone(), target_port, h2_tls_config()),
    };

    let timeout = Duration::from_millis(timeout_ms);

    let tcp = match route {
        ReadRoute::Proxied { port } => {
            if port == 0 {
                return Err(FlowDockError::proxy("missing proxy route"));
            }
            match tokio::time::timeout(
                timeout,
                flowdock_proxy::open_tunnel(port, &connect_host, connect_port),
            )
            .await
            {
                Ok(Ok(s)) => s,
                Ok(Err(_)) | Err(_) => {
                    return Ok(ReadAnswer {
                        code: 0,
                        body: String::new(),
                        retry_after: None,
                        via: ReadVia::None,
                    });
                }
            }
        }
        ReadRoute::Direct => {
            match tokio::time::timeout(
                timeout,
                TcpStream::connect((connect_host.as_str(), connect_port)),
            )
            .await
            {
                Ok(Ok(s)) => s,
                Ok(Err(_)) | Err(_) => {
                    return Ok(ReadAnswer {
                        code: 0,
                        body: String::new(),
                        retry_after: None,
                        via: ReadVia::None,
                    });
                }
            }
        }
    };

    let server_name = match ServerName::try_from(connect_host.clone()) {
        Ok(sn) => sn,
        Err(_) => {
            return Ok(ReadAnswer {
                code: 0,
                body: String::new(),
                retry_after: None,
                via: ReadVia::None,
            });
        }
    };

    let connector = TlsConnector::from(tls_cfg);
    let tls_stream = match tokio::time::timeout(timeout, connector.connect(server_name, tcp)).await
    {
        Ok(Ok(s)) => s,
        Ok(Err(_)) | Err(_) => {
            return Ok(ReadAnswer {
                code: 0,
                body: String::new(),
                retry_after: None,
                via: ReadVia::None,
            });
        }
    };

    // Enforce ALPN `h2` strictly: HTTP/1.1 answers never count for Flow reads.
    if tls_stream.get_ref().1.alpn_protocol() != Some(b"h2".as_slice()) {
        return Ok(ReadAnswer {
            code: 0,
            body: String::new(),
            retry_after: None,
            via: ReadVia::None,
        });
    }

    let (mut send_req, conn) =
        match tokio::time::timeout(timeout, h2::client::handshake(tls_stream)).await {
            Ok(Ok(pair)) => pair,
            Ok(Err(_)) | Err(_) => {
                return Ok(ReadAnswer {
                    code: 0,
                    body: String::new(),
                    retry_after: None,
                    via: ReadVia::None,
                });
            }
        };

    let conn_task = tokio::spawn(async move {
        let _ = conn.await;
    });

    let path_and_query = match parsed.query() {
        Some(q) => format!("{}?{q}", parsed.path()),
        None => parsed.path().to_string(),
    };
    let authority = parsed.host_str().unwrap_or("flow.google.com");
    let uri = format!("https://{authority}{path_and_query}");

    let mut builder = http::Request::builder()
        .method(http::Method::POST)
        .uri(&uri);
    for (k, v) in wire_headers(req) {
        if let (Ok(name), Ok(val)) = (
            http::header::HeaderName::from_bytes(k.as_bytes()),
            http::header::HeaderValue::from_str(&v),
        ) {
            builder = builder.header(name, val);
        }
    }
    builder = builder.header(http::header::CONTENT_LENGTH, req.body.len().to_string());

    let http_req = match builder.body(()) {
        Ok(r) => r,
        Err(_) => {
            conn_task.abort();
            return Ok(ReadAnswer {
                code: 0,
                body: String::new(),
                retry_after: None,
                via: ReadVia::None,
            });
        }
    };

    let result = tokio::time::timeout(timeout, async {
        let (resp_fut, mut send_stream) = send_req
            .send_request(http_req, false)
            .map_err(|_| ())?;
        send_stream
            .send_data(Bytes::copy_from_slice(req.body.as_bytes()), true)
            .map_err(|_| ())?;

        let response = resp_fut.await.map_err(|_| ())?;
        let code = response.status().as_u16();
        let retry_after = response
            .headers()
            .get(http::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(ToString::to_string);

        let mut body_stream = response.into_body();
        let mut out = Vec::new();
        while let Some(chunk) = body_stream.data().await {
            let bytes = chunk.map_err(|_| ())?;
            if out.len() + bytes.len() > MAX_READ_BODY_BYTES {
                return Ok::<ReadAnswer, ()>(ReadAnswer {
                    code: if code == 429 { 429 } else { 0 },
                    body: String::new(),
                    retry_after,
                    via: ReadVia::None,
                });
            }
            out.extend_from_slice(&bytes);
            let _ = body_stream.flow_control().release_capacity(bytes.len());
        }

        Ok(ReadAnswer {
            code,
            body: String::from_utf8_lossy(&out).into_owned(),
            retry_after,
            via: ReadVia::H2,
        })
    })
    .await;

    conn_task.abort();

    match result {
        Ok(Ok(ans)) => Ok(ans),
        _ => Ok(ReadAnswer {
            code: 0,
            body: String::new(),
            retry_after: None,
            via: ReadVia::None,
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaReadStatus {
    Done,
    Running,
    Failed,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadFacts {
    pub code: u16,
    pub html: bool,
    pub public_error: Option<String>,
    pub rpc_error: bool,
    pub media: Vec<MediaReadStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadVerdict {
    Done,
    Running,
    Failed,
    Auth,
    Retry,
    Rate,
    Unknown,
}

pub fn read_verdict(f: &ReadFacts) -> ReadVerdict {
    if f.public_error
        .as_deref()
        .is_some_and(|e| e.contains("UNUSUAL"))
    {
        return ReadVerdict::Auth;
    }
    if f.code == 401 || f.code == 403 || f.html {
        return ReadVerdict::Auth;
    }
    if f.code == 429 {
        return ReadVerdict::Rate;
    }
    if f.code == 0 || f.code >= 500 {
        return ReadVerdict::Retry;
    }
    if f.code != 200
        || f.rpc_error
        || f.public_error.is_some()
        || f.media.is_empty()
        || f.media.contains(&MediaReadStatus::Missing)
    {
        return ReadVerdict::Unknown;
    }
    if f.media.iter().all(|m| *m == MediaReadStatus::Failed) {
        return ReadVerdict::Failed;
    }
    if f.media.contains(&MediaReadStatus::Running) {
        ReadVerdict::Running
    } else {
        ReadVerdict::Done
    }
}

pub fn retry_after_ms(header: Option<&str>, now_ms: i64) -> u64 {
    let clamp = |ms: i64| ms.clamp(1_000, RATE_MAX_MS as i64) as u64;
    let Some(raw) = header.map(str::trim).filter(|s| !s.is_empty()) else {
        return RATE_DEFAULT_MS;
    };
    if let Ok(secs) = raw.parse::<i64>() {
        return clamp(secs.saturating_mul(1000));
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(raw) {
        return clamp(dt.timestamp_millis() - now_ms);
    }
    RATE_DEFAULT_MS
}

pub fn status_facts(
    answer: &ReadAnswer,
    media_ids: &[String],
    kind: FlowKind,
    known: &mut HashMap<String, MediaState>,
) -> ReadFacts {
    let body = &answer.body;
    let head_slice = &body[..body.len().min(4000)];
    let html = HTML_HEAD_RE.is_match(body) || SIGNIN_RE.is_match(head_slice);
    let pe = if answer.code == 200 {
        public_error(body)
    } else {
        None
    };
    let frames = if answer.code == 200 && !html {
        parse_batch_execute(body)
    } else {
        Vec::new()
    };
    let status_frames: Vec<_> = frames.into_iter().filter(|f| is_status_rpc(&f.rpc)).collect();
    let rpc_error = answer.code == 200
        && !html
        && (status_frames.is_empty() || status_frames.iter().any(|f| f.error.is_some()));

    let mut seen = HashSet::new();
    for f in status_frames {
        for m in extract_media(&f.data) {
            if !media_ids.contains(&m.media_id) || m.status.is_none() {
                continue;
            }
            seen.insert(m.media_id.clone());
            let merged = merge_media(known.get(&m.media_id), m);
            known.insert(merged.media_id.clone(), merged);
        }
    }

    let media = media_ids
        .iter()
        .map(|id| {
            let Some(m) = known.get(id) else {
                return MediaReadStatus::Missing;
            };
            if !seen.contains(id) {
                return MediaReadStatus::Missing;
            }
            if is_media_ready(Some(m), kind) {
                MediaReadStatus::Done
            } else if is_failed_status(m.status) {
                MediaReadStatus::Failed
            } else {
                MediaReadStatus::Running
            }
        })
        .collect();

    ReadFacts {
        code: answer.code,
        html,
        public_error: pe,
        rpc_error,
        media,
    }
}

pub fn lookup_url(answer: &ReadAnswer, media_id: &str, kind: FlowKind) -> Option<String> {
    if answer.code != 200 {
        return None;
    }
    for f in parse_batch_execute(&answer.body) {
        if f.rpc != MEDIA_RPC || f.error.is_some() {
            continue;
        }
        if let Some(u) = signed_urls(&f.data)
            .get(media_id)
            .and_then(|s| s.get(kind))
        {
            return Some(u.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status_body(rpc: &str, media_id: &str) -> String {
        let f_req = serde_json::json!([[[rpc, serde_json::to_string(&[media_id]).unwrap(), Value::Null, "generic"]]]).to_string();
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("f.req", &f_req)
            .append_pair("at", "token123")
            .finish()
    }

    #[test]
    fn read_only_allowlist_accepts_only_four_rpcs_and_rejects_submit_rpcs() {
        let mid = "cdc25f22-9bbd-484b-aa91-2fa83a6864ad";
        for rpc in READ_RPCS {
            let url = format!("https://flow.google.com/_/AiSandboxAngularFrontend/data/batchexecute?rpcids={rpc}");
            let body = status_body(rpc, mid);
            assert!(is_read_only_request(&url, &body), "should allow {rpc}");
        }

        // Submit RPCs must always be rejected
        for bad_rpc in ["ogiZ0b", "YhhmEf", "jIps6", "fZytfe", "p0UkFb"] {
            let url = format!("https://flow.google.com/_/AiSandboxAngularFrontend/data/batchexecute?rpcids={bad_rpc}");
            let body = status_body(bad_rpc, mid);
            assert!(!is_read_only_request(&url, &body), "must reject {bad_rpc}");
        }

        // Mismatched body RPC vs query rpcids must be rejected
        let url = "https://flow.google.com/_/AiSandboxAngularFrontend/data/batchexecute?rpcids=jwpduf";
        let mismatched = status_body("YhhmEf", mid);
        assert!(!is_read_only_request(url, &mismatched));

        // Non-Flow origin rejected
        let bad_origin = "https://evil.example/_/AiSandboxAngularFrontend/data/batchexecute?rpcids=jwpduf";
        assert!(!is_read_only_request(bad_origin, &status_body("jwpduf", mid)));
    }

    #[test]
    fn media_lookup_builds_as29s_and_covers_media_checks_ids() {
        let mid = "cdc25f22-9bbd-484b-aa91-2fa83a6864ad";
        let tpl = ReadRequest {
            url: "https://flow.google.com/_/AiSandboxAngularFrontend/data/batchexecute?rpcids=jwpduf&source-path=%2F".into(),
            body: status_body("jwpduf", mid),
            headers: HashMap::from([
                ("cookie".into(), "SID=abc".into()),
                ("content-length".into(), "99".into()),
                (":authority".into(), "flow.google.com".into()),
            ]),
        };
        assert!(covers_media(&tpl, &[mid.into()]));
        assert!(!covers_media(&tpl, &[mid.into(), "other-id".into()]));

        let lookup = media_lookup(&tpl, mid).unwrap();
        assert!(is_read_only_request(&lookup.url, &lookup.body));
        assert_eq!(read_rpc(&lookup.url, &lookup.body).as_deref(), Some(MEDIA_RPC));

        let wh = wire_headers(&tpl);
        assert_eq!(wh.get("cookie").map(String::as_str), Some("SID=abc"));
        assert!(!wh.contains_key("content-length"));
        assert!(!wh.contains_key(":authority"));
    }

    #[test]
    fn read_verdict_handles_partial_failures_auth_rate_and_retry() {
        assert_eq!(
            read_verdict(&ReadFacts {
                code: 200,
                html: false,
                public_error: None,
                rpc_error: false,
                media: vec![MediaReadStatus::Done, MediaReadStatus::Failed],
            }),
            ReadVerdict::Done
        );
        assert_eq!(
            read_verdict(&ReadFacts {
                code: 200,
                html: false,
                public_error: None,
                rpc_error: false,
                media: vec![MediaReadStatus::Failed],
            }),
            ReadVerdict::Failed
        );
        assert_eq!(
            read_verdict(&ReadFacts {
                code: 401,
                html: false,
                public_error: None,
                rpc_error: false,
                media: vec![],
            }),
            ReadVerdict::Auth
        );
        assert_eq!(
            read_verdict(&ReadFacts {
                code: 429,
                html: false,
                public_error: None,
                rpc_error: false,
                media: vec![],
            }),
            ReadVerdict::Rate
        );
        assert_eq!(
            read_verdict(&ReadFacts {
                code: 503,
                html: false,
                public_error: None,
                rpc_error: false,
                media: vec![],
            }),
            ReadVerdict::Retry
        );
    }
}
