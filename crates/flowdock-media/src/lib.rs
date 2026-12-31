pub mod concat;
pub mod frame;
pub mod logo;
pub mod probe;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("Required media tool '{0}' is not installed or not found in PATH")]
    ToolMissing(&'static str),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("Incompatible media streams: {0}")]
    IncompatibleStreams(String),

    #[error("Probe failed: {0}")]
    ProbeFailed(String),

    #[error("Process '{tool}' failed (exit {code:?}): {stderr}")]
    ProcessFailed {
        tool: &'static str,
        code: Option<i32>,
        stderr: String,
    },

    #[error("Logo engine unavailable: {0}")]
    LogoEngineUnavailable(String),

    #[error("Logo verification failed: {0}")]
    LogoVerificationFailed(String),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Image error: {0}")]
    Image(#[from] image::ImageError),
}

pub type Result<T> = std::result::Result<T, MediaError>;

pub(crate) fn safe_arg_path(path: &std::path::Path) -> std::path::PathBuf {
    let s = path.to_string_lossy();
    if path.is_relative() && s.starts_with('-') {
        std::path::PathBuf::from(".").join(path)
    } else {
        path.to_path_buf()
    }
}

/// Returns `true` only when an image actually contains transparent/semi-transparent pixels
/// (`alpha < 250`), avoiding false positives on opaque RGBA-encoded PNGs (e.g. 2K/4K upscales).
pub fn image_has_transparent_pixels(path: &std::path::Path) -> bool {
    let Ok(img) = image::open(path) else {
        return false;
    };
    if !img.color().has_alpha() {
        return false;
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let step = ((w.max(h) / 256).max(1)) as usize;
    for y in (0..h as usize).step_by(step) {
        for x in (0..w as usize).step_by(step) {
            if rgba.get_pixel(x as u32, y as u32)[3] < 250 {
                return true;
            }
        }
    }
    false
}
