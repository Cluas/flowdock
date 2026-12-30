use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Vault,
    Proxy,
    Chrome,
    Flow,
    Validation,
    NotFound,
    Forbidden,
    RateLimited,
    Conflict,
    Unauthorized,
    Internal,
}

#[derive(Debug, Error, Clone, Serialize, Deserialize)]
#[error("{message}")]
pub struct FlowDockError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub fields: BTreeMap<String, String>,
}

impl FlowDockError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            fields: BTreeMap::new(),
        }
    }

    pub fn with_fields(
        code: ErrorCode,
        message: impl Into<String>,
        fields: BTreeMap<String, String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            fields,
        }
    }

    pub fn vault(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::Vault, msg)
    }

    pub fn proxy(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::Proxy, msg)
    }

    pub fn chrome(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::Chrome, msg)
    }

    pub fn flow(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::Flow, msg)
    }

    pub fn validation(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::Validation, msg)
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, msg)
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::Forbidden, msg)
    }

    pub fn rate_limited(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::RateLimited, msg)
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::Conflict, msg)
    }

    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unauthorized, msg)
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, msg)
    }
}

pub type Result<T> = std::result::Result<T, FlowDockError>;
