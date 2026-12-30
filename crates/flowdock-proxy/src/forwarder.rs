use base64::Engine;
use bytes::Bytes;
use flowdock_domain::{FlowDockError, ParsedProxy, ProxyScheme, Result, host_port};
use http::{Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Empty, Full, combinators::BoxBody};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;
use tokio_socks::tcp::Socks5Stream;

type BoxedBody = BoxBody<Bytes, hyper::Error>;

trait AsyncStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncStream for T {}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ForwarderStats {
    pub ok: u64,
    pub failed: u64,
    pub last_error: Option<String>,
}

struct StatsInner {
    ok: AtomicU64,
    failed: AtomicU64,
    last_error: Mutex<Option<String>>,
}

impl StatsInner {
    fn new() -> Self {
        Self {
            ok: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            last_error: Mutex::new(None),
        }
    }

    fn record_ok(&self) {
        self.ok.fetch_add(1, Ordering::Relaxed);
    }

    fn record_err(&self, msg: impl Into<String>) {
        self.failed.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut guard) = self.last_error.lock() {
            *guard = Some(msg.into());
        }
    }

    fn snapshot(&self) -> ForwarderStats {
        ForwarderStats {
            ok: self.ok.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
            last_error: self.last_error.lock().ok().and_then(|g| g.clone()),
        }
    }
}

/// Per-profile loopback forwarder listening on `127.0.0.1:<port>`.
/// Strictly fail-closed: every request is relayed to the configured upstream proxy;
/// on upstream failure it returns `502 Bad Gateway` and never connects directly.
pub struct Forwarder {
    port: u16,
    stats: Arc<StatsInner>,
    shutdown_tx: watch::Sender<bool>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Forwarder {
    pub async fn start(upstream: ParsedProxy) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| FlowDockError::proxy(format!("Failed to bind loopback forwarder: {e}")))?;
        let addr: SocketAddr = listener
            .local_addr()
            .map_err(|e| FlowDockError::proxy(format!("Failed to read forwarder address: {e}")))?;
        let port = addr.port();

