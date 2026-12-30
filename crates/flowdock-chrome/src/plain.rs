use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flowdock_domain::FlowDockError;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::sync::watch;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromeExit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub requested: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlainChromeErrorKind {
    Spawn,
    Handoff,
    EarlyExit,
}

#[derive(Debug, Clone)]
pub struct PlainChromeOptions {
    pub chrome_path: PathBuf,
    pub args: Vec<String>,
    pub env: Option<HashMap<String, String>>,
    /// A Chrome still alive after this duration counts as started (default 2500ms).
    pub settle_ms: u64,
}

/// A plain Chrome launched with NO debugging flags, for manual Google sign-in.
/// Tracks PID, graceful macOS close (AppleEvent terminate / SIGINT with cookie-flush grace period),
/// and macOS window focus via AppKit (`NSRunningApplication`).
pub struct PlainChrome {
    opts: PlainChromeOptions,
    pid: Option<u32>,
    stop_requested: Arc<AtomicBool>,
    stderr_tail: Arc<Mutex<String>>,
    exit_rx: Option<watch::Receiver<Option<ChromeExit>>>,
    kill_tx: Option<tokio::sync::oneshot::Sender<()>>,
}

impl PlainChrome {
    pub fn new(opts: PlainChromeOptions) -> Self {
        Self {
            opts,
            pid: None,
            stop_requested: Arc::new(AtomicBool::new(false)),
            stderr_tail: Arc::new(Mutex::new(String::new())),
            exit_rx: None,
            kill_tx: None,
        }
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn has_exited(&self) -> bool {
        self.exit_rx
            .as_ref()
            .is_some_and(|rx| rx.borrow().is_some())
    }

    pub fn diagnostics(&self) -> String {
        self.stderr_tail
            .lock()
            .expect("stderr mutex poisoned")
            .clone()
    }

    pub fn exit_receiver(&self) -> Option<watch::Receiver<Option<ChromeExit>>> {
        self.exit_rx.clone()
    }

    pub async fn start(&mut self) -> Result<(), FlowDockError> {
        let mut cmd = Command::new(&self.opts.chrome_path);
        cmd.args(&self.opts.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        if let Some(env_map) = &self.opts.env {
            for (k, v) in env_map {
                cmd.env(k, v);
            }
        }

        let mut child: Child = cmd
            .spawn()
            .map_err(|e| FlowDockError::chrome(format!("Failed to launch plain Chrome: {e}")))?;

        let pid = child.id();
        self.pid = pid;

        if let Some(mut stderr) = child.stderr.take() {
            let tail = self.stderr_tail.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                loop {
                    match stderr.read(&mut buf).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let s = String::from_utf8_lossy(&buf[..n]);
                            let mut guard = tail.lock().expect("stderr mutex poisoned");
                            guard.push_str(&s);
                            if guard.len() > 4000 {
                                let start = guard.len() - 4000;
                                let split = guard.ceil_char_boundary(start);
                                guard.drain(..split);
                            }
                        }
                    }
                }
            });
        }

        let (exit_tx, mut exit_rx) = watch::channel::<Option<ChromeExit>>(None);
        let (kill_tx, mut kill_rx) = tokio::sync::oneshot::channel::<()>();
        let stop_flag = self.stop_requested.clone();

        tokio::spawn(async move {
            let status = tokio::select! {
                res = child.wait() => res.ok(),
                _ = &mut kill_rx => {
                    let _ = child.kill().await;
                    child.wait().await.ok()
                }
            };
            #[cfg(unix)]
            let signal = {
                use std::os::unix::process::ExitStatusExt;
                status.and_then(|s| s.signal())
            };
            #[cfg(not(unix))]
            let signal = None;
            let exit = ChromeExit {
                code: status.and_then(|s| s.code()),
                signal,
                requested: stop_flag.load(Ordering::SeqCst),
            };
            let _ = exit_tx.send(Some(exit));
        });

        self.exit_rx = Some(exit_rx.clone());
        self.kill_tx = Some(kill_tx);

        let settle = Duration::from_millis(self.opts.settle_ms);
        tokio::select! {
            _ = tokio::time::sleep(settle) => Ok(()),
            _ = exit_rx.changed() => {
                let exit = exit_rx.borrow().clone();
                match exit {
                    Some(ChromeExit { code: Some(0), .. }) => Err(FlowDockError::conflict(
                        "Another Chrome window is already using this profile — close it and try again"
                    )),
                    Some(e) => Err(FlowDockError::chrome(format!(
                        "Plain Chrome exited immediately (code={:?}, signal={:?})",
                        e.code, e.signal
                    ))),
                    None => Err(FlowDockError::chrome("Plain Chrome exited unexpectedly")),
                }
            }
        }
    }

    /// Gracefully closes Chrome so it flushes cookies to disk (AppleEvent terminate on macOS + SIGINT),
    /// waiting up to `grace_ms` before escalating to `SIGKILL`.
    pub async fn stop(&mut self, grace_ms: u64) -> Result<ChromeExit, FlowDockError> {
        let Some(mut exit_rx) = self.exit_rx.clone() else {
            return Err(FlowDockError::chrome("Plain Chrome is not running"));
        };
        if let Some(existing) = exit_rx.borrow().clone() {
            return Ok(existing);
        }
        let pid = self
            .pid
            .ok_or_else(|| FlowDockError::chrome("Plain Chrome has no PID"))?;

        self.stop_requested.store(true, Ordering::SeqCst);

        // macOS graceful quit: try AppKit NSRunningApplication.terminate() (clean AppleEvent for this PID only)
        // and send SIGINT if terminate returns false / fails.
        #[cfg(target_os = "macos")]
        {
            let jxa = format!(
                "ObjC.import('AppKit'); var app = $.NSRunningApplication.runningApplicationWithProcessIdentifier({pid}); if (app && !app.isNil()) {{ app.terminate(); }}"
            );
            let _ = Command::new("osascript")
                .args(["-l", "JavaScript", "-e", &jxa])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGINT);
            }
        }

        #[cfg(all(unix, not(target_os = "macos")))]
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGINT);
        }

        let grace = Duration::from_millis(grace_ms);
        let wait_res = tokio::time::timeout(grace, async {
            while exit_rx.borrow().is_none() {
                if exit_rx.changed().await.is_err() {
                    break;
                }
            }
            exit_rx.borrow().clone()
        })
        .await;

        if let Ok(Some(exit)) = wait_res {
            return Ok(exit);
        }

        // Escalate to SIGKILL
        if let Some(tx) = self.kill_tx.take() {
            let _ = tx.send(());
        } else {
            #[cfg(unix)]
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGKILL);
            }
        }

        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            while exit_rx.borrow().is_none() {
                if exit_rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;

        Ok(exit_rx.borrow().clone().unwrap_or(ChromeExit {
            code: None,
            signal: Some(libc::SIGKILL),
            requested: true,
        }))
    }

    /// Raises this plain Chrome window to the foreground on macOS by PID.
    pub async fn focus(&self) -> Result<bool, FlowDockError> {
        let pid = self
            .pid
            .ok_or_else(|| FlowDockError::chrome("Plain Chrome is not running"))?;
        if self.has_exited() {
            return Err(FlowDockError::chrome("Plain Chrome has already exited"));
        }
        focus_pid_macos(pid).await
    }
}

/// Activates a macOS application window by PID via AppKit (`NSRunningApplication`),
/// falling back to System Events `frontmost`.
pub async fn focus_pid_macos(pid: u32) -> Result<bool, FlowDockError> {
    #[cfg(target_os = "macos")]
    {
        let jxa = format!(
            "ObjC.import('AppKit'); var app = $.NSRunningApplication.runningApplicationWithProcessIdentifier({pid}); if (app && !app.isNil()) {{ app.unhide(); app.activateWithOptions(3); 'ok'; }} else {{ 'missing'; }}"
        );
        let out = Command::new("osascript")
            .args(["-l", "JavaScript", "-e", &jxa])
            .stdin(Stdio::null())
            .output()
            .await
            .map_err(|e| FlowDockError::chrome(format!("Failed to invoke osascript: {e}")))?;
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if stdout.trim() == "ok" {
                return Ok(true);
            }
        }
        Ok(false)
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        Ok(false)
    }
}
