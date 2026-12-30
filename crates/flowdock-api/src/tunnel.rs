use flowdock_domain::RemoteState;
use regex::Regex;
use rustls::pki_types::ServerName;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio_rustls::TlsConnector;

pub const CLOUDFLARED_VERSION: &str = "2026.10.7";
pub const SELFCHECK_HEADER: &str = "x-flowdock-selfcheck";

static TRY_CLOUDFLARE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"https://[a-z0-9-]+\.trycloudflare\.com").unwrap()
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelBinary {
    pub url: String,
    pub sha256: String,
    pub file: String,
}

/// Official macOS `cloudflared` release assets metadata for `darwin-arm64` and `darwin-x64`.
pub fn tunnel_binary_for(os: &str, arch: &str) -> Option<TunnelBinary> {
    match (os, arch) {
        ("macos" | "darwin", "aarch64" | "arm64") => Some(TunnelBinary {
            url: format!(
                "https://github.com/cloudflare/cloudflared/releases/download/{CLOUDFLARED_VERSION}/cloudflared-darwin-arm64.tgz"
            ),
            sha256: String::new(),
            file: "cloudflared".into(),
        }),
        ("macos" | "darwin", "x86_64" | "x64") => Some(TunnelBinary {
            url: format!(
                "https://github.com/cloudflare/cloudflared/releases/download/{CLOUDFLARED_VERSION}/cloudflared-darwin-amd64.tgz"
            ),
            sha256: String::new(),
            file: "cloudflared".into(),
        }),
        _ => None,
    }
}

/// Resolves an installed `cloudflared` binary from `FLOWDOCK_CLOUDFLARED_PATH`, `data_dir/bin/`,
/// Homebrew standard locations, or `PATH`.
pub fn resolve_cloudflared_binary(data_dir: &Path) -> Option<PathBuf> {
    if let Ok(p) = std::env::var("FLOWDOCK_CLOUDFLARED_PATH")
        && !p.trim().is_empty()
    {
        let pb = PathBuf::from(p.trim());
        if pb.is_file() {
            return Some(pb);
        }
    }
    let candidates = [
        data_dir.join("bin").join("cloudflared"),
        PathBuf::from("/opt/homebrew/bin/cloudflared"),
        PathBuf::from("/usr/local/bin/cloudflared"),
    ];
    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let p = dir.join("cloudflared");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Allowlisted environment for `cloudflared` child process.
/// `TUNNEL_TOKEN` is passed ONLY via this env map (never via CLI args).
pub fn child_env(token: Option<&str>) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for key in ["PATH", "HOME", "TMPDIR", "LANG", "USER"] {
        if let Ok(val) = std::env::var(key) {
            env.insert(key.to_string(), val);
        }
    }
    if let Some(tok) = token {
        env.insert("TUNNEL_TOKEN".to_string(), tok.to_string());
    }
    env
}

