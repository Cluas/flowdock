use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use flowdock_domain::{sniff_media, FlowDockError, FlowKind};
use rustls::pki_types::ServerName;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadVia {
    H1,
    H2,
    Curl,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadResult {
    pub kind: FlowKind,
    pub ext: &'static str,
    pub mime: &'static str,
    pub file: PathBuf,
    pub bytes: u64,
    pub sha256: String,
    pub via: Option<DownloadVia>,
}

#[derive(Debug, Clone, Copy)]
pub struct DownloadOptions {
    /// Loopback forwarder port for the profile, or `None` for a direct profile.
    pub proxy_port: Option<u16>,
    pub max_bytes: u64,
    pub timeout_ms: u64,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            proxy_port: None,
            max_bytes: 1024 * 1024 * 1024,
            timeout_ms: 30_000,
        }
    }
}

/// Only Google's media hosts over HTTPS (no userinfo, default port 443) are permitted.
pub fn is_allowed_media_url(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else {
        return false;
    };
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    if u.port().is_some_and(|p| p != 443) {
        return false;
    }
    let Some(host) = u.host_str() else {
        return false;
    };
    let h = host.to_ascii_lowercase();
    let is_lh_google = h
        .strip_prefix("lh")
        .and_then(|rest| rest.strip_suffix(".google.com"))
        .is_some_and(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()));
    h == "flow-content.google"
        || h.ends_with(".googleusercontent.com")
        || is_lh_google
        || h == "storage.googleapis.com"
        || (h == "flow.google.com" && u.path().starts_with("/asb/"))
}

fn tls_config(alpn: &[&[u8]]) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("valid default TLS versions")
    .with_root_certificates(roots)
    .with_no_client_auth();
    cfg.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Arc::new(cfg)
}

struct RawHttpResponse {
    status: u16,
    location: Option<String>,
    declared_len: Option<u64>,
    body: Vec<u8>,
}

async fn connect_tcp(
    host: &str,
    port: u16,
    proxy_port: Option<u16>,
    timeout: Duration,
) -> Result<TcpStream, FlowDockError> {
    match proxy_port {
        Some(fwd) => tokio::time::timeout(timeout, flowdock_proxy::open_tunnel(fwd, host, port))
            .await
            .map_err(|_| FlowDockError::proxy("Download proxy tunnel timed out"))?,
        None => tokio::time::timeout(timeout, TcpStream::connect((host, port)))
            .await
            .map_err(|_| FlowDockError::flow("Download connection timed out"))?
            .map_err(|e| FlowDockError::flow(format!("Download connection failed: {e}"))),
    }
}

async fn read_h1_response<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    url: &url::Url,
    max_bytes: u64,
    timeout: Duration,
) -> Result<RawHttpResponse, FlowDockError> {
    let host = url
        .host_str()
        .ok_or_else(|| FlowDockError::validation("Missing host in download URL"))?;
    let path_q = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    let req = format!(
        "GET {path_q} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: FlowDock\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    );
    tokio::time::timeout(timeout, stream.write_all(req.as_bytes()))
        .await
        .map_err(|_| FlowDockError::flow("Download request timed out"))?
        .map_err(|e| FlowDockError::flow(format!("Download write failed: {e}")))?;

    // Read headers until \r\n\r\n
    let mut head_buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    loop {
        let n = tokio::time::timeout(timeout, stream.read(&mut byte))
            .await
            .map_err(|_| FlowDockError::flow("Download response header timed out"))?
            .map_err(|e| FlowDockError::flow(format!("Download header read failed: {e}")))?;
        if n == 0 {
            return Err(FlowDockError::flow("Connection closed before HTTP headers"));
        }
        head_buf.push(byte[0]);
        if head_buf.ends_with(b"\r\n\r\n") {
            break;
        }
        if head_buf.len() > 32 * 1024 {
            return Err(FlowDockError::flow("HTTP response headers too large"));
        }
    }

    let head = String::from_utf8_lossy(&head_buf);
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);

    let mut location = None;
    let mut declared_len = None;
    let mut is_chunked = false;
    for line in head.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match key.as_str() {
                "location" => location = Some(val.to_string()),
                "content-length" => declared_len = val.parse::<u64>().ok(),
                "transfer-encoding" if val.to_ascii_lowercase().contains("chunked") => {
                    is_chunked = true;
                }
                _ => {}
            }
        }
    }

    if status != 200 {
        return Ok(RawHttpResponse {
            status,
            location,
            declared_len,
            body: Vec::new(),
        });
    }
    if declared_len.is_some_and(|len| len > max_bytes) {
        return Err(FlowDockError::flow("Media file exceeds size limit"));
    }

    let mut raw_body = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    if is_chunked || declared_len != Some(0) {
        loop {
            if !is_chunked && declared_len.is_some_and(|len| raw_body.len() as u64 >= len) {
                break;
            }
            let read_res = tokio::time::timeout(timeout, stream.read(&mut chunk))
                .await
                .map_err(|_| FlowDockError::flow("Download body read timed out"))?;
            match read_res {
                Ok(0) => break,
                Ok(n) => {
                    if (raw_body.len() + n) as u64 > max_bytes {
                        return Err(FlowDockError::flow(
                            "Media download exceeded max byte limit",
                        ));
                    }
                    raw_body.extend_from_slice(&chunk[..n]);
                }
                Err(e) => {
                    if !is_chunked && declared_len.is_some_and(|len| raw_body.len() as u64 >= len) {
                        break;
                    }
                    return Err(FlowDockError::flow(format!(
                        "Download body read failed: {e}"
                    )));
                }
            }
        }
    }
    if !is_chunked && let Some(len) = declared_len {
        raw_body.truncate(len as usize);
    }

    let body = if is_chunked {
        decode_chunked(&raw_body)?
    } else {
        raw_body
    };

    Ok(RawHttpResponse {
        status,
        location,
        declared_len,
        body,
    })
}

