use std::collections::HashMap;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flowdock_domain::FlowDockError;
use serde_json::{json, Value};
use thiserror::Error;
use tokio::io::unix::AsyncFd;
use tokio::process::Child;
use tokio::sync::{broadcast, mpsc, oneshot};

/// Maximum single NUL-delimited CDP message size (64 MiB).
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
pub const DEFAULT_TIMEOUT_MS: u64 = 15_000;

#[derive(Debug, Clone, PartialEq)]
pub struct CdpEvent {
    pub method: String,
    pub params: Value,
    pub session_id: Option<String>,
}

#[derive(Debug, Error, Clone)]
#[error("{message}")]
pub struct CdpError {
    pub message: String,
    pub code: Option<i64>,
}

impl CdpError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
        }
    }

    pub fn with_code(message: impl Into<String>, code: Option<i64>) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

impl From<CdpError> for FlowDockError {
    fn from(err: CdpError) -> Self {
        FlowDockError::chrome(err.message)
    }
}

struct PendingEntry {
    method: String,
    tx: oneshot::Sender<Result<Value, CdpError>>,
}

struct PipeState {
    pending: HashMap<u64, PendingEntry>,
    closed_with: Option<CdpError>,
}

/// Minimal Chrome DevTools Protocol client over POSIX `--remote-debugging-pipe`
/// (fd 3 = Chrome reads our commands, fd 4 = Chrome writes replies/events; NUL-delimited JSON).
#[derive(Clone)]
pub struct CdpPipe {
    seq: Arc<AtomicU64>,
    state: Arc<Mutex<PipeState>>,
    write_tx: mpsc::UnboundedSender<Vec<u8>>,
    events_tx: broadcast::Sender<CdpEvent>,
    default_timeout: Duration,
}

fn create_unix_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as libc::c_int; 2];
    let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    // Set FD_CLOEXEC by default on both ends; pre_exec will clear it on dup2'd fd 3 and fd 4.
    unsafe {
        libc::fcntl(fds[0], libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(fds[1], libc::F_SETFD, libc::FD_CLOEXEC);
        Ok((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])))
    }
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

async fn write_all_fd(async_fd: &AsyncFd<OwnedFd>, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        let mut guard = async_fd.writable().await?;
        let raw = async_fd.as_raw_fd();
        let n = unsafe { libc::write(raw, data.as_ptr().cast(), data.len()) };
        if n > 0 {
            data = &data[n as usize..];
        } else if n == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "pipe closed"));
        } else {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::WouldBlock {
                guard.clear_ready();
            } else if err.kind() == io::ErrorKind::Interrupted {
                continue;
            } else {
                return Err(err);
            }
        }
    }
    Ok(())
}

async fn read_some_fd(async_fd: &AsyncFd<OwnedFd>, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        let mut guard = async_fd.readable().await?;
        let raw = async_fd.as_raw_fd();
        let n = unsafe { libc::read(raw, buf.as_mut_ptr().cast(), buf.len()) };
        if n >= 0 {
            return Ok(n as usize);
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::WouldBlock {
            guard.clear_ready();
        } else if err.kind() == io::ErrorKind::Interrupted {
            continue;
        } else {
            return Err(err);
        }
    }
}

static CDP_SPAWN_LOCK: Mutex<()> = Mutex::new(());

