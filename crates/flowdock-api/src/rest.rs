use crate::links::{decorate_links, LinkSigner};
use crate::ops::{
    ApiOps, Caller, CharacterCreateInput, CharacterUpdateInput, FollowUpAction, JobCreateInput,
    LayerEditInput, OutputFileInfo,
};
use crate::problem::ApiProblem;
use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use flowdock_domain::{
    ApiScope, ImageUpscaleTarget, API_JSON_MAX_BYTES, API_WAIT_DEFAULT_SEC, API_WAIT_MAX_SEC,
    EDIT_VIDEO_MAX_BYTES, IDEMPOTENCY_RE, IMAGE_UPLOAD_MAX_BYTES,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

#[derive(Clone)]
pub struct RestState {
    pub ops: Arc<dyn ApiOps>,
    pub signer: LinkSigner,
    pub now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
}

#[derive(Clone)]
pub struct RequestCtx {
    pub caller: Caller,
    pub base_url: String,
}

fn send_decorated(
    state: &RestState,
    ctx: &RequestCtx,
    status: StatusCode,
    val: Value,
    extra_headers: Vec<(&'static str, String)>,
) -> Response {
    let now = (state.now_ms)();
    let decorated = decorate_links(val, &state.signer, &ctx.base_url, &ctx.caller.key_id, now);
    let body = serde_json::to_vec(&decorated).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = (status, body).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    for (k, v) in extra_headers {
        if let (Ok(name), Ok(val)) = (
            header::HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            resp.headers_mut().insert(name, val);
        }
    }
    resp
}

fn require_idempotency_key(headers: &HeaderMap) -> Result<String, ApiProblem> {
    let raw = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            ApiProblem::bad_request(
                "idempotency_required",
                "Missing Idempotency-Key",
                "Mutating requests require an Idempotency-Key header.",
            )
        })?;
    if !IDEMPOTENCY_RE.is_match(raw) {
        return Err(ApiProblem::bad_request(
            "bad_request",
            "Invalid Idempotency-Key",
            "Idempotency-Key must be 1-200 visible ASCII characters.",
        ));
    }
    Ok(raw.to_string())
}

fn parse_json_body<T: serde::de::DeserializeOwned>(
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<T, ApiProblem> {
    if body.len() > API_JSON_MAX_BYTES {
        return Err(ApiProblem::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "JSON body too large",
            Some(format!("Max JSON size is {} bytes", API_JSON_MAX_BYTES)),
        ));
    }
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !ct.to_ascii_lowercase().starts_with("application/json") {
        return Err(ApiProblem::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "Content-Type: application/json required",
            None,
        ));
    }
    serde_json::from_slice(body).map_err(|e| {
        ApiProblem::bad_request("bad_request", "Invalid JSON", format!("Malformed JSON: {e}"))
    })
}

pub async fn get_status(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Read)?;
    let val = state.ops.status().await?;
    Ok(send_decorated(&state, &ctx, StatusCode::OK, val, vec![]))
}

pub async fn get_models(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Read)?;
    let val = state.ops.models().await?;
    Ok(send_decorated(&state, &ctx, StatusCode::OK, val, vec![]))
}

pub async fn get_voices(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Read)?;
    let val = state.ops.voices().await?;
    Ok(send_decorated(&state, &ctx, StatusCode::OK, val, vec![]))
}

pub async fn get_characters(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Read)?;
    let val = state.ops.characters().await?;
    Ok(send_decorated(&state, &ctx, StatusCode::OK, val, vec![]))
}

pub async fn post_character(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Characters)?;
    let input: CharacterCreateInput = parse_json_body(&headers, &body)?;
    let val = state.ops.create_character(&ctx.caller, input).await?;
    Ok(send_decorated(&state, &ctx, StatusCode::CREATED, val, vec![]))
}

pub async fn patch_character(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Characters)?;
    let input: CharacterUpdateInput = parse_json_body(&headers, &body)?;
    let val = state.ops.update_character(&ctx.caller, &id, input).await?;
    Ok(send_decorated(&state, &ctx, StatusCode::OK, val, vec![]))
}

fn sanitize_filename(headers: &HeaderMap, fallback: &str) -> String {
    let raw = headers
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    if clean.is_empty() {
        fallback.to_string()
    } else {
        clean
    }
}