/// Compute lowercase hex SHA-256 of a file on disk.
pub async fn sha256_file(path: &Path) -> std::io::Result<String> {
    let bytes = tokio::fs::read(path).await?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

/// Verify `cloudflared` binary exists and matches expected SHA-256 checksum (rejects empty/all-zero hashes).
pub async fn verify_binary_checksum(path: &Path, expected_hex: &str) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!("cloudflared binary not found at {}", path.display()));
    }
    if expected_hex.len() != 64 || expected_hex.chars().all(|c| c == '0') {
        return Err("Invalid expected SHA-256 digest".into());
    }
    let actual = sha256_file(path)
        .await
        .map_err(|e| format!("Failed to read cloudflared binary: {e}"))?;
    if !actual.eq_ignore_ascii_case(expected_hex) {
        return Err(format!(
            "cloudflared SHA-256 mismatch: expected {expected_hex}, got {actual}"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelRunMode {
    Quick,
    Named { hostname: String, token: String },
}

#[derive(Debug, Clone)]
pub struct TunnelRunConfig {
    pub mode: TunnelRunMode,
    pub origin_port: u16,
    pub binary_path: PathBuf,
    pub expected_sha256: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct TunnelStatus {
    pub state: RemoteState,
    pub url: Option<String>,
    pub error: Option<String>,
    pub attempt: u32,
}

pub struct TunnelManager {
    instance_id: String,
    self_check_token: String,
    status: Arc<Mutex<TunnelStatus>>,
    child: Arc<Mutex<Option<Child>>>,
}

impl TunnelManager {
    pub fn new(instance_id: String, self_check_token: String) -> Arc<Self> {
        Arc::new(Self {
            instance_id,
            self_check_token,
            status: Arc::new(Mutex::new(TunnelStatus::default())),
            child: Arc::new(Mutex::new(None)),
        })
    }

    pub fn status(&self) -> TunnelStatus {
        self.status.lock().unwrap().clone()
    }

    pub async fn start(&self, cfg: TunnelRunConfig) -> Result<(), String> {
        self.start_with_host_hook(cfg, None).await
    }

    pub async fn start_with_host_hook(
        &self,
        cfg: TunnelRunConfig,
        on_public_host: Option<Arc<dyn Fn(String) + Send + Sync>>,
    ) -> Result<(), String> {
        self.stop().await;

        if let Some(expected) = cfg.expected_sha256.as_deref()
            && !expected.is_empty()
        {
            if let Err(err) = verify_binary_checksum(&cfg.binary_path, expected).await {
                let mut st = self.status.lock().unwrap();
                st.state = RemoteState::Error;
                st.error = Some(err.clone());
                return Err(err);
            }
        } else if !cfg.binary_path.is_file() {
            let err = format!(
                "cloudflared binary not found at {}; install via `brew install cloudflared`",
                cfg.binary_path.display()
            );
            let mut st = self.status.lock().unwrap();
            st.state = RemoteState::Error;
            st.error = Some(err.clone());
            return Err(err);
        }

        {
            let mut st = self.status.lock().unwrap();
            st.state = RemoteState::Starting;
            st.error = None;
            st.attempt += 1;
        }

        let origin_url = format!("http://127.0.0.1:{}", cfg.origin_port);
        let (args, env_map, initial_url) = match &cfg.mode {
            TunnelRunMode::Quick => (
                vec![
                    "tunnel".to_string(),
                    "--no-autoupdate".to_string(),
                    "--url".to_string(),
                    origin_url,
                ],
                child_env(None),
                None,
            ),
            TunnelRunMode::Named { hostname, token } => (
                vec![
                    "tunnel".to_string(),
                    "--no-autoupdate".to_string(),
                    "run".to_string(),
                    "--url".to_string(),
                    origin_url,
                ],
                child_env(Some(token)),
                Some(format!("https://{hostname}")),
            ),
        };

        let mut cmd = Command::new(&cfg.binary_path);
        cmd.args(&args)
            .env_clear()
            .envs(&env_map)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());

        let mut spawned = cmd.spawn().map_err(|e| {
            let msg = format!("Failed to spawn cloudflared: {e}");
            let mut st = self.status.lock().unwrap();
            st.state = RemoteState::Error;
            st.error = Some(msg.clone());
            msg
        })?;

        let stderr = spawned.stderr.take();
        *self.child.lock().unwrap() = Some(spawned);

        if let Some(url) = initial_url.clone() {
            let mut st = self.status.lock().unwrap();
            st.url = Some(url.clone());
            st.state = RemoteState::Verifying;
            drop(st);
            if let Some(ref hook) = on_public_host
                && let Ok(parsed) = url::Url::parse(&url)
                && let Some(host) = parsed.host_str()
            {
                hook(host.to_string());
            }
            let status_ref = Arc::clone(&self.status);
            let instance_id = self.instance_id.clone();
            let self_check_token = self.self_check_token.clone();
            tokio::spawn(async move {
                verify_with_retries(&status_ref, &instance_id, &self_check_token, &url).await;
            });
        }

        if let Some(err_pipe) = stderr {
            let status_ref = Arc::clone(&self.status);
            let instance_id = self.instance_id.clone();
            let self_check_token = self.self_check_token.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(err_pipe).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(m) = TRY_CLOUDFLARE_RE.find(&line) {
                        let url = m.as_str().to_string();
                        let should_verify = {
                            let mut st = status_ref.lock().unwrap();
                            if st.url.is_none() {
                                st.url = Some(url.clone());
                                st.state = RemoteState::Verifying;
                                true
                            } else {
                                false
                            }
                        };
                        if should_verify {
                            if let Some(ref hook) = on_public_host
                                && let Ok(parsed) = url::Url::parse(&url)
                                && let Some(host) = parsed.host_str()
                            {
                                hook(host.to_string());
                            }
                            verify_with_retries(&status_ref, &instance_id, &self_check_token, &url)
                                .await;
                        }
                    }
                }
            });
        }

        Ok(())
    }

    /// Perform public `/v1/health` check against `public_base_url` expecting `instance_id`.
    pub async fn check_public_health(&self, public_base_url: &str) -> Result<(), String> {
        check_health_once(&self.status, &self.instance_id, &self.self_check_token, public_base_url).await
    }

    pub async fn stop(&self) {
        let child = self.child.lock().unwrap().take();
        if let Some(mut c) = child {
            let _ = c.kill().await;
            let _ = c.wait().await;
        }
        let mut st = self.status.lock().unwrap();
        st.state = RemoteState::Off;
        st.url = None;
    }
}