fn decode_chunked(mut input: &[u8]) -> Result<Vec<u8>, FlowDockError> {
    let mut out = Vec::new();
    loop {
        let Some(pos) = input.windows(2).position(|w| w == b"\r\n") else {
            return Err(FlowDockError::flow("Malformed chunked media response"));
        };
        let size_str = std::str::from_utf8(&input[..pos])
            .map_err(|_| FlowDockError::flow("Invalid chunk size"))?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16)
            .map_err(|_| FlowDockError::flow("Invalid chunk hex length"))?;
        input = &input[pos + 2..];
        if size == 0 {
            break;
        }
        if input.len() < size + 2 {
            return Err(FlowDockError::flow("Truncated chunked media body"));
        }
        out.extend_from_slice(&input[..size]);
        input = &input[size + 2..];
    }
    Ok(out)
}

async fn fetch_h1(url: &url::Url, opts: DownloadOptions) -> Result<RawHttpResponse, FlowDockError> {
    let timeout = Duration::from_millis(opts.timeout_ms);
    let host = url
        .host_str()
        .ok_or_else(|| FlowDockError::validation("Missing host"))?;
    let port = url.port_or_known_default().unwrap_or(443);
    let tcp = connect_tcp(host, port, opts.proxy_port, timeout).await?;
    let connector = TlsConnector::from(tls_config(&[b"http/1.1"]));
    let server_name = ServerName::try_from(host.to_string())
        .map_err(|_| FlowDockError::validation("Invalid TLS hostname"))?;
    let mut tls = tokio::time::timeout(timeout, connector.connect(server_name, tcp))
        .await
        .map_err(|_| FlowDockError::flow("TLS handshake timed out"))?
        .map_err(|e| FlowDockError::flow(format!("TLS handshake failed: {e}")))?;
    read_h1_response(&mut tls, url, opts.max_bytes, timeout).await
}