pub async fn post_reference(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Generate)?;
    let ct = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    match ct.as_str() {
        "image/png" | "image/jpeg" | "image/webp" => {
            if body.is_empty() {
                return Err(ApiProblem::invalid(
                    "Empty image body",
                    Default::default(),
                ));
            }
            if body.len() as u64 > IMAGE_UPLOAD_MAX_BYTES {
                return Err(ApiProblem::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "too_large",
                    "Image too large",
                    Some("Max image size is 20 MB".into()),
                ));
            }
            let ext = if ct == "image/jpeg" { "jpg" } else { &ct[6..] };
            let name = sanitize_filename(&headers, &format!("ref.{ext}"));
            let val = state
                .ops
                .upload_image(&ctx.caller, &name, body.to_vec())
                .await?;
            Ok(send_decorated(&state, &ctx, StatusCode::CREATED, val, vec![]))
        }
        "video/mp4" | "video/quicktime" | "video/x-msvideo" | "video/x-ms-wmv" => {
            let confirmed = headers
                .get("x-rights-confirmed")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.eq_ignore_ascii_case("true"));
            if !confirmed {
                return Err(ApiProblem::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "rights_required",
                    "Video rights confirmation required",
                    Some("Send X-Rights-Confirmed: true to confirm rights to use this video.".into()),
                ));
            }
            if body.len() as u64 > EDIT_VIDEO_MAX_BYTES {
                return Err(ApiProblem::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "too_large",
                    "Video too large",
                    Some("Max video size is 1 GB".into()),
                ));
            }
            let ext = match ct.as_str() {
                "video/mp4" => "mp4",
                "video/quicktime" => "mov",
                "video/x-msvideo" => "avi",
                "video/x-ms-wmv" => "wmv",
                _ => "mp4",
            };
            let upload_dir = state.ops.upload_dir();
            tokio::fs::create_dir_all(&upload_dir)
                .await
                .map_err(|e| ApiProblem::internal(format!("Upload dir error: {e}")))?;
            let tmp: PathBuf = upload_dir.join(format!("{}.{ext}", Uuid::new_v4()));
            tokio::fs::write(&tmp, &body)
                .await
                .map_err(|e| ApiProblem::internal(format!("Failed to stage video: {e}")))?;
            let name = sanitize_filename(&headers, &format!("video.{ext}"));
            let res = state.ops.upload_video(&ctx.caller, &name, &tmp).await;
            let _ = tokio::fs::remove_file(&tmp).await;
            let val = res?;
            Ok(send_decorated(&state, &ctx, StatusCode::CREATED, val, vec![]))
        }
        _ => Err(ApiProblem::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "Unsupported media type",
            Some("Supported: image/png, image/jpeg, image/webp, video/mp4, video/quicktime, video/x-msvideo, video/x-ms-wmv".into()),
        )),
    }
}

pub async fn post_job(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Generate)?;
    let idem = require_idempotency_key(&headers)?;
    let input: JobCreateInput = parse_json_body(&headers, &body)?;
    let res = state.ops.create_job(&ctx.caller, input, &idem).await?;
    let status = if res.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    let mut hdrs = Vec::new();
    if let Some(id) = res.value.get("id").and_then(|v| v.as_str()) {
        hdrs.push(("location", format!("/v1/jobs/{id}")));
    }
    if !res.created {
        hdrs.push(("idempotent-replayed", "true".into()));
    }
    Ok(send_decorated(&state, &ctx, status, res.value, hdrs))
}

#[derive(Deserialize)]
pub struct ListJobsQuery {
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

pub async fn list_jobs(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    Query(q): Query<ListJobsQuery>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Read)?;
    let val = state
        .ops
        .list_jobs(&ctx.caller, q.limit, q.cursor.as_deref())
        .await?;
    Ok(send_decorated(&state, &ctx, StatusCode::OK, val, vec![]))
}

pub async fn get_job(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    AxumPath(id): AxumPath<String>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Read)?;
    let val = state.ops.get_job(&ctx.caller, &id).await?;
    Ok(send_decorated(&state, &ctx, StatusCode::OK, val, vec![]))
}

#[derive(Deserialize)]
pub struct WaitQuery {
    pub timeout: Option<u64>,
}

pub async fn wait_job(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<WaitQuery>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Read)?;
    let timeout_sec = q
        .timeout
        .unwrap_or(API_WAIT_DEFAULT_SEC)
        .min(API_WAIT_MAX_SEC);
    let res = state.ops.wait_job(&ctx.caller, &id, timeout_sec).await?;
    Ok(send_decorated(
        &state,
        &ctx,
        StatusCode::OK,
        res.job,
        vec![("x-wait-result", res.result.as_str().to_string())],
    ))
}

pub async fn cancel_job(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    AxumPath(id): AxumPath<String>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Generate)?;
    let val = state.ops.cancel_job(&ctx.caller, &id).await?;
    Ok(send_decorated(&state, &ctx, StatusCode::OK, val, vec![]))
}

