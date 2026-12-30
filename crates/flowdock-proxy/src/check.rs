use flowdock_domain::{FlowDockError, ProxyCheck, Result, host_port};
use rustls::pki_types::ServerName;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RESPONSE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpEndpoint {
    pub host: String,
    pub port: u16,
    pub path: String,
    pub use_tls: bool,
}

pub fn default_endpoints() -> Vec<IpEndpoint> {
    vec![
        IpEndpoint {
            host: "ipwho.is".to_string(),
            port: 443,
            path: "/?fields=success,ip,country_code,city,timezone".to_string(),
            use_tls: true,
        },
        IpEndpoint {
            host: "ipinfo.io".to_string(),
            port: 443,
            path: "/json".to_string(),
            use_tls: true,
        },
    ]
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Opens a TCP tunnel to `target_host:target_port` via HTTP `CONNECT` through the local forwarder
/// listening on `127.0.0.1:<local_forwarder_port>`.
pub async fn open_tunnel(
    local_forwarder_port: u16,
    target_host: &str,
    target_port: u16,
) -> Result<TcpStream> {
    let mut stream = TcpStream::connect(("127.0.0.1", local_forwarder_port))
        .await
        .map_err(|e| FlowDockError::proxy(format!("Failed to connect to local forwarder: {e}")))?;

    let target = host_port(target_host, target_port);
    let req = format!(
        "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\nProxy-Connection: Keep-Alive\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| FlowDockError::proxy(format!("Failed to write CONNECT request: {e}")))?;

    // Read byte-by-byte until `\r\n\r\n` so no post-CONNECT payload bytes are consumed.
    let mut buf = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    loop {
        let n = stream
            .read(&mut byte)
            .await
            .map_err(|e| FlowDockError::proxy(format!("Failed reading CONNECT response: {e}")))?;
        if n == 0 {
            return Err(FlowDockError::proxy(
                "Local forwarder closed connection during CONNECT",
            ));
        }
        buf.push(byte[0]);
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
        if buf.len() > 16 * 1024 {
            return Err(FlowDockError::proxy("CONNECT response header too large"));
        }
    }

    let head = String::from_utf8_lossy(&buf);
    let status_line = head.lines().next().unwrap_or("").trim();
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok());

    match code {
        Some(200) => Ok(stream),
        Some(c) => Err(FlowDockError::proxy(format!(
            "Proxy tunnel rejected with HTTP {c}"
        ))),
        None => Err(FlowDockError::proxy(format!(
            "Invalid CONNECT response: {status_line}"
        ))),
    }
}

fn default_tls_config() -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .expect("valid default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth(),
    )
}

async fn http_get_json<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    ep: &IpEndpoint,
) -> std::result::Result<Value, String> {
    let host_header = if (ep.use_tls && ep.port == 443) || (!ep.use_tls && ep.port == 80) {
        ep.host.clone()
    } else {
        host_port(&ep.host, ep.port)
    };
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {host_header}\r\nAccept: application/json\r\nUser-Agent: FlowDock-ProxyCheck/1.0\r\nConnection: close\r\n\r\n",
        ep.path
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| format!("HTTP request write failed: {e}"))?;

    let mut raw = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    loop {
        let n = stream
            .read(&mut chunk)
            .await
            .map_err(|e| format!("HTTP response read failed: {e}"))?;
        if n == 0 {
            break;
        }
        if raw.len() + n > MAX_RESPONSE_BYTES {
            return Err("IP probe response exceeded 64 KiB".to_string());
        }
        raw.extend_from_slice(&chunk[..n]);
    }

    let split_pos = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "Malformed HTTP response from IP endpoint".to_string())?;
    let head = String::from_utf8_lossy(&raw[..split_pos]);
    let status_line = head.lines().next().unwrap_or("");
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    if !(200..300).contains(&code) {
        return Err(format!("HTTP {code}"));
    }

    let mut body = &raw[split_pos + 4..];
    let is_chunked = head
        .lines()
        .any(|l| l.to_ascii_lowercase().contains("transfer-encoding: chunked"));
    let decoded;
    if is_chunked {
        decoded = decode_chunked(body)?;
        body = &decoded;
    }

    serde_json::from_slice(body).map_err(|e| format!("Invalid JSON: {e}"))
}

fn decode_chunked(mut input: &[u8]) -> std::result::Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let Some(pos) = input.windows(2).position(|w| w == b"\r\n") else {
            return Err("Malformed chunked encoding".to_string());
        };
        let size_str = std::str::from_utf8(&input[..pos])
            .map_err(|_| "Invalid chunk size".to_string())?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16)
            .map_err(|_| format!("Invalid chunk hex size: {size_str}"))?;
        input = &input[pos + 2..];
        if size == 0 {
            break;
        }
        if input.len() < size + 2 {
            return Err("Truncated chunked body".to_string());
        }
        out.extend_from_slice(&input[..size]);
        input = &input[size + 2..];
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedGeo {
    ip: String,
    country_code: Option<String>,
    city: Option<String>,
    timezone: Option<String>,
}

