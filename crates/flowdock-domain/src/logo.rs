use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogoState {
    Pending,
    Removed,
    None,
    Failed,
}

pub const LOGO_MAX_BYTES: u64 = 400 * 1024 * 1024;
pub const ORIGINALS_DIR: &str = "Originals With Logo";

pub fn should_clean_logo(enabled: bool, bytes: u64) -> bool {
    enabled && bytes > 0 && bytes <= LOGO_MAX_BYTES
}

pub fn accept_cleaned_image(
    source_dims: Option<(u32, u32)>,
    cleaned_dims: Option<(u32, u32)>,
    cleaned_bytes: u64,
) -> std::result::Result<(), String> {
    let Some((sw, sh)) = source_dims else {
        return Err("Source image dimensions unavailable".into());
    };
    let Some((cw, ch)) = cleaned_dims else {
        return Err("Cleaned image dimensions unreadable".into());
    };
    if sw == 0 || sh == 0 || cleaned_bytes == 0 {
        return Err("Cleaned image is empty".into());
    }
    if (sw, sh) != (cw, ch) {
        return Err("Cleaned image dimensions differ from original".into());
    }
    Ok(())
}

pub fn accept_cleaned_video(
    source_ms: Option<u64>,
    cleaned_ms: Option<u64>,
    cleaned_bytes: u64,
    source_bytes: u64,
) -> std::result::Result<(), String> {
    let Some(cm) = cleaned_ms else {
        return Err("Cleaned video duration unreadable".into());
    };
    if let Some(sm) = source_ms
        && sm.abs_diff(cm) > 250
    {
        return Err(format!(
            "Cleaned video duration ({cm}ms) differs from source ({sm}ms)"
        ));
    }
    let min_bytes = 10_000.max(source_bytes / 10);
    if cleaned_bytes < min_bytes {
        return Err("Cleaned video size is suspiciously small".into());
    }
    Ok(())
}