async fn fetch_h2(url: &url::Url, opts: DownloadOptions) -> Result<RawHttpResponse, FlowDockError> {
    let timeout = Duration::from_millis(opts.timeout_ms);
    let host = url
        .host_str()
        .ok_or_else(|| FlowDockError::validation("Missing host"))?;
    let port = url.port_or_known_default().unwrap_or(443);
    let tcp = connect_tcp(host, port, opts.proxy_port, timeout).await?;
    let connector = TlsConnector::from(tls_config(&[b"h2"]));
    let server_name = ServerName::try_from(host.to_string())
        .map_err(|_| FlowDockError::validation("Invalid TLS hostname"))?;
    let tls = tokio::time::timeout(timeout, connector.connect(server_name, tcp))
        .await
        .map_err(|_| FlowDockError::flow("H2 TLS handshake timed out"))?
        .map_err(|e| FlowDockError::flow(format!("H2 TLS handshake failed: {e}")))?;

    if tls.get_ref().1.alpn_protocol() != Some(b"h2".as_slice()) {
        return Err(FlowDockError::flow("Media server did not negotiate HTTP/2"));
    }

    let (mut send_req, conn) = tokio::time::timeout(timeout, h2::client::handshake(tls))
        .await
        .map_err(|_| FlowDockError::flow("H2 handshake timed out"))?
        .map_err(|e| FlowDockError::flow(format!("H2 handshake failed: {e}")))?;
    let conn_task = tokio::spawn(async move {
        let _ = conn.await;
    });

    let path_q = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    let uri = format!("https://{host}{path_q}");
    let req = http::Request::builder()
        .method(http::Method::GET)
        .uri(&uri)
        .header(http::header::USER_AGENT, "FlowDock")
        .header(http::header::ACCEPT, "*/*")
        .body(())
        .map_err(|e| FlowDockError::internal(format!("Failed to build H2 request: {e}")))?;

    let res = async {
        let (resp_fut, _) = send_req
            .send_request(req, true)
            .map_err(|e| FlowDockError::flow(format!("H2 send failed: {e}")))?;
        let resp = tokio::time::timeout(timeout, resp_fut)
            .await
            .map_err(|_| FlowDockError::flow("H2 response headers timed out"))?
            .map_err(|e| FlowDockError::flow(format!("H2 response failed: {e}")))?;
        let status = resp.status().as_u16();
        let location = resp
            .headers()
            .get(http::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(ToString::to_string);
        let declared_len = resp
            .headers()
            .get(http::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());

        if status != 200 {
            return Ok(RawHttpResponse {
                status,
                location,
                declared_len,
                body: Vec::new(),
            });
        }
        if declared_len.is_some_and(|l| l > opts.max_bytes) {
            return Err(FlowDockError::flow("Media file exceeds size limit"));
        }

        let mut body_stream = resp.into_body();
        let mut body = Vec::new();
        while let Some(chunk) = tokio::time::timeout(timeout, body_stream.data())
            .await
            .map_err(|_| FlowDockError::flow("H2 body read timed out"))?
        {
            let bytes = chunk.map_err(|e| FlowDockError::flow(format!("H2 stream error: {e}")))?;
            if (body.len() + bytes.len()) as u64 > opts.max_bytes {
                return Err(FlowDockError::flow("Media download exceeded max byte limit"));
            }
            body.extend_from_slice(&bytes);
            let _ = body_stream.flow_control().release_capacity(bytes.len());
        }

        Ok(RawHttpResponse {
            status,
            location,
            declared_len,
            body,
        })
    }
    .await;

    conn_task.abort();
    res
}

async fn fetch_curl_hop(
    url: &url::Url,
    opts: DownloadOptions,
) -> Result<RawHttpResponse, FlowDockError> {
    let hdr_file = std::env::temp_dir().join(format!("flowdock-curl-hdr-{}.txt", uuid::Uuid::new_v4()));
    let body_file = std::env::temp_dir().join(format!("flowdock-curl-body-{}.bin", uuid::Uuid::new_v4()));
    let timeout_secs = (opts.timeout_ms.max(30_000) / 1000).max(30);
    let mut cmd = tokio::process::Command::new("curl");
    cmd.arg("--silent")
        .arg("--show-error")
        .arg("--proto")
        .arg("=https")
        .arg("--max-redirs")
        .arg("0")
        .arg("--connect-timeout")
        .arg(timeout_secs.to_string())
        .arg("--max-time")
        .arg((timeout_secs * 6).to_string())
        .arg("--max-filesize")
        .arg(opts.max_bytes.to_string())
        .arg("--user-agent")
        .arg("FlowDock")
        .arg("--dump-header")
        .arg(&hdr_file)
        .arg("--output")
        .arg(&body_file);
    if let Some(port) = opts.proxy_port {
        cmd.arg("--proxy").arg(format!("http://127.0.0.1:{port}"));
    }
    cmd.arg(url.as_str());

    let output = cmd.output().await.map_err(|e| {
        let _ = std::fs::remove_file(&hdr_file);
        let _ = std::fs::remove_file(&body_file);
        FlowDockError::flow(format!("curl download launch failed: {e}"))
    })?;

    let head = std::fs::read_to_string(&hdr_file).unwrap_or_default();
    let body = std::fs::read(&body_file).unwrap_or_default();
    let _ = std::fs::remove_file(&hdr_file);
    let _ = std::fs::remove_file(&body_file);

    if !output.status.success() && head.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(FlowDockError::flow(format!(
            "curl media download failed: {stderr}"
        )));
    }

    // Parse last HTTP response header block (after any proxy CONNECT 200 header).
    let mut status = 0u16;
    let mut location = None;
    let mut declared_len = None;
    for block in head.split("\r\n\r\n").filter(|b| b.starts_with("HTTP/")) {
        status = block
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        location = None;
        declared_len = None;
        for line in block.lines().skip(1) {
            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim();
                match key.as_str() {
                    "location" => location = Some(val.to_string()),
                    "content-length" => declared_len = val.parse::<u64>().ok(),
                    _ => {}
                }
            }
        }
    }

    if (body.len() as u64) > opts.max_bytes {
        return Err(FlowDockError::flow("Media download exceeded max byte limit"));
    }

    Ok(RawHttpResponse {
        status,
        location,
        declared_len,
        body: if status == 200 { body } else { Vec::new() },
    })
}

