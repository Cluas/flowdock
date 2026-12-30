use crate::probe::{probe_image, probe_video};
use crate::{MediaError, Result};
use async_trait::async_trait;
use flowdock_domain::{accept_cleaned_image, accept_cleaned_video, ORIGINALS_DIR};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

#[async_trait]
pub trait LogoEngine: Send + Sync {
    fn is_available(&self) -> bool;
    async fn clean_image(&self, input_path: &Path, mime: &str) -> Result<Vec<u8>>;
    async fn clean_video(&self, input_path: &Path, bitrate_mbps: f64) -> Result<Vec<u8>>;
}

/// Configurable stub that checks for bundled model/binary assets and reports unavailable cleanly if absent.
#[derive(Debug, Clone, Default)]
pub struct ExternalOrModelLogoEngine {
    pub model_dir: Option<PathBuf>,
    pub external_bin: Option<PathBuf>,
}

impl ExternalOrModelLogoEngine {
    pub fn new(model_dir: Option<PathBuf>, external_bin: Option<PathBuf>) -> Self {
        Self {
            model_dir,
            external_bin,
        }
    }
}

#[async_trait]
impl LogoEngine for ExternalOrModelLogoEngine {
    fn is_available(&self) -> bool {
        // External logo engine execution is not bundled in this build; report false so callers
        // never mark uncleaned outputs as LogoState::Failed.
        false
    }

    async fn clean_image(&self, _input_path: &Path, _mime: &str) -> Result<Vec<u8>> {
        if !self.is_available() {
            return Err(MediaError::LogoEngineUnavailable(
                "No bundled logo-removal model or binary configured".into(),
            ));
        }
        Err(MediaError::LogoEngineUnavailable(
            "External logo engine execution is not bundled in this build".into(),
        ))
    }

    async fn clean_video(&self, _input_path: &Path, _bitrate_mbps: f64) -> Result<Vec<u8>> {
        if !self.is_available() {
            return Err(MediaError::LogoEngineUnavailable(
                "No bundled logo-removal model or binary configured".into(),
            ));
        }
        Err(MediaError::LogoEngineUnavailable(
            "External logo engine execution is not bundled in this build".into(),
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogoCleanResult {
    pub original_backup: PathBuf,
    pub cleaned_bytes: u64,
    pub sha256: String,
}

pub fn clean_bitrate_mbps(bytes: u64, duration_ms: Option<u64>) -> f64 {
    let Some(ms) = duration_ms.filter(|&m| m > 0) else {
        return 8.0;
    };
    let mbps = (bytes as f64 * 8.0) / (ms as f64 / 1000.0) / 1_000_000.0;
    mbps.clamp(2.0, 24.0)
}

pub struct LogoProcessor {
    engine: Arc<dyn LogoEngine>,
}

impl LogoProcessor {
    pub fn new(engine: Arc<dyn LogoEngine>) -> Self {
        Self { engine }
    }

    pub fn is_available(&self) -> bool {
        self.engine.is_available()
    }

    pub async fn process_image(&self, file: &Path, mime: &str) -> Result<LogoCleanResult> {
        if !self.engine.is_available() {
            return Err(MediaError::LogoEngineUnavailable(
                "Logo engine is not available".into(),
            ));
        }
        let source_meta = probe_image(file)?;
        let cleaned = self.engine.clean_image(file, mime).await?;
        let cleaned_len = cleaned.len() as u64;

        let (dir, base) = split_parent_base(file)?;
        let part = dir.join(format!(".{base}.logo-{}.part", Uuid::new_v4()));
        tokio::fs::write(&part, &cleaned).await?;

        let cleaned_dims = probe_image(&part).ok().map(|m| (m.width, m.height));
        if let Err(reason) = accept_cleaned_image(
            Some((source_meta.width, source_meta.height)),
            cleaned_dims,
            cleaned_len,
        ) {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(MediaError::LogoVerificationFailed(reason));
        }

        swap_with_original_backup(file, &part, &dir, &base, &cleaned).await
    }

    pub async fn process_video(&self, file: &Path) -> Result<LogoCleanResult> {
        if !self.engine.is_available() {
            return Err(MediaError::LogoEngineUnavailable(
                "Logo engine is not available".into(),
            ));
        }
        let source_bytes = tokio::fs::metadata(file).await?.len();
        let source_meta = probe_video(file).await?;
        let bitrate = clean_bitrate_mbps(source_bytes, Some(source_meta.duration_ms));
        let cleaned = self.engine.clean_video(file, bitrate).await?;
        let cleaned_len = cleaned.len() as u64;

        let (dir, base) = split_parent_base(file)?;
        let part = dir.join(format!(".{base}.logo-{}.part", Uuid::new_v4()));
        tokio::fs::write(&part, &cleaned).await?;

        let cleaned_ms = probe_video(&part).await.ok().map(|m| m.duration_ms);
        if let Err(reason) = accept_cleaned_video(
            Some(source_meta.duration_ms),
            cleaned_ms,
            cleaned_len,
            source_bytes,
        ) {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(MediaError::LogoVerificationFailed(reason));
        }

        swap_with_original_backup(file, &part, &dir, &base, &cleaned).await
    }
}

fn split_parent_base(file: &Path) -> Result<(PathBuf, String)> {
    let dir = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let base = file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| MediaError::InvalidInput("Invalid file name".into()))?
        .to_string();
    Ok((dir, base))
}

async fn swap_with_original_backup(
    file: &Path,
    part: &Path,
    dir: &Path,
    base: &str,
    cleaned: &[u8],
) -> Result<LogoCleanResult> {
    let orig_dir = dir.join(ORIGINALS_DIR);
    tokio::fs::create_dir_all(&orig_dir).await?;
    let original_backup = free_path(&orig_dir, base).await?;

    tokio::fs::rename(file, &original_backup).await?;
    if let Err(e) = tokio::fs::rename(part, file).await {
        let _ = tokio::fs::rename(&original_backup, file).await;
        let _ = tokio::fs::remove_file(part).await;
        return Err(e.into());
    }

    let sha256 = hex::encode(Sha256::digest(cleaned));
    Ok(LogoCleanResult {
        original_backup,
        cleaned_bytes: cleaned.len() as u64,
        sha256,
    })
}

async fn free_path(dir: &Path, name: &str) -> Result<PathBuf> {
    let path_obj = Path::new(name);
    let ext = path_obj
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    let stem = path_obj
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name);

    for i in 0..1000 {
        let candidate_name = if i == 0 {
            name.to_string()
        } else if ext.is_empty() {
            format!("{stem} ({})", i + 1)
        } else {
            format!("{stem} ({}).{ext}", i + 1)
        };
        let p = dir.join(candidate_name);
        if tokio::fs::symlink_metadata(&p).await.is_err() {
            return Ok(p);
        }
    }
    Err(MediaError::InvalidInput(
        "No free filename available in Originals With Logo".into(),
    ))
}