#[derive(Deserialize)]
pub struct PromptInput {
    pub prompt: String,
}

pub async fn extend_output(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Generate)?;
    let idem = require_idempotency_key(&headers)?;
    let input: PromptInput = parse_json_body(&headers, &body)?;
    let res = state
        .ops
        .follow_up(&ctx.caller, &id, FollowUpAction::Extend, &input.prompt, &idem)
        .await?;
    let status = if res.created { StatusCode::CREATED } else { StatusCode::OK };
    let mut hdrs = Vec::new();
    if !res.created {
        hdrs.push(("idempotent-replayed", "true".into()));
    }
    Ok(send_decorated(&state, &ctx, status, res.value, hdrs))
}

pub async fn edit_output(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Generate)?;
    let idem = require_idempotency_key(&headers)?;
    let input: PromptInput = parse_json_body(&headers, &body)?;
    let res = state
        .ops
        .follow_up(&ctx.caller, &id, FollowUpAction::Edit, &input.prompt, &idem)
        .await?;
    let status = if res.created { StatusCode::CREATED } else { StatusCode::OK };
    let mut hdrs = Vec::new();
    if !res.created {
        hdrs.push(("idempotent-replayed", "true".into()));
    }
    Ok(send_decorated(&state, &ctx, status, res.value, hdrs))
}

pub async fn upscale_output(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Generate)?;
    let idem = require_idempotency_key(&headers)?;
    let target: Option<ImageUpscaleTarget> = if body.is_empty() {
        None
    } else {
        #[derive(Deserialize)]
        struct BodyTarget {
            target: Option<ImageUpscaleTarget>,
        }
        parse_json_body::<BodyTarget>(&headers, &body)?.target
    };
    let res = state
        .ops
        .upscale_with_target(&ctx.caller, &id, target, &idem)
        .await?;
    let status = if res.created { StatusCode::CREATED } else { StatusCode::OK };
    let mut hdrs = Vec::new();
    if !res.created {
        hdrs.push(("idempotent-replayed", "true".into()));
    }
    Ok(send_decorated(&state, &ctx, status, res.value, hdrs))
}

pub async fn get_output_segments(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    AxumPath(id): AxumPath<String>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Read)?;
    let val = state.ops.detect_objects(&ctx.caller, &id).await?;
    Ok(send_decorated(&state, &ctx, StatusCode::OK, val, vec![]))
}

pub async fn post_output_layer(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Generate)?;
    let idem = require_idempotency_key(&headers)?;
    let mut val: Value = parse_json_body(&headers, &body)?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert("outputId".into(), Value::String(id));
    }
    let input: LayerEditInput = serde_json::from_value(val).map_err(|e| {
        ApiProblem::bad_request("bad_request", "Invalid layer edit body", format!("{e}"))
    })?;
    let res = state.ops.layer_edit(&ctx.caller, input, &idem).await?;
    let status = if res.created { StatusCode::CREATED } else { StatusCode::OK };
    Ok(send_decorated(&state, &ctx, status, res.value, vec![]))
}