        let tls_connector = build_tls_connector();
        let stats = Arc::new(StatsInner::new());
        let upstream = Arc::new(upstream);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let stats_loop = Arc::clone(&stats);
        let conn_semaphore = Arc::new(tokio::sync::Semaphore::new(256));
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        let (stream, _) = match accepted {
                            Ok(pair) => pair,
                            Err(e) => {
                                stats_loop.record_err(format!("Accept error: {e}"));
                                continue;
                            }
                        };
                        let Ok(permit) = conn_semaphore.clone().try_acquire_owned() else {
                            stats_loop.record_err("Forwarder connection limit reached");
                            drop(stream);
                            continue;
                        };
                        let up = Arc::clone(&upstream);
                        let st = Arc::clone(&stats_loop);
                        let tls = tls_connector.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req: Request<Incoming>| {
                                handle_request(req, Arc::clone(&up), Arc::clone(&st), tls.clone())
                            });
                            let conn_fut = http1::Builder::new()
                                .preserve_header_case(true)
                                .title_case_headers(true)
                                .serve_connection(io, svc)
                                .with_upgrades();
                            if let Ok(Err(e)) = tokio::time::timeout(Duration::from_secs(300), conn_fut).await {
                                tracing::debug!("forwarder connection ended: {e}");
                            }
                        });
                    }
                }
            }
        });

        Ok(Self {
            port,
            stats,
            shutdown_tx,
            task: Mutex::new(Some(task)),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    pub fn stats(&self) -> ForwarderStats {
        self.stats.snapshot()
    }

    pub async fn close(&self) {
        let _ = self.shutdown_tx.send(true);
        let handle = self.task.lock().ok().and_then(|mut g| g.take());
        if let Some(h) = handle {
            let _ = h.await;
        }
    }
}

fn build_tls_connector() -> TlsConnector {
    let mut root_store = rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("valid default TLS versions")
    .with_root_certificates(root_store)
    .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

fn proxy_auth_header(upstream: &ParsedProxy) -> Option<String> {
    match (&upstream.username, &upstream.password) {
        (Some(user), Some(pass)) => {
            let encoded = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
            Some(format!("Basic {encoded}"))
        }
        (Some(user), None) => {
            let encoded = base64::engine::general_purpose::STANDARD.encode(format!("{user}:"));
            Some(format!("Basic {encoded}"))
        }
        _ => None,
    }
}

fn empty_body() -> BoxedBody {
    Empty::<Bytes>::new()
        .map_err(|never| match never {})
        .boxed()
}

fn text_body(msg: impl Into<String>) -> BoxedBody {
    Full::new(Bytes::from(msg.into()))
        .map_err(|never| match never {})
        .boxed()
}

fn bad_gateway(msg: impl Into<String>) -> Response<BoxedBody> {
    let mut res = Response::new(text_body(msg));
    *res.status_mut() = StatusCode::BAD_GATEWAY;
    res
}

async fn handle_request(
    req: Request<Incoming>,
    upstream: Arc<ParsedProxy>,
    stats: Arc<StatsInner>,
    tls: TlsConnector,
) -> std::result::Result<Response<BoxedBody>, hyper::Error> {
    if req.method() == Method::CONNECT {
        Ok(handle_connect(req, upstream, stats, tls).await)
    } else {
        Ok(handle_http(req, upstream, stats, tls).await)
    }
}

fn parse_host_port(authority: &str, default_port: u16) -> Option<(String, u16)> {
    if let Some(after_open) = authority.strip_prefix('[') {
        let end = after_open.find(']')?;
        let host = after_open[..end].to_string();
        let rest = &after_open[end + 1..];
        let port = if let Some(p) = rest.strip_prefix(':') {
            p.parse().ok()?
        } else {
            default_port
        };
        Some((host, port))
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p.parse().ok()?;
        Some((h.to_string(), port))
    } else if !authority.is_empty() {
        Some((authority.to_string(), default_port))
    } else {
        None
    }
}

async fn connect_http_upstream(
    upstream: &ParsedProxy,
    tls: &TlsConnector,
) -> std::result::Result<Box<dyn AsyncStream>, String> {
    let addr = host_port(&upstream.host, upstream.port);
    let tcp = TcpStream::connect(&addr)
        .await
        .map_err(|e| format!("Upstream connect failed ({addr}): {e}"))?;

    match upstream.scheme {
        ProxyScheme::Http => Ok(Box::new(tcp)),
        ProxyScheme::Https => {
            let server_name = ServerName::try_from(upstream.host.clone())
                .map_err(|_| format!("Invalid upstream TLS host '{}'", upstream.host))?;
            let tls_stream = tls
                .connect(server_name, tcp)
                .await
                .map_err(|e| format!("Upstream TLS handshake failed: {e}"))?;
            Ok(Box::new(tls_stream))
        }
        ProxyScheme::Socks5 => Err("Unexpected SOCKS5 scheme for HTTP upstream".to_string()),
    }
}

async fn connect_socks5_target(
    upstream: &ParsedProxy,
    target_host: &str,
    target_port: u16,
) -> std::result::Result<Socks5Stream<TcpStream>, String> {
    let proxy_addr = host_port(&upstream.host, upstream.port);
    match (&upstream.username, &upstream.password) {
        (Some(user), pass) => Socks5Stream::connect_with_password(
            proxy_addr.as_str(),
            (target_host, target_port),
            user.as_str(),
            pass.as_deref().unwrap_or(""),
        )
        .await
        .map_err(|e| format!("SOCKS5 connect failed: {e}")),
        (None, _) => Socks5Stream::connect(proxy_addr.as_str(), (target_host, target_port))
            .await
            .map_err(|e| format!("SOCKS5 connect failed: {e}")),
    }
}

async fn open_upstream_tunnel(
    upstream: &ParsedProxy,
    target_host: &str,
    target_port: u16,
    tls: &TlsConnector,
) -> std::result::Result<Box<dyn AsyncStream>, String> {
    if upstream.scheme == ProxyScheme::Socks5 {
        let socks = connect_socks5_target(upstream, target_host, target_port).await?;
        return Ok(Box::new(socks));
    }

    let mut stream = connect_http_upstream(upstream, tls).await?;
    let target = host_port(target_host, target_port);
    let mut req_head = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some(auth) = proxy_auth_header(upstream) {
        req_head.push_str(&format!("Proxy-Authorization: {auth}\r\n"));
    }
    req_head.push_str("Proxy-Connection: Keep-Alive\r\n\r\n");

    stream
        .write_all(req_head.as_bytes())
        .await
        .map_err(|e| format!("Upstream CONNECT write failed: {e}"))?;

    let status_line = read_http_head(&mut *stream).await?;
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("Invalid upstream CONNECT response: {status_line}"))?;

    if code != 200 {
        return Err(format!("Upstream proxy rejected CONNECT with HTTP {code}"));
    }
    Ok(stream)
}

async fn read_http_head<S: AsyncRead + Unpin + ?Sized>(stream: &mut S) -> std::result::Result<String, String> {
    let mut buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    loop {
        let n = stream
            .read(&mut byte)
            .await
            .map_err(|e| format!("Upstream CONNECT read failed: {e}"))?;
        if n == 0 {
            return Err("Upstream closed connection during CONNECT".to_string());
        }
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
        if buf.len() > 16 * 1024 {
            return Err("Upstream CONNECT response header too large".to_string());
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let first_line = text.lines().next().unwrap_or("").trim().to_string();
    Ok(first_line)
}

async fn handle_connect(
    req: Request<Incoming>,
    upstream: Arc<ParsedProxy>,
    stats: Arc<StatsInner>,
    tls: TlsConnector,
) -> Response<BoxedBody> {
    let authority = req
        .uri()
        .authority()
        .map(|a| a.as_str().to_string())
        .unwrap_or_else(|| req.uri().to_string());
    let Some((target_host, target_port)) = parse_host_port(&authority, 443) else {
        stats.record_err(format!("Invalid CONNECT target '{authority}'"));
        return bad_gateway("Invalid CONNECT target");
    };

    let mut upstream_stream = match open_upstream_tunnel(&upstream, &target_host, target_port, &tls).await {
        Ok(s) => s,
        Err(e) => {
            stats.record_err(&e);
            return bad_gateway(e);
        }
    };

    stats.record_ok();

    tokio::spawn(async move {
        match hyper::upgrade::on(req).await {
            Ok(upgraded) => {
                let mut client_io = TokioIo::new(upgraded);
                let _ = tokio::time::timeout(
                    Duration::from_secs(300),
                    tokio::io::copy_bidirectional(&mut client_io, &mut *upstream_stream),
                )
                .await;
            }
            Err(e) => {
                tracing::debug!("CONNECT upgrade failed: {e}");
            }
        }
    });

    Response::new(empty_body())
}

async fn handle_http(
    mut req: Request<Incoming>,
    upstream: Arc<ParsedProxy>,
    stats: Arc<StatsInner>,
    tls: TlsConnector,
) -> Response<BoxedBody> {
    if upstream.scheme == ProxyScheme::Socks5 {
        let Some(authority) = req.uri().authority().map(|a| a.as_str().to_string()) else {
            stats.record_err("Missing target authority in HTTP proxy request");
            return bad_gateway("Missing target authority");
        };
        let Some((target_host, target_port)) = parse_host_port(&authority, 80) else {
            stats.record_err(format!("Invalid target authority '{authority}'"));
            return bad_gateway("Invalid target authority");
        };

        let socks = match connect_socks5_target(&upstream, &target_host, target_port).await {
            Ok(s) => s,
            Err(e) => {
                stats.record_err(&e);
                return bad_gateway(e);
            }
        };

        let path_and_query = req
            .uri()
            .path_and_query()
            .map(|pq| pq.as_str())
            .unwrap_or("/");
        if let Ok(origin_uri) = path_and_query.parse() {
            *req.uri_mut() = origin_uri;
        }
        req.headers_mut().remove("proxy-connection");
        req.headers_mut().remove(header::PROXY_AUTHORIZATION);

        let (mut sender, conn) = match hyper::client::conn::http1::Builder::new()
            .preserve_header_case(true)
            .title_case_headers(true)
            .handshake(TokioIo::new(socks))
            .await
        {
            Ok(pair) => pair,
            Err(e) => {
                let msg = format!("SOCKS5 HTTP handshake failed: {e}");
                stats.record_err(&msg);
                return bad_gateway(msg);
            }
        };
        tokio::spawn(async move {
            let _ = conn.await;
        });

        match sender.send_request(req).await {
            Ok(res) => {
                stats.record_ok();
                res.map(|b| b.boxed())
            }
            Err(e) => {
                let msg = format!("Upstream HTTP request failed: {e}");
                stats.record_err(&msg);
                bad_gateway(msg)
            }
        }
    } else {
        let stream = match connect_http_upstream(&upstream, &tls).await {
            Ok(s) => s,
            Err(e) => {
                stats.record_err(&e);
                return bad_gateway(e);
            }
        };

        if let Some(auth) = proxy_auth_header(&upstream)
            && let Ok(val) = header::HeaderValue::from_str(&auth)
        {
            req.headers_mut().insert(header::PROXY_AUTHORIZATION, val);
        }

        let (mut sender, conn) = match hyper::client::conn::http1::Builder::new()
            .preserve_header_case(true)
            .title_case_headers(true)
            .handshake(TokioIo::new(stream))
            .await
        {
            Ok(pair) => pair,
            Err(e) => {
                let msg = format!("Upstream HTTP handshake failed: {e}");
                stats.record_err(&msg);
                return bad_gateway(msg);
            }
        };
        tokio::spawn(async move {
            let _ = conn.await;
        });

        match sender.send_request(req).await {
            Ok(res) => {
                stats.record_ok();
                res.map(|b| b.boxed())
            }
            Err(e) => {
                let msg = format!("Upstream HTTP request failed: {e}");
                stats.record_err(&msg);
                bad_gateway(msg)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowdock_domain::parse_proxy_line;
    use tokio::io::{AsyncBufReadExt, BufReader};

    async fn spawn_mock_http_upstream(expected_auth: Option<&'static str>) -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut reader = BufReader::new(&mut sock);
                    let mut lines = Vec::new();
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        if line == "\r\n" {
                            break;
                        }
                        lines.push(line);
                    }
                    if let Some(exp) = expected_auth {
                        let has_auth = lines.iter().any(|l| {
                            l.to_ascii_lowercase().starts_with("proxy-authorization:")
                                && l.contains(exp)
                        });
                        if !has_auth {
                            let _ = sock
                                .write_all(b"HTTP/1.1 407 Proxy Auth Required\r\nContent-Length: 0\r\n\r\n")
                                .await;
                            return;
                        }
                    }
                    let req_line = lines.first().map(|s| s.as_str()).unwrap_or("");
                    if req_line.starts_with("CONNECT ") {
                        let _ = sock
                            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                            .await;
                        // Echo any tunneled bytes back.
                        let mut buf = [0u8; 1024];
                        loop {
                            let n = sock.read(&mut buf).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            if sock.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    } else {
                        let body = b"hello-from-upstream";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        let _ = sock.write_all(body).await;
                    }
                });
            }
        });
        (port, handle)
    }

    async fn spawn_mock_socks5_upstream(expected_user: Option<&'static str>) -> (u16, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut hdr = [0u8; 2];
                    if sock.read_exact(&mut hdr).await.is_err() {
                        return;
                    }
                    let nmethods = hdr[1] as usize;
                    let mut methods = vec![0u8; nmethods];
                    if sock.read_exact(&mut methods).await.is_err() {
                        return;
                    }
                    if expected_user.is_some() {
                        let _ = sock.write_all(&[0x05, 0x02]).await;
                        let mut uver = [0u8; 2];
                        if sock.read_exact(&mut uver).await.is_err() {
                            return;
                        }
                        let mut ubuf = vec![0u8; uver[1] as usize];
                        let _ = sock.read_exact(&mut ubuf).await;
                        let mut plen = [0u8; 1];
                        let _ = sock.read_exact(&mut plen).await;
                        let mut pbuf = vec![0u8; plen[0] as usize];
                        let _ = sock.read_exact(&mut pbuf).await;
                        let _ = sock.write_all(&[0x01, 0x00]).await;
                    } else {
                        let _ = sock.write_all(&[0x05, 0x00]).await;
                    }

                    // Read CONNECT request: VER CMD RSV ATYP ...
                    let mut req_hdr = [0u8; 4];
                    if sock.read_exact(&mut req_hdr).await.is_err() {
                        return;
                    }
                    assert_eq!(req_hdr[3], 0x03, "expected domain name ATYP=0x03 (socks5h)");
                    let mut dlen = [0u8; 1];
                    let _ = sock.read_exact(&mut dlen).await;
                    let mut domain = vec![0u8; dlen[0] as usize];
                    let _ = sock.read_exact(&mut domain).await;
                    let mut pbytes = [0u8; 2];
                    let _ = sock.read_exact(&mut pbytes).await;

                    // Reply success (0x00).
                    let _ = sock
                        .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                        .await;

                    // Echo or serve HTTP depending on first bytes.
                    let mut buf = [0u8; 1024];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    if buf[..n].starts_with(b"GET ") {
                        let body = b"socks5-http-ok";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                        let _ = sock.write_all(body).await;
                    } else {
                        let _ = sock.write_all(&buf[..n]).await;
                    }
                });
            }
        });
        (port, handle)
    }

    #[tokio::test]
    async fn forwarder_relays_http_and_connect_to_http_upstream_with_auth() {
        let expected = base64::engine::general_purpose::STANDARD.encode("alice:secret");
        let expected_static: &'static str = Box::leak(expected.into_boxed_str());
        let (up_port, up_task) = spawn_mock_http_upstream(Some(expected_static)).await;
        let upstream = parse_proxy_line(&format!("http://alice:secret@127.0.0.1:{up_port}")).unwrap();
        let fwd = Forwarder::start(upstream).await.unwrap();

        // 1. Plain HTTP request through forwarder
        let mut s = TcpStream::connect(fwd.address()).await.unwrap();
        s.write_all(b"GET http://example.com/hello HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).await.unwrap();
        assert!(resp.contains("200 OK"), "resp={resp}");
        assert!(resp.contains("hello-from-upstream"), "resp={resp}");

        // 2. CONNECT tunnel through forwarder
        let mut tun = crate::check::open_tunnel(fwd.port(), "example.com", 443)
            .await
            .unwrap();
        tun.write_all(b"ping-tunnel").await.unwrap();
        let mut echo = [0u8; 11];
        tun.read_exact(&mut echo).await.unwrap();
        assert_eq!(&echo, b"ping-tunnel");

        assert!(fwd.stats().ok >= 2);
        assert_eq!(fwd.stats().failed, 0);

        fwd.close().await;
        up_task.abort();
    }

    #[tokio::test]
    async fn forwarder_relays_http_and_connect_to_socks5_upstream_with_remote_dns() {
        let (up_port, up_task) = spawn_mock_socks5_upstream(Some("bob")).await;
        let upstream = parse_proxy_line(&format!("socks5://bob:pw@127.0.0.1:{up_port}")).unwrap();
        let fwd = Forwarder::start(upstream).await.unwrap();

        let mut s = TcpStream::connect(fwd.address()).await.unwrap();
        s.write_all(b"GET http://remote-only.example/test HTTP/1.1\r\nHost: remote-only.example\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).await.unwrap();
        assert!(resp.contains("socks5-http-ok"), "resp={resp}");

        let mut tun = crate::check::open_tunnel(fwd.port(), "remote-only.example", 443)
            .await
            .unwrap();
        tun.write_all(b"socks-tun").await.unwrap();
        let mut echo = [0u8; 9];
        tun.read_exact(&mut echo).await.unwrap();
        assert_eq!(&echo, b"socks-tun");

        fwd.close().await;
        up_task.abort();
    }

    #[tokio::test]
    async fn forwarder_fails_closed_with_502_when_upstream_is_down() {
        // Bind and immediately drop a listener to get an unused closed port.
        let dead_port = {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            l.local_addr().unwrap().port()
        };
        let upstream = parse_proxy_line(&format!("http://127.0.0.1:{dead_port}")).unwrap();
        let fwd = Forwarder::start(upstream).await.unwrap();

        // Plain HTTP must return 502 Bad Gateway.
        let mut s = TcpStream::connect(fwd.address()).await.unwrap();
        s.write_all(b"GET http://example.com/ HTTP/1.1\r\nHost: example.com\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 502"), "expected 502, got: {resp}");

        // CONNECT must fail with 502 Bad Gateway.
        let err = crate::check::open_tunnel(fwd.port(), "example.com", 443)
            .await
            .unwrap_err();
        assert!(err.message.contains("502"), "err={}", err.message);

        let st = fwd.stats();
        assert_eq!(st.ok, 0);
        assert_eq!(st.failed, 2);
        assert!(st.last_error.is_some());

        fwd.close().await;
    }
}
