use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use regex::Regex;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::LazyLock;

static EMAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").unwrap());
static WIN_PATH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b[A-Za-z]:\\[^\s\x22'<>|]*").unwrap());
static POSIX_PATH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[^A-Za-z0-9_.])/(?:home|Users|tmp|var|root|mnt|private)/[^\s\x22'<>|]*")
        .unwrap()
});

/// Redacts emails and absolute filesystem paths from API-visible messages.
pub fn redact(text: &str) -> String {
    let s = EMAIL_RE.replace_all(text, "(email)");
    let s = WIN_PATH_RE.replace_all(&s, "(file)");
    POSIX_PATH_RE.replace_all(&s, " (file)").into_owned()
}

#[derive(Debug, Clone, Serialize)]
pub struct ProblemBody {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ApiProblem {
    pub status: StatusCode,
    pub code: String,
    pub title: String,
    pub detail: Option<String>,
    pub errors: Option<BTreeMap<String, String>>,
    pub headers: Vec<(HeaderName, HeaderValue)>,
}

impl ApiProblem {
    pub fn new(
        status: StatusCode,
        code: impl Into<String>,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Self {
        Self {
            status,
            code: code.into(),
            title: title.into(),
            detail,
            errors: None,
            headers: Vec::new(),
        }
    }

    pub fn with_errors(mut self, errors: BTreeMap<String, String>) -> Self {
        if !errors.is_empty() {
            self.errors = Some(errors);
        }
        self
    }

    pub fn with_header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.push((name, value));
        self
    }

    pub fn body(&self, instance: Option<String>) -> ProblemBody {
        ProblemBody {
            kind: format!("urn:flowdock:problem:{}", self.code),
            title: self.title.clone(),
            status: self.status.as_u16(),
            detail: self.detail.clone(),
            code: self.code.clone(),
            errors: self.errors.clone(),
            instance,
        }
    }

    pub fn bad_request(code: impl Into<String>, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, title, Some(detail.into()))
    }

    pub fn unauthorized(detail: impl Into<String>) -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Valid API key required",
            Some(detail.into()),
        )
    }

    pub fn forbidden(code: impl Into<String>, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, title, Some(detail.into()))
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "Not found", Some(detail.into()))
    }

    pub fn invalid(detail: impl Into<String>, errors: BTreeMap<String, String>) -> Self {
        Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid",
            "Invalid request data",
            Some(detail.into()),
        )
        .with_errors(errors)
    }

    pub fn conflict(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "conflict", "Conflict", Some(detail.into()))
    }

    pub fn rate_limited(detail: impl Into<String>, retry_after_sec: u64) -> Self {
        let mut p = Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "Too many requests",
            Some(detail.into()),
        );
        if let Ok(val) = HeaderValue::from_str(&retry_after_sec.to_string()) {
            p.headers.push((axum::http::header::RETRY_AFTER, val));
        }
        p
    }

    pub fn internal(detail: impl Into<String>) -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Internal FlowDock error",
            Some(detail.into()),
        )
    }
}

impl From<flowdock_domain::FlowDockError> for ApiProblem {
    fn from(err: flowdock_domain::FlowDockError) -> Self {
        use flowdock_domain::ErrorCode;
        let status = match err.code {
            ErrorCode::Validation => StatusCode::UNPROCESSABLE_ENTITY,
            ErrorCode::NotFound => StatusCode::NOT_FOUND,
            ErrorCode::Forbidden => StatusCode::FORBIDDEN,
            ErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::Conflict => StatusCode::CONFLICT,
            ErrorCode::Unauthorized => StatusCode::UNAUTHORIZED,
            ErrorCode::Vault | ErrorCode::Proxy | ErrorCode::Chrome | ErrorCode::Flow => {
                StatusCode::CONFLICT
            }
            ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let code = serde_json::to_value(err.code)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_else(|| "internal".into());
        let errors: BTreeMap<String, String> = err
            .fields
            .into_iter()
            .map(|(k, v)| (k, redact(&v)))
            .collect();
        Self::new(status, code, "Operation failed", Some(redact(&err.message))).with_errors(errors)
    }
}

impl IntoResponse for ApiProblem {
    fn into_response(self) -> Response {
        let body = serde_json::to_vec(&self.body(None)).unwrap_or_else(|_| b"{}".to_vec());
        let mut resp = (self.status, body).into_response();
        resp.headers_mut().insert(
            axum::http::header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        for (name, val) in self.headers {
            resp.headers_mut().insert(name, val);
        }
        resp
    }
}