/// Server-Sent Events stream for real-time job progress, completions, and `needs_human` holds.
pub async fn get_events(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Read)?;
    let cursor = q
        .get("cursor")
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let once = q
        .get("once")
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    let backlog = state.ops.poll_events(&ctx.caller, cursor, 0).await?;
    let (mut writer, reader) = tokio::io::duplex(32 * 1024);
    let rx = state.ops.subscribe_events();
    let owner = ctx.caller.owner.clone();

    tokio::spawn(async move {
        let mut last_seq = cursor;
        if let Some(arr) = backlog.get("events").and_then(|v| v.as_array()) {
            for ev in arr {
                let seq = ev.get("seq").and_then(|v| v.as_u64()).unwrap_or(last_seq);
                let kind = ev.get("kind").and_then(|v| v.as_str()).unwrap_or("event");
                let frame = format!(
                    "id: {seq}\nevent: {kind}\ndata: {}\n\n",
                    serde_json::to_string(ev).unwrap_or_else(|_| "{}".into())
                );
                if writer.write_all(frame.as_bytes()).await.is_err() || writer.flush().await.is_err() {
                    return;
                }
                last_seq = last_seq.max(seq);
            }
        }
        if once {
            return;
        }
        let Some(mut bcast) = rx else {
            return;
        };
        let mut keepalive = tokio::time::interval(std::time::Duration::from_secs(15));
        keepalive.tick().await;
        loop {
            tokio::select! {
                _ = keepalive.tick() => {
                    if writer.write_all(b": keepalive\n\n").await.is_err() || writer.flush().await.is_err() {
                        break;
                    }
                }
                recv = bcast.recv() => {
                    match recv {
                        Ok(ev) => {
                            if ev.seq <= last_seq {
                                continue;
                            }
                            if ev.owner.is_some() && ev.owner.as_deref() != Some(owner.as_str()) {
                                continue;
                            }
                            last_seq = ev.seq;
                            let frame = format!(
                                "id: {}\nevent: {}\ndata: {}\n\n",
                                ev.seq,
                                ev.kind,
                                serde_json::to_string(&ev).unwrap_or_else(|_| "{}".into())
                            );
                            if writer.write_all(frame.as_bytes()).await.is_err() || writer.flush().await.is_err() {
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(tokio_util::io::ReaderStream::new(reader)))
        .map_err(|e| ApiProblem::internal(format!("SSE build failed: {e}")))
}

pub async fn get_output_content(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    method: Method,
    AxumPath(id): AxumPath<String>,
    headers: HeaderMap,
    Query(_q): Query<HashMap<String, String>>,
) -> Result<Response, ApiProblem> {
    ctx.caller.require_scope(ApiScope::Read)?;
    let info: OutputFileInfo = state.ops.output_file(&ctx.caller, &id).await?;
    let meta = tokio::fs::metadata(&info.path)
        .await
        .map_err(|_| ApiProblem::new(StatusCode::GONE, "file_missing", "File missing", None))?;
    let total = meta.len();

    let range_hdr = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (status, start, end) = if let Some(r) = range_hdr {
        parse_byte_range(r, total)?
    } else {
        (StatusCode::OK, 0, total.saturating_sub(1))
    };
    let len = if total == 0 { 0 } else { end - start + 1 };

    let body = if method == Method::HEAD || total == 0 {
        Body::empty()
    } else {
        let mut f = tokio::fs::File::open(&info.path)
            .await
            .map_err(|_| ApiProblem::new(StatusCode::GONE, "file_missing", "File missing", None))?;
        f.seek(SeekFrom::Start(start))
            .await
            .map_err(|e| ApiProblem::internal(format!("Seek failed: {e}")))?;
        let limited = tokio::io::AsyncReadExt::take(f, len);
        let stream = tokio_util::io::ReaderStream::with_capacity(limited, 64 * 1024);
        Body::from_stream(stream)
    };

    let mut resp = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, &info.mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(
            header::CONTENT_DISPOSITION,
            format!("inline; filename=\"{}\"", info.name.replace('"', "_")),
        );
    if status == StatusCode::PARTIAL_CONTENT {
        resp = resp.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{total}"),
        );
    }
    resp.body(body)
        .map_err(|e| ApiProblem::internal(format!("Response build failed: {e}")))
}

fn parse_byte_range(hdr: &str, total: u64) -> Result<(StatusCode, u64, u64), ApiProblem> {
    let spec = hdr
        .strip_prefix("bytes=")
        .ok_or_else(|| ApiProblem::new(StatusCode::RANGE_NOT_SATISFIABLE, "bad_range", "Invalid Range", None))?;
    let (s_str, e_str) = spec
        .split_once('-')
        .ok_or_else(|| ApiProblem::new(StatusCode::RANGE_NOT_SATISFIABLE, "bad_range", "Invalid Range", None))?;
    if total == 0 {
        return Err(ApiProblem::new(
            StatusCode::RANGE_NOT_SATISFIABLE,
            "bad_range",
            "Empty file",
            None,
        ));
    }
    let (start, end) = if s_str.is_empty() {
        let suffix: u64 = e_str
            .parse()
            .map_err(|_| ApiProblem::new(StatusCode::RANGE_NOT_SATISFIABLE, "bad_range", "Invalid Range", None))?;
        let start = total.saturating_sub(suffix);
        (start, total - 1)
    } else {
        let start: u64 = s_str
            .parse()
            .map_err(|_| ApiProblem::new(StatusCode::RANGE_NOT_SATISFIABLE, "bad_range", "Invalid Range", None))?;
        let end = if e_str.is_empty() {
            total - 1
        } else {
            e_str
                .parse::<u64>()
                .map_err(|_| ApiProblem::new(StatusCode::RANGE_NOT_SATISFIABLE, "bad_range", "Invalid Range", None))?
                .min(total - 1)
        };
        (start, end)
    };
    if start > end || start >= total {
        return Err(ApiProblem::new(
            StatusCode::RANGE_NOT_SATISFIABLE,
            "bad_range",
            "Range not satisfiable",
            None,
        ));
    }
    Ok((StatusCode::PARTIAL_CONTENT, start, end))
}
