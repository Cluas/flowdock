use crate::probe::{find_ffmpeg, probe_video};
use crate::{MediaError, Result};
use std::path::{Path, PathBuf};
use tokio::process::Command;
use uuid::Uuid;

fn escape_concat_path(p: &Path) -> Result<String> {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()?.join(p)
    };
    let s = abs
        .to_str()
        .ok_or_else(|| MediaError::InvalidInput("Non-UTF8 path in concat".into()))?;
    // ffmpeg concat demuxer single-quote escaping
    Ok(s.replace('\'', "'\\''"))
}

struct TempCleanup {
    paths: Vec<PathBuf>,
    armed: bool,
}

impl TempCleanup {
    fn new() -> Self {
        Self {
            paths: Vec::new(),
            armed: true,
        }
    }

    fn track(&mut self, p: PathBuf) {
        self.paths.push(p);
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempCleanup {
    fn drop(&mut self) {
        if self.armed {
            for p in &self.paths {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

/// Lossless MP4 packet remux (`ffmpeg -f concat -safe 0 -c copy`) after verifying compatible streams.
/// Preserves all input files and cleans up temporary files on error.
pub async fn concat_videos(inputs: &[&Path], destination: &Path) -> Result<()> {
    if inputs.len() < 2 {
        return Err(MediaError::InvalidInput(
            "At least two input videos are required for concatenation".into(),
        ));
    }
    for &inp in inputs {
        if inp == destination {
            return Err(MediaError::InvalidInput(
                "Destination cannot be the same as an input file".into(),
            ));
        }
    }

    let mut metas = Vec::with_capacity(inputs.len());
    for &inp in inputs {
        metas.push(probe_video(inp).await?);
    }
    let first = &metas[0];
    for (idx, meta) in metas.iter().enumerate().skip(1) {
        if meta.codec != first.codec
            || meta.width != first.width
            || meta.height != first.height
            || meta.audio_codec != first.audio_codec
            || meta.audio_sample_rate != first.audio_sample_rate
            || meta.audio_channels != first.audio_channels
        {
            return Err(MediaError::IncompatibleStreams(format!(
                "Segment {} ({}x{} {}, audio {:?}) does not match segment 0 ({}x{} {}, audio {:?})",
                idx,
                meta.width,
                meta.height,
                meta.codec,
                meta.audio_codec,
                first.width,
                first.height,
                first.codec,
                first.audio_codec
            )));
        }
    }

    let ffmpeg = find_ffmpeg()?;
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    tokio::fs::create_dir_all(parent).await?;

    let id = Uuid::new_v4();
    let list_path = parent.join(format!(".concat-list-{id}.txt"));
    let tmp_out = parent.join(format!(".concat-out-{id}.mp4"));

    let mut cleanup = TempCleanup::new();
    cleanup.track(list_path.clone());
    cleanup.track(tmp_out.clone());

    let mut list_body = String::new();
    for &inp in inputs {
        let escaped = escape_concat_path(inp)?;
        list_body.push_str(&format!("file '{escaped}'\n"));
    }
    tokio::fs::write(&list_path, list_body).await?;

    let safe_list = crate::safe_arg_path(&list_path);
    let safe_tmp = crate::safe_arg_path(&tmp_out);
    let fut = Command::new(&ffmpeg)
        .args(["-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&safe_list)
        .args(["-c", "copy", "-movflags", "+faststart"])
        .arg(&safe_tmp)
        .output();
    let out = tokio::time::timeout(std::time::Duration::from_secs(300), fut)
        .await
        .map_err(|_| MediaError::ProcessFailed {
            tool: "ffmpeg",
            code: None,
            stderr: "ffmpeg concat timed out after 300s".into(),
        })??;

    if !out.status.success() {
        return Err(MediaError::ProcessFailed {
            tool: "ffmpeg",
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }

    tokio::fs::rename(&tmp_out, destination).await?;
    let _ = tokio::fs::remove_file(&list_path).await;
    cleanup.disarm();
    Ok(())
}