async fn verify_with_retries(
    status: &Arc<Mutex<TunnelStatus>>,
    instance_id: &str,
    self_check_token: &str,
    url: &str,
) {
    let mut last_err = String::from("Public health check did not complete");
    for _ in 0..8 {
        if status.lock().unwrap().state == RemoteState::Off {
            return;
        }
        match check_health_once(status, instance_id, self_check_token, url).await {
            Ok(()) => return,
            Err(e) => last_err = e,
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    let mut st = status.lock().unwrap();
    if st.state != RemoteState::Off {
        st.state = RemoteState::Error;
        st.error = Some(last_err);
    }
}

async fn check_health_once(
    status: &Arc<Mutex<TunnelStatus>>,
    instance_id: &str,
    self_check_token: &str,
    public_base_url: &str,
) -> Result<(), String> {
    let parsed =
        url::Url::parse(public_base_url).map_err(|e| format!("Invalid public URL: {e}"))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| "Missing host in public URL".to_string())?
        .to_string();
    let port = parsed.port_or_known_default().unwrap_or(443);

    let req = format!(
        "GET /v1/health HTTP/1.1\r\nHost: {host}\r\n{SELFCHECK_HEADER}: {self_check_token}\r\nConnection: close\r\n\r\n"
    );

    let body_bytes = match parsed.scheme() {
        "http" => {
            let mut stream = tokio::time::timeout(
                std::time::Duration::from_secs(8),
                tokio::net::TcpStream::connect((host.as_str(), port)),
            )
            .await
            .map_err(|_| "Health connect timed out".to_string())?
            .map_err(|e| format!("Health connect failed: {e}"))?;
            stream
                .write_all(req.as_bytes())
                .await
                .map_err(|e| format!("Health write failed: {e}"))?;
            let mut buf = Vec::new();
            tokio::time::timeout(std::time::Duration::from_secs(8), stream.read_to_end(&mut buf))
                .await
                .map_err(|_| "Health read timed out".to_string())?
                .map_err(|e| format!("Health read failed: {e}"))?;
            buf
        }
        "https" => {
            let roots = rustls::RootCertStore::from_iter(
                webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
            );
            let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("TLS config error: {e}"))?
            .with_root_certificates(roots)
            .with_no_client_auth();
            cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
            let connector = TlsConnector::from(Arc::new(cfg));
            let sni = ServerName::try_from(host.clone())
                .map_err(|_| format!("Invalid TLS host '{host}'"))?;
            let tcp = tokio::time::timeout(
                std::time::Duration::from_secs(8),
                tokio::net::TcpStream::connect((host.as_str(), port)),
            )
            .await
            .map_err(|_| "TLS connect timed out".to_string())?
            .map_err(|e| format!("Health connect failed: {e}"))?;
            let mut tls_stream = tokio::time::timeout(
                std::time::Duration::from_secs(8),
                connector.connect(sni, tcp),
            )
            .await
            .map_err(|_| "TLS handshake timed out".to_string())?
            .map_err(|e| format!("TLS handshake failed: {e}"))?;
            tls_stream
                .write_all(req.as_bytes())
                .await
                .map_err(|e| format!("TLS write failed: {e}"))?;
            let mut buf = Vec::new();
            tokio::time::timeout(
                std::time::Duration::from_secs(8),
                tls_stream.read_to_end(&mut buf),
            )
            .await
            .map_err(|_| "TLS read timed out".to_string())?
            .map_err(|e| format!("TLS read failed: {e}"))?;
            buf
        }
        other => return Err(format!("Unsupported URL scheme '{other}'")),
    };

    let text = String::from_utf8_lossy(&body_bytes);
    let (_, raw_body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "Malformed HTTP response".to_string())?;
    let json_part = raw_body.trim();
    let json_slice = if let Some(start) = json_part.find('{')
        && let Some(end) = json_part.rfind('}')
        && end >= start
    {
        &json_part[start..=end]
    } else {
        json_part
    };
    let val: serde_json::Value =
        serde_json::from_str(json_slice).map_err(|e| format!("Invalid health JSON: {e}"))?;
    if val.get("ok").and_then(|v| v.as_bool()) == Some(true)
        && val.get("instance").and_then(|v| v.as_str()) == Some(instance_id)
    {
        let mut st = status.lock().unwrap();
        st.state = RemoteState::Online;
        st.error = None;
        Ok(())
    } else {
        Err("Health response instance mismatch".into())
    }
}