fn non_empty_str(v: Option<&Value>) -> Option<String> {
    v.and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_geo_json(val: &Value) -> Option<ParsedGeo> {
    if val.get("success").and_then(|v| v.as_bool()) == Some(false) {
        return None;
    }
    if val.get("status").and_then(|v| v.as_str()) == Some("fail") {
        return None;
    }
    let ip = non_empty_str(val.get("ip").or_else(|| val.get("query")))?;
    let country_code = non_empty_str(
        val.get("country_code")
            .or_else(|| val.get("countryCode"))
            .or_else(|| val.get("country")),
    )
    .map(|c| c.to_ascii_uppercase());
    let city = non_empty_str(val.get("city"));
    let timezone = non_empty_str(
        val.get("timezone")
            .and_then(|tz| tz.get("id").or(Some(tz))),
    );
    Some(ParsedGeo {
        ip,
        country_code,
        city,
        timezone,
    })
}

pub async fn check_through_forwarder(port: u16) -> ProxyCheck {
    check_through_forwarder_with(port, &default_endpoints(), None, DEFAULT_TIMEOUT).await
}

pub async fn check_through_forwarder_with(
    port: u16,
    endpoints: &[IpEndpoint],
    tls_config: Option<Arc<rustls::ClientConfig>>,
    timeout: Duration,
) -> ProxyCheck {
    let checked_at = now_ms();
    let tls_cfg = tls_config.unwrap_or_else(default_tls_config);
    let connector = TlsConnector::from(tls_cfg);
    let mut last_error = "No IP endpoints configured".to_string();

    for ep in endpoints {
        let t0 = Instant::now();
        let tunnel_fut = open_tunnel(port, &ep.host, ep.port);
        let tcp = match tokio::time::timeout(timeout, tunnel_fut).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                return ProxyCheck {
                    ok: false,
                    checked_at,
                    ip: None,
                    country: None,
                    country_code: None,
                    city: None,
                    timezone: None,
                    latency_ms: None,
                    error: Some(e.message),
                };
            }
            Err(_) => {
                return ProxyCheck {
                    ok: false,
                    checked_at,
                    ip: None,
                    country: None,
                    country_code: None,
                    city: None,
                    timezone: None,
                    latency_ms: None,
                    error: Some("Proxy tunnel timed out".to_string()),
                };
            }
        };
        let latency_ms = t0.elapsed().as_millis() as u64;

        let json_res = tokio::time::timeout(timeout, async {
            if ep.use_tls {
                let server_name = ServerName::try_from(ep.host.clone())
                    .map_err(|_| format!("Invalid TLS host '{}'", ep.host))?;
                let mut tls_stream = connector
                    .connect(server_name, tcp)
                    .await
                    .map_err(|e| format!("TLS handshake failed: {e}"))?;
                http_get_json(&mut tls_stream, ep).await
            } else {
                let mut plain_stream = tcp;
                http_get_json(&mut plain_stream, ep).await
            }
        })
        .await;

        match json_res {
            Ok(Ok(val)) => {
                if let Some(geo) = parse_geo_json(&val) {
                    return ProxyCheck {
                        ok: true,
                        checked_at,
                        ip: Some(geo.ip),
                        country: geo.country_code.clone(),
                        country_code: geo.country_code,
                        city: geo.city,
                        timezone: geo.timezone,
                        latency_ms: Some(latency_ms),
                        error: None,
                    };
                }
                last_error = format!("{}: missing IP in response", ep.host);
            }
            Ok(Err(e)) => {
                last_error = format!("{}: {e}", ep.host);
            }
            Err(_) => {
                last_error = format!("{}: request timed out", ep.host);
            }
        }
    }

    ProxyCheck {
        ok: false,
        checked_at,
        ip: None,
        country: None,
        country_code: None,
        city: None,
        timezone: None,
        latency_ms: None,
        error: Some(last_error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forwarder::Forwarder;
    use flowdock_domain::parse_proxy_line;
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn check_through_forwarder_parses_mock_geo_endpoint() {
        // Mock HTTP upstream that handles CONNECT by serving a JSON geo response directly over the tunnel.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_port = listener.local_addr().unwrap().port();
        let up_task = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(&mut sock);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            sock.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .unwrap();

            let mut reader = BufReader::new(&mut sock);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).await.unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let body = r#"{"success":true,"ip":"203.0.113.42","country_code":"jp","city":"Tokyo","timezone":{"id":"Asia/Tokyo"}}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
        });

        let upstream = parse_proxy_line(&format!("http://127.0.0.1:{up_port}")).unwrap();
        let fwd = Forwarder::start(upstream).await.unwrap();

        let eps = vec![IpEndpoint {
            host: "mock-ip.local".to_string(),
            port: 80,
            path: "/json".to_string(),
            use_tls: false,
        }];
        let res = check_through_forwarder_with(fwd.port(), &eps, None, Duration::from_secs(5)).await;
        assert!(res.ok, "expected ok, got err={:?}", res.error);
        assert_eq!(res.ip.as_deref(), Some("203.0.113.42"));
        assert_eq!(res.country_code.as_deref(), Some("JP"));
        assert_eq!(res.city.as_deref(), Some("Tokyo"));
        assert_eq!(res.timezone.as_deref(), Some("Asia/Tokyo"));
        assert!(res.latency_ms.is_some());

        fwd.close().await;
        up_task.abort();
    }
}
