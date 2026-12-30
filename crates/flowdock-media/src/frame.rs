use crate::probe::{find_ffmpeg, probe_video};
use crate::{MediaError, Result};
use std::path::Path;
use tokio::process::Command;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameFormat {
    Jpeg,
    Png,
}

impl FrameFormat {
    pub fn ext(self) -> &'static str {
        match self {
            FrameFormat::Jpeg => "jpg",
            FrameFormat::Png => "png",
        }
    }
}

/// Extract a single frame from `video` at `at_ms` (or the start if `None`) to `dest`.
pub async fn extract_frame(
    video: &Path,
    dest: &Path,
    at_ms: Option<u64>,
    format: FrameFormat,
) -> Result<()> {
    if !video.is_file() {
        return Err(MediaError::InvalidInput(format!(
            "Video file does not exist: {}",
            video.display()
        )));
    }
    let ffmpeg = find_ffmpeg()?;
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    tokio::fs::create_dir_all(parent).await?;

    let tmp = parent.join(format!(".frame-{}.{}", Uuid::new_v4(), format.ext()));
    let safe_video = crate::safe_arg_path(video);
    let safe_tmp = crate::safe_arg_path(&tmp);
    let mut cmd = Command::new(&ffmpeg);
    cmd.arg("-y");
    if let Some(ms) = at_ms {
        let secs = format!("{:.3}", ms as f64 / 1000.0);
        cmd.args(["-ss", &secs]);
    }
    cmd.arg("-i").arg(&safe_video).args(["-frames:v", "1"]);
    if format == FrameFormat::Jpeg {
        cmd.args(["-q:v", "2"]);
    }
    cmd.arg(&safe_tmp);

    let out = match tokio::time::timeout(std::time::Duration::from_secs(60), cmd.output()).await {
        Ok(res) => res?,
        Err(_) => {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(MediaError::ProcessFailed {
                tool: "ffmpeg",
                code: None,
                stderr: "ffmpeg timed out after 60s".into(),
            });
        }
    };
    if !out.status.success() {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(MediaError::ProcessFailed {
            tool: "ffmpeg",
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }

    if let Err(e) = tokio::fs::rename(&tmp, dest).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e.into());
    }
    Ok(())
}

/// Extract the last frame of `video` as JPEG or PNG for "use as start frame".
pub async fn extract_last_frame(video: &Path, dest: &Path, format: FrameFormat) -> Result<()> {
    let meta = probe_video(video).await?;
    let seek_ms = meta.duration_ms.saturating_sub(50);
    extract_frame(video, dest, Some(seek_ms), format).await
}