async fn fetch_following_redirects(
    start: &url::Url,
    via: DownloadVia,
    opts: DownloadOptions,
) -> Result<RawHttpResponse, FlowDockError> {
    let mut current = start.clone();
    for _ in 0..4 {
        let resp = match via {
            DownloadVia::H1 => fetch_h1(&current, opts).await?,
            DownloadVia::H2 => fetch_h2(&current, opts).await?,
            DownloadVia::Curl => fetch_curl_hop(&current, opts).await?,
        };
        if (300..400).contains(&resp.status) {
            if let Some(loc) = resp.location {
                let next = current
                    .join(&loc)
                    .map_err(|e| FlowDockError::flow(format!("Invalid redirect URL: {e}")))?;
                if !is_allowed_media_url(next.as_str()) {
                    return Err(FlowDockError::forbidden(format!(
                        "Media redirect points to a non-Google host ({}) — refused",
                        next.host_str().unwrap_or("unknown")
                    )));
                }
                current = next;
                continue;
            }
        }
        return Ok(resp);
    }
    Err(FlowDockError::flow("Too many redirects while downloading media"))
}

/// Downloads a signed Flow media URL through the profile's forwarder (or direct if unproxied),
/// verifies magic bytes with `sniff_media`, computes SHA-256, and moves atomically into the library.
pub async fn download_signed(
    raw_url: &str,
    dest_base: &Path,
    opts: DownloadOptions,
) -> Result<DownloadResult, FlowDockError> {
    if !is_allowed_media_url(raw_url) {
        return Err(FlowDockError::forbidden(
            "Media URL is not on an allowed Google host",
        ));
    }
    let parsed = url::Url::parse(raw_url)
        .map_err(|e| FlowDockError::validation(format!("Invalid media URL: {e}")))?;

    let mut last_err: Option<FlowDockError> = None;
    let mut chosen: Option<(DownloadVia, RawHttpResponse)> = None;
    for candidate in [DownloadVia::H2, DownloadVia::H1, DownloadVia::Curl] {
        match fetch_following_redirects(&parsed, candidate, opts).await {
            Ok(resp) if resp.status == 200 => {
                let complete = resp
                    .declared_len
                    .is_none_or(|declared| resp.body.len() as u64 == declared);
                if complete {
                    chosen = Some((candidate, resp));
                    break;
                }
                last_err = Some(FlowDockError::flow(format!(
                    "Incomplete media download ({}/{} bytes)",
                    resp.body.len(),
                    resp.declared_len.unwrap_or(0)
                )));
            }
            Ok(resp) if resp.status == 401 || resp.status == 403 => {
                last_err = Some(FlowDockError::flow(format!(
                    "Media download rejected with HTTP ({})",
                    resp.status
                )));
                chosen = Some((candidate, resp));
            }
            Ok(resp) => {
                chosen = Some((candidate, resp));
                break;
            }
            Err(e) => {
                if e.code == flowdock_domain::ErrorCode::Forbidden {
                    return Err(e);
                }
                last_err = Some(e);
            }
        }
    }

    let (via, resp) = match chosen {
        Some(pair) => pair,
        None => {
            return Err(last_err.unwrap_or_else(|| {
                FlowDockError::flow("Media download failed across all transports")
            }));
        }
    };

    if resp.status != 200 {
        return Err(FlowDockError::flow(format!(
            "Media download rejected with HTTP ({})",
            resp.status
        )));
    }
    if let Some(declared) = resp.declared_len {
        if resp.body.len() as u64 != declared {
            return Err(FlowDockError::flow(format!(
                "Incomplete media download ({}/{declared} bytes)",
                resp.body.len()
            )));
        }
    }

    let mut saved = save_media_bytes(&resp.body, dest_base, opts.max_bytes)?;
    saved.via = Some(via);
    Ok(saved)
}

