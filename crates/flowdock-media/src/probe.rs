use crate::{MediaError, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageMetadata {
    pub width: u32,
    pub height: u32,
    pub format: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoMetadata {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub pix_fmt: Option<String>,
    pub fps: Option<f64>,
    pub audio_codec: Option<String>,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u16>,
}

/// Locate a binary (`ffmpeg` or `ffprobe`) via env override, PATH, or common macOS Homebrew locations.
pub fn find_media_tool(name: &'static str, env_var: &str) -> Result<PathBuf> {
    if let Ok(explicit) = std::env::var(env_var) {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Ok(p);
        }
    }
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    for fallback in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        let candidate = Path::new(fallback).join(name);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(MediaError::ToolMissing(name))
}

pub fn find_ffmpeg() -> Result<PathBuf> {
    find_media_tool("ffmpeg", "FLOWDOCK_FFMPEG")
}

pub fn find_ffprobe() -> Result<PathBuf> {
    find_media_tool("ffprobe", "FLOWDOCK_FFPROBE")
}

/// Probe image dimensions and format without fully decoding pixel buffers when possible.
pub fn probe_image(path: &Path) -> Result<ImageMetadata> {
    let reader = image::ImageReader::open(path)?.with_guessed_format()?;
    let format = reader
        .format()
        .map(|f| format!("{f:?}").to_ascii_lowercase())
        .unwrap_or_else(|| "unknown".to_string());
    let (width, height) = reader.into_dimensions()?;
    Ok(ImageMetadata {
        width,
        height,
        format,
    })
}

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    #[serde(default)]
    streams: Vec<FfprobeStream>,
    format: Option<FfprobeFormat>,
}

#[derive(Debug, Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    pix_fmt: Option<String>,
    r_frame_rate: Option<String>,
    sample_rate: Option<String>,
    channels: Option<u16>,
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
}

fn parse_fps(raw: &str) -> Option<f64> {
    let (num, den) = raw.split_once('/')?;
    let n: f64 = num.parse().ok()?;
    let d: f64 = den.parse().ok()?;
    if d > 0.0 && n > 0.0 {
        Some(n / d)
    } else {
        None
    }
}

fn parse_duration_ms(raw: &str) -> Option<u64> {
    let secs: f64 = raw.parse().ok()?;
    if secs.is_finite() && secs >= 0.0 {
        Some((secs * 1000.0).round() as u64)
    } else {
        None
    }
}

/// Probe video metadata (duration, resolution, codecs) via `ffprobe`.
pub async fn probe_video(path: &Path) -> Result<VideoMetadata> {
    if !path.is_file() {
        return Err(MediaError::InvalidInput(format!(
            "Video file does not exist: {}",
            path.display()
        )));
    }
    let ffprobe = find_ffprobe()?;
    let safe_path = crate::safe_arg_path(path);
    let fut = Command::new(&ffprobe)
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(&safe_path)
        .output();
    let out = tokio::time::timeout(std::time::Duration::from_secs(60), fut)
        .await
        .map_err(|_| MediaError::ProbeFailed("ffprobe timed out after 60s".into()))??;

    if !out.status.success() {
        return Err(MediaError::ProcessFailed {
            tool: "ffprobe",
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }

    let parsed: FfprobeOutput = serde_json::from_slice(&out.stdout)
        .map_err(|e| MediaError::ProbeFailed(format!("Invalid ffprobe JSON: {e}")))?;

    let video = parsed
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("video"))
        .ok_or_else(|| MediaError::ProbeFailed("No video stream found".into()))?;

    let audio = parsed
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("audio"));

    let duration_ms = parsed
        .format
        .as_ref()
        .and_then(|f| f.duration.as_deref())
        .and_then(parse_duration_ms)
        .or_else(|| video.duration.as_deref().and_then(parse_duration_ms))
        .ok_or_else(|| MediaError::ProbeFailed("Video duration unavailable".into()))?;

    Ok(VideoMetadata {
        duration_ms,
        width: video
            .width
            .ok_or_else(|| MediaError::ProbeFailed("Video width missing".into()))?,
        height: video
            .height
            .ok_or_else(|| MediaError::ProbeFailed("Video height missing".into()))?,
        codec: video
            .codec_name
            .clone()
            .ok_or_else(|| MediaError::ProbeFailed("Video codec missing".into()))?,
        pix_fmt: video.pix_fmt.clone(),
        fps: video.r_frame_rate.as_deref().and_then(parse_fps),
        audio_codec: audio.and_then(|a| a.codec_name.clone()),
        audio_sample_rate: audio
            .and_then(|a| a.sample_rate.as_deref())
            .and_then(|s| s.parse().ok()),
        audio_channels: audio.and_then(|a| a.channels),
    })
}
