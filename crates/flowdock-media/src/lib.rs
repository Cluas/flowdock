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