/// Spawns a child process with Chrome's `--remote-debugging-pipe` wired to POSIX FD 3 (read) and FD 4 (write).
pub fn spawn_with_cdp_pipe(
    program: &Path,
    args: &[String],
    extra_env: Option<&HashMap<String, String>>,
    default_timeout_ms: u64,
) -> Result<(Child, CdpPipe), FlowDockError> {
    // Serialize pipe creation + spawn on macOS so no concurrent thread forks between
    // `libc::pipe()` and `fcntl(FD_CLOEXEC)`, preventing FD inheritance races.
    let _spawn_guard = CDP_SPAWN_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (to_chrome_read, to_chrome_write) = create_unix_pipe()
        .map_err(|e| FlowDockError::chrome(format!("Failed to create CDP write pipe: {e}")))?;
    let (from_chrome_read, from_chrome_write) = create_unix_pipe()
        .map_err(|e| FlowDockError::chrome(format!("Failed to create CDP read pipe: {e}")))?;

    let child_in_fd = to_chrome_read.as_raw_fd();
    let child_out_fd = from_chrome_write.as_raw_fd();
    let parent_out_fd = to_chrome_write.as_raw_fd();
    let parent_in_fd = from_chrome_read.as_raw_fd();

    let mut std_cmd = std::process::Command::new(program);
    std_cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    if let Some(env_map) = extra_env {
        for (k, v) in env_map {
            std_cmd.env(k, v);
        }
    }

    // SAFETY: pre_exec only invokes async-signal-safe POSIX syscalls (dup, dup2, fcntl, close).
    unsafe {
        std_cmd.pre_exec(move || {
            let in_fd = child_in_fd;
            let mut out_fd = child_out_fd;

            // Avoid clobbering out_fd if it happens to be fd 3 when dup2'ing in_fd -> 3.
            if out_fd == 3 {
                let moved = libc::dup(out_fd);
                if moved < 0 {
                    return Err(io::Error::last_os_error());
                }
                out_fd = moved;
            }
            if in_fd != 3 {
                if libc::dup2(in_fd, 3) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if libc::fcntl(3, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }

            if out_fd != 4 {
                if libc::dup2(out_fd, 4) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if libc::fcntl(4, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }

            for fd in [in_fd, out_fd, child_in_fd, child_out_fd, parent_out_fd, parent_in_fd] {
                if fd != 3 && fd != 4 && fd >= 0 {
                    libc::close(fd);
                }
            }
            Ok(())
        });
    }

    let mut tokio_cmd = tokio::process::Command::from(std_cmd);
    let child = tokio_cmd
        .spawn()
        .map_err(|e| FlowDockError::chrome(format!("Failed to launch Chrome: {e}")))?;

    // Close child-side ends in parent immediately so EOF propagates when Chrome exits.
    drop(to_chrome_read);
    drop(from_chrome_write);
    drop(_spawn_guard);

    let pipe = CdpPipe::from_fds(to_chrome_write, from_chrome_read, default_timeout_ms)
        .map_err(|e| FlowDockError::chrome(format!("Failed to initialize CDP pipe: {e}")))?;

    Ok((child, pipe))
}

impl CdpPipe {
    /// Creates a `CdpPipe` from raw parent-owned pipe descriptors:
    /// - `write_fd`: writes NUL-delimited JSON commands to Chrome's fd 3
    /// - `read_fd`: reads NUL-delimited JSON responses/events from Chrome's fd 4
    pub fn from_fds(
        write_fd: OwnedFd,
        read_fd: OwnedFd,
        default_timeout_ms: u64,
    ) -> io::Result<Self> {
        set_nonblocking(write_fd.as_raw_fd())?;
        set_nonblocking(read_fd.as_raw_fd())?;
        // SAFETY: `write_fd` and `read_fd` are valid, exclusively owned non-blocking pipe fds
        // whose lifetime is owned by the returned `AsyncFd` values.
        let async_write = unsafe { AsyncFd::register(write_fd)? };
        let async_read = unsafe { AsyncFd::register(read_fd)? };

        let (write_tx, mut write_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (events_tx, _) = broadcast::channel::<CdpEvent>(512);

        let pipe = Self {
            seq: Arc::new(AtomicU64::new(0)),
            state: Arc::new(Mutex::new(PipeState {
                pending: HashMap::new(),
                closed_with: None,
            })),
            write_tx,
            events_tx,
            default_timeout: Duration::from_millis(default_timeout_ms),
        };

        // Writer task
        let writer_pipe = pipe.clone();
        tokio::spawn(async move {
            while let Some(payload) = write_rx.recv().await {
                if let Err(e) = write_all_fd(&async_write, &payload).await {
                    writer_pipe.dispose(CdpError::new(format!("CDP pipe write failed: {e}")));
                    break;
                }
            }
        });

        // Reader task (NUL-delimited JSON framing with 64 MiB max message guard)
        let reader_pipe = pipe.clone();
        tokio::spawn(async move {
            let mut read_buf = vec![0u8; 64 * 1024];
            let mut acc: Vec<u8> = Vec::new();
            loop {
                match read_some_fd(&async_read, &mut read_buf).await {
                    Ok(0) => {
                        reader_pipe.dispose(CdpError::new("Chrome closed CDP control pipe"));
                        break;
                    }
                    Ok(n) => {
                        let chunk = &read_buf[..n];
                        let mut start = 0usize;
                        while let Some(rel_nul) = chunk[start..].iter().position(|&b| b == 0) {
                            let nul_pos = start + rel_nul;
                            let piece = &chunk[start..nul_pos];
                            if acc.len() + piece.len() > MAX_MESSAGE_BYTES {
                                reader_pipe.dispose(CdpError::new(
                                    "CDP message exceeded 64 MiB safety limit",
                                ));
                                return;
                            }
                            let raw_bytes = if acc.is_empty() {
                                piece.to_vec()
                            } else {
                                acc.extend_from_slice(piece);
                                std::mem::take(&mut acc)
                            };
                            if let Ok(raw_str) = String::from_utf8(raw_bytes) {
                                reader_pipe.dispatch(&raw_str);
                            }
                            start = nul_pos + 1;
                        }
                        if start < chunk.len() {
                            let rest = &chunk[start..];
                            if acc.len() + rest.len() > MAX_MESSAGE_BYTES {
                                reader_pipe.dispose(CdpError::new(
                                    "CDP message exceeded 64 MiB safety limit",
                                ));
                                return;
                            }
                            acc.extend_from_slice(rest);
                        }
                    }
                    Err(e) => {
                        reader_pipe.dispose(CdpError::new(format!("CDP pipe read error: {e}")));
                        break;
                    }
                }
            }
        });

        Ok(pipe)
    }

    pub fn is_closed(&self) -> bool {
        self.state
            .lock()
            .expect("cdp state mutex poisoned")
            .closed_with
            .is_some()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CdpEvent> {
        self.events_tx.subscribe()
    }

    pub async fn send(
        &self,
        method: &str,
        params: Value,
        session_id: Option<&str>,
        timeout_ms: Option<u64>,
    ) -> Result<Value, CdpError> {
        let id = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let payload = if let Some(sid) = session_id {
            json!({ "id": id, "method": method, "params": params, "sessionId": sid })
        } else {
            json!({ "id": id, "method": method, "params": params })
        };
        let mut bytes = serde_json::to_vec(&payload)
            .map_err(|e| CdpError::new(format!("Failed to serialize CDP command {method}: {e}")))?;
        bytes.push(0);

        let (tx, rx) = oneshot::channel();
        {
            let mut guard = self.state.lock().expect("cdp state mutex poisoned");
            if let Some(err) = &guard.closed_with {
                return Err(err.clone());
            }
            guard.pending.insert(
                id,
                PendingEntry {
                    method: method.to_string(),
                    tx,
                },
            );
        }

        if self.write_tx.send(bytes).is_err() {
            let mut guard = self.state.lock().expect("cdp state mutex poisoned");
            guard.pending.remove(&id);
            return Err(guard
                .closed_with
                .clone()
                .unwrap_or_else(|| CdpError::new("CDP pipe writer closed")));
        }

        let timeout = timeout_ms
            .map(Duration::from_millis)
            .unwrap_or(self.default_timeout);

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(CdpError::new(format!(
                "CDP pipe closed while waiting for {method}"
            ))),
            Err(_) => {
                let mut guard = self.state.lock().expect("cdp state mutex poisoned");
                guard.pending.remove(&id);
                Err(CdpError::new(format!(
                    "Chrome did not answer {method} within {}ms",
                    timeout.as_millis()
                )))
            }
        }
    }

    pub fn dispose(&self, reason: CdpError) {
        let pending = {
            let mut guard = self.state.lock().expect("cdp state mutex poisoned");
            if guard.closed_with.is_some() {
                return;
            }
            guard.closed_with = Some(reason.clone());
            std::mem::take(&mut guard.pending)
        };
        for (_, entry) in pending {
            let _ = entry.tx.send(Err(reason.clone()));
        }
    }

    fn dispatch(&self, raw: &str) {
        let Ok(val) = serde_json::from_str::<Value>(raw) else {
            return;
        };
        if let Some(id) = val.get("id").and_then(Value::as_u64) {
            let entry = {
                let mut guard = self.state.lock().expect("cdp state mutex poisoned");
                guard.pending.remove(&id)
            };
            if let Some(entry) = entry {
                if let Some(err) = val.get("error") {
                    let msg = err
                        .get("message")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                        .unwrap_or_else(|| format!("{} failed", entry.method));
                    let code = err.get("code").and_then(Value::as_i64);
                    let _ = entry.tx.send(Err(CdpError::with_code(msg, code)));
                } else {
                    let result = val.get("result").cloned().unwrap_or_else(|| json!({}));
                    let _ = entry.tx.send(Ok(result));
                }
            }
            return;
        }

        if let Some(method) = val.get("method").and_then(Value::as_str) {
            let params = val.get("params").cloned().unwrap_or_else(|| json!({}));
            let session_id = val
                .get("sessionId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let _ = self.events_tx.send(CdpEvent {
                method: method.to_string(),
                params,
                session_id,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[tokio::test]
    async fn cdp_pipe_roundtrip_events_and_chunked_framing_over_real_unix_pipes() {
        let (to_peer_read, to_peer_write) = create_unix_pipe().unwrap();
        let (from_peer_read, from_peer_write) = create_unix_pipe().unwrap();

        let pipe = CdpPipe::from_fds(to_peer_write, from_peer_read, 5_000).unwrap();
        let mut events = pipe.subscribe();

        // Simulate Chrome on a background OS thread reading fd 3 and writing fd 4.
        let peer_handle = std::thread::spawn(move || {
            let mut reader = std::fs::File::from(to_peer_read);
            let mut writer = std::fs::File::from(from_peer_write);

            // Emit an unsolicited event split across two writes before answering.
            let ev = br#"{"method":"Target.targetCreated","params":{"targetInfo":{"targetId":"t1"}}}"#;
            writer.write_all(&ev[..18]).unwrap();
            writer.flush().unwrap();
            std::thread::sleep(Duration::from_millis(10));
            writer.write_all(&ev[18..]).unwrap();
            writer.write_all(&[0]).unwrap();
            writer.flush().unwrap();

            // Read one NUL-terminated command from parent
            let mut cmd_buf = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                let n = reader.read(&mut byte).unwrap();
                assert_eq!(n, 1);
                if byte[0] == 0 {
                    break;
                }
                cmd_buf.push(byte[0]);
            }
            let cmd: Value = serde_json::from_slice(&cmd_buf).unwrap();
            assert_eq!(cmd["method"], "Browser.getVersion");
            let id = cmd["id"].as_u64().unwrap();

            let reply = format!(r#"{{"id":{id},"result":{{"product":"Chrome/136.0"}}}}"#);
            writer.write_all(reply.as_bytes()).unwrap();
            writer.write_all(&[0]).unwrap();
            writer.flush().unwrap();
        });

        let ev = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ev.method, "Target.targetCreated");
        assert_eq!(ev.params["targetInfo"]["targetId"], "t1");

        let resp = pipe
            .send("Browser.getVersion", json!({}), None, Some(2_000))
            .await
            .unwrap();
        assert_eq!(resp["product"], "Chrome/136.0");

        peer_handle.join().unwrap();
    }

    #[tokio::test]
    async fn cdp_pipe_enforces_timeout() {
        let (_to_peer_read, to_peer_write) = create_unix_pipe().unwrap();
        let (from_peer_read, _from_peer_write) = create_unix_pipe().unwrap();

        let pipe = CdpPipe::from_fds(to_peer_write, from_peer_read, 1_000).unwrap();
        let err = pipe
            .send("Browser.getVersion", json!({}), None, Some(80))
            .await
            .unwrap_err();
        assert!(err.message.contains("did not answer"));
    }

    #[tokio::test]
    async fn cdp_pipe_rejects_oversized_messages_above_64_mib() {
        let (_to_peer_read, to_peer_write) = create_unix_pipe().unwrap();
        let (from_peer_read, from_peer_write) = create_unix_pipe().unwrap();

        let pipe = CdpPipe::from_fds(to_peer_write, from_peer_read, 5_000).unwrap();
        let pipe_clone = pipe.clone();

        let writer_thread = std::thread::spawn(move || {
            let mut writer = std::fs::File::from(from_peer_write);
            let chunk = vec![b'a'; 1024 * 1024];
            for _ in 0..66 {
                if writer.write_all(&chunk).is_err() {
                    break;
                }
            }
        });

        let wait_closed = tokio::time::timeout(Duration::from_secs(5), async {
            while !pipe_clone.is_closed() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(wait_closed.is_ok(), "pipe should dispose after >64 MiB without NUL");
        let err = pipe
            .send("Browser.getVersion", json!({}), None, Some(500))
            .await
            .unwrap_err();
        assert!(err.message.contains("64 MiB"));
        let _ = writer_thread.join();
    }
}