/// Writes media bytes via a `.part` temp file, validates magic bytes with `sniff_media`,
/// computes SHA-256, and atomically renames to `<dest_base>.<ext>` (never overwriting existing files).
pub fn save_media_bytes(
    data: &[u8],
    dest_base: &Path,
    max_bytes: u64,
) -> Result<DownloadResult, FlowDockError> {
    if data.len() as u64 > max_bytes {
        return Err(FlowDockError::flow("Media file exceeds max size limit"));
    }
    let sniffed = sniff_media(data)
        .ok_or_else(|| FlowDockError::flow("Downloaded file is not a valid image or MP4 video"))?;

    if let Some(parent) = dest_base.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            FlowDockError::flow(format!(
                "Failed to create library folder {}: {e}",
                parent.display()
            ))
        })?;
    }

    let part_path = PathBuf::from(format!("{}.part", dest_base.display()));
    let mut hasher = Sha256::new();
    hasher.update(data);
    let sha256 = hex::encode(hasher.finalize());

    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&part_path)?;
        f.write_all(data)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&part_path);
        return Err(FlowDockError::flow(format!(
            "Failed to write temporary media file: {e}"
        )));
    }

    let mut final_path = PathBuf::from(format!("{}.{}", dest_base.display(), sniffed.ext));
    let mut counter = 2u32;
    while final_path.exists() {
        final_path = PathBuf::from(format!(
            "{} ({counter}).{}",
            dest_base.display(),
            sniffed.ext
        ));
        counter += 1;
    }

    if let Err(e) = std::fs::rename(&part_path, &final_path) {
        let _ = std::fs::remove_file(&part_path);
        return Err(FlowDockError::flow(format!(
            "Failed to move media file into library: {e}"
        )));
    }

    Ok(DownloadResult {
        kind: sniffed.kind,
        ext: sniffed.ext,
        mime: sniffed.mime,
        file: final_path,
        bytes: data.len() as u64,
        sha256,
        via: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_google_media_host_allowlist() {
        assert!(is_allowed_media_url(
            "https://flow-content.google/video/11111111-2222-3333-4444-555555555555?sig=abc"
        ));
        assert!(is_allowed_media_url(
            "https://lh3.googleusercontent.com/asb/token123=s0"
        ));
        assert!(is_allowed_media_url(
            "https://storage.googleapis.com/bucket/item.mp4"
        ));
        assert!(!is_allowed_media_url("http://flow-content.google/video/x"));
        assert!(!is_allowed_media_url("https://evil.com/video/x"));
        assert!(!is_allowed_media_url("https://user:pass@flow-content.google/video/x"));
        assert!(!is_allowed_media_url("https://flow-content.google:8443/video/x"));
    }

    #[test]
    fn save_media_bytes_sniffs_hashes_moves_atomically_and_rejects_html() {
        let tmp = std::env::temp_dir().join(format!("flowdock-dl-{}", uuid::Uuid::new_v4()));
        let base = tmp.join("2026-12-30/sample");

        // HTML error page is rejected and leaves no .part file behind.
        assert!(save_media_bytes(b"<!doctype html><html>error</html>", &base, 1024).is_err());
        assert!(!PathBuf::from(format!("{}.part", base.display())).exists());

        // Valid MP4 header passes sniff_media, computes SHA-256, and moves atomically.
        let mp4 = b"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp42isom";
        let r1 = save_media_bytes(mp4, &base, 1024).unwrap();
        assert_eq!(r1.kind, FlowKind::Video);
        assert_eq!(r1.ext, "mp4");
        assert_eq!(r1.bytes, mp4.len() as u64);
        assert_eq!(r1.sha256.len(), 64);
        assert!(r1.file.exists());
        assert!(!PathBuf::from(format!("{}.part", base.display())).exists());

        // Second save to same base never overwrites; appends " (2)".
        let r2 = save_media_bytes(mp4, &base, 1024).unwrap();
        assert_ne!(r1.file, r2.file);
        assert!(r2.file.to_string_lossy().ends_with("sample (2).mp4"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
