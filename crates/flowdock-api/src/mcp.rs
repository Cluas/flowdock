use crate::links::decorate_links;
use crate::ops::{CharacterCreateInput, FollowUpAction, JobCreateInput};
use crate::problem::ApiProblem;
use crate::rest::{RequestCtx, RestState};
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use bytes::Bytes;
use flowdock_domain::{
    sniff_media, ApiScope, FlowKind, API_GUIDE_URI, API_WAIT_DEFAULT_SEC, API_WAIT_MAX_SEC,
    EDIT_VIDEO_MAX_BYTES, IDEMPOTENCY_RE, IMAGE_UPLOAD_MAX_BYTES, MCP_TOOL_NAMES,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;
use uuid::Uuid;

pub const MCP_BODY_MAX: usize = 28 * 1024 * 1024;
pub const MCP_BATCH_MAX: usize = 10;
const SUPPORTED_VERSIONS: &[&str] = &["2025-03-26", "2024-11-05"];
const EDIT_VIDEO_EXTS: &[&str] = &["mp4", "mov", "avi", "wmv"];

#[derive(Deserialize)]
struct RpcMessage {
    jsonrpc: Option<Value>,
    id: Option<Value>,
    method: Option<Value>,
    params: Option<Value>,
}

fn rpc_ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_err(id: Value, code: i64, message: impl Into<String>, data: Option<Value>) -> Value {
    let mut err = json!({ "code": code, "message": message.into() });
    if let Some(d) = data {
        err.as_object_mut().unwrap().insert("data".into(), d);
    }
    json!({ "jsonrpc": "2.0", "id": id, "error": err })
}

fn tool_scope(name: &str) -> Option<ApiScope> {
    match name {
        "flow_status" | "flow_models" | "flow_get_job" | "flow_wait_job" | "flow_list_jobs"
        | "flow_list_characters" | "flow_list_voices" => Some(ApiScope::Read),
        "flow_upload_reference" | "flow_generate" | "flow_cancel_job" | "flow_extend_video"
        | "flow_edit_video" | "flow_upscale" => Some(ApiScope::Generate),
        "flow_create_character" => Some(ApiScope::Characters),
        _ => None,
    }
}

fn tool_schema(name: &str) -> Value {
    match name {
        "flow_status" | "flow_models" | "flow_list_characters" | "flow_list_voices" => {
            json!({ "type": "object", "properties": {}, "additionalProperties": false })
        }
        "flow_upload_reference" => json!({
            "type": "object",
            "properties": {
                "file_path": { "type": "string" },
                "data_base64": { "type": "string" },
                "name": { "type": "string" },
                "rights_confirmed": { "type": "boolean" }
            }
        }),
        "flow_generate" => json!({
            "type": "object",
            "required": ["request_id", "mode", "prompt", "model", "aspect"],
            "properties": {
                "request_id": { "type": "string" },
                "mode": { "type": "string" },
                "prompt": { "type": "string" },
                "model": { "type": "string" },
                "aspect": { "type": "string" },
                "count": { "type": "integer", "minimum": 1, "maximum": 4 },
                "resolution": { "type": "string" },
                "durationSec": { "type": "integer" },
                "startImage": { "type": "string" },
                "endImage": { "type": "string" },
                "refImages": { "type": "array", "items": { "type": "string" } },
                "characters": { "type": "array", "items": { "type": "string" } },
                "editVideo": { "type": "string" }
            }
        }),
        "flow_get_job" | "flow_cancel_job" => json!({
            "type": "object",
            "required": ["job_id"],
            "properties": { "job_id": { "type": "string" } }
        }),
        "flow_wait_job" => json!({
            "type": "object",
            "required": ["job_id"],
            "properties": {
                "job_id": { "type": "string" },
                "timeout_sec": { "type": "integer", "minimum": 0, "maximum": API_WAIT_MAX_SEC }
            }
        }),
        "flow_list_jobs" => json!({
            "type": "object",
            "properties": {
                "limit": { "type": "integer" },
                "cursor": { "type": "string" }
            }
        }),
        "flow_extend_video" | "flow_edit_video" => json!({
            "type": "object",
            "required": ["request_id", "output_id", "prompt"],
            "properties": {
                "request_id": { "type": "string" },
                "output_id": { "type": "string" },
                "prompt": { "type": "string" }
            }
        }),
        "flow_upscale" => json!({
            "type": "object",
            "required": ["request_id", "output_id"],
            "properties": {
                "request_id": { "type": "string" },
                "output_id": { "type": "string" }
            }
        }),
        "flow_create_character" => json!({
            "type": "object",
            "required": ["name", "personality", "voice"],
            "properties": {
                "name": { "type": "string" },
                "personality": { "type": "string" },
                "portrait": { "type": "string" },
                "body": { "type": "string" },
                "voice": { "type": "object" }
            }
        }),
        _ => json!({ "type": "object" }),
    }
}

pub fn tool_list_json() -> Vec<Value> {
    MCP_TOOL_NAMES
        .iter()
        .map(|(name, desc)| {
            json!({
                "name": name,
                "description": desc,
                "inputSchema": tool_schema(name),
            })
        })
        .collect()
}

pub async fn handle_mcp(
    State(state): State<RestState>,
    axum::Extension(ctx): axum::Extension<RequestCtx>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiProblem> {
    if let Some(pv) = headers.get("mcp-protocol-version").and_then(|v| v.to_str().ok())
        && !SUPPORTED_VERSIONS.contains(&pv)
    {
        return Err(ApiProblem::bad_request(
            "bad_request",
            "Unsupported MCP protocol version",
            format!("Supported: {}", SUPPORTED_VERSIONS.join(", ")),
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
    if body.len() > MCP_BODY_MAX {
        return Err(ApiProblem::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "too_large",
            "MCP body too large",
            None,
        ));
    }
    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return Ok(json_response(
                StatusCode::BAD_REQUEST,
                rpc_err(Value::Null, -32700, "Parse error", None),
            ));
        }
    };

    let is_batch = parsed.is_array();
    let messages = match parsed {
        Value::Array(arr) => arr,
        other => vec![other],
    };
    if messages.is_empty() {
        return Ok(json_response(
            StatusCode::BAD_REQUEST,
            rpc_err(Value::Null, -32600, "Invalid Request", None),
        ));
    }
    if messages.len() > MCP_BATCH_MAX {
        return Ok(json_response(
            StatusCode::BAD_REQUEST,
            rpc_err(
                Value::Null,
                -32600,
                format!("Batch too large: max {MCP_BATCH_MAX}"),
                None,
            ),
        ));
    }

    let mut replies = Vec::new();
    for msg_val in messages {
        let Ok(msg) = serde_json::from_value::<RpcMessage>(msg_val) else {
            replies.push(rpc_err(Value::Null, -32600, "Invalid Request", None));
            continue;
        };
        if msg.jsonrpc.as_ref().and_then(|v| v.as_str()) != Some("2.0") {
            replies.push(rpc_err(Value::Null, -32600, "Invalid Request", None));
            continue;
        }
        let Some(method) = msg.method.as_ref().and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(id) = msg.id.filter(|v| !v.is_null()) else {
            // Notification -> no reply
            continue;
        };
        let params = msg.params.unwrap_or_else(|| json!({}));
        replies.push(dispatch_rpc(&state, &ctx, id, method, params).await);
    }

    if replies.is_empty() {
        return Ok(StatusCode::ACCEPTED.into_response());
    }
    let payload = if is_batch {
        Value::Array(replies)
    } else {
        replies.into_iter().next().unwrap()
    };
    Ok(json_response(StatusCode::OK, payload))
}

fn json_response(status: StatusCode, val: Value) -> Response {
    let bytes = serde_json::to_vec(&val).unwrap_or_else(|_| b"{}".to_vec());
    let mut resp = (status, bytes).into_response();
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    resp
}

async fn dispatch_rpc(
    state: &RestState,
    ctx: &RequestCtx,
    id: Value,
    method: &str,
    params: Value,
) -> Value {
    match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let proto = if SUPPORTED_VERSIONS.contains(&asked) {
                asked
            } else {
                SUPPORTED_VERSIONS[0]
            };
            rpc_ok(
                id,
                json!({
                    "protocolVersion": proto,
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "resources": { "listChanged": false, "subscribe": false }
                    },
                    "serverInfo": {
                        "name": "flowdock",
                        "title": "FlowDock",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": format!("Read resource {API_GUIDE_URI} before generating.")
                }),
            )
        }
        "ping" => rpc_ok(id, json!({})),
        "tools/list" => rpc_ok(id, json!({ "tools": tool_list_json() })),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let Some(scope) = tool_scope(name) else {
                return rpc_err(id, -32602, format!("Unknown tool: {name}"), None);
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match run_tool(state, ctx, name, scope, args).await {
                Ok(val) => {
                    let now = (state.now_ms)();
                    let decorated =
                        decorate_links(val, &state.signer, &ctx.base_url, &ctx.caller.key_id, now);
                    let text = serde_json::to_string_pretty(&decorated).unwrap_or_default();
                    rpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "structuredContent": decorated
                        }),
                    )
                }
                Err(prob) => {
                    let body = serde_json::to_value(prob.body(None)).unwrap_or_default();
                    let text = serde_json::to_string_pretty(&body).unwrap_or_default();
                    rpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "structuredContent": body,
                            "isError": true
                        }),
                    )
                }
            }
        }
        "resources/list" => rpc_ok(
            id,
            json!({
                "resources": [{
                    "uri": API_GUIDE_URI,
                    "name": "guide",
                    "title": "Agent Guide",
                    "description": "Credit rules, idempotency, models, and error codes.",
                    "mimeType": "text/markdown"
                }]
            }),
        ),
        "resources/templates/list" => rpc_ok(id, json!({ "resourceTemplates": [] })),
        "resources/read" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("");
            if uri != API_GUIDE_URI {
                return rpc_err(id, -32002, "Resource not found", Some(json!({ "uri": uri })));
            }
            let remote_url = if ctx.caller.remote {
                Some(ctx.base_url.as_str())
            } else {
                None
            };
            rpc_ok(
                id,
                json!({
                    "contents": [{
                        "uri": API_GUIDE_URI,
                        "mimeType": "text/markdown",
                        "text": state.ops.agent_guide(remote_url)
                    }]
                }),
            )
        }
        _ => rpc_err(id, -32601, format!("Method not found: {method}"), None),
    }
}

fn require_request_id(args: &Value) -> Result<String, ApiProblem> {
    let rid = args
        .get("request_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            ApiProblem::bad_request(
                "idempotency_required",
                "Missing request_id",
                "Provide request_id for idempotent execution.",
            )
        })?;
    if !IDEMPOTENCY_RE.is_match(rid) {
        return Err(ApiProblem::bad_request(
            "bad_request",
            "Invalid request_id",
            "request_id must be 1-200 visible ASCII characters.",
        ));
    }
    Ok(rid.to_string())
}

async fn run_tool(
    state: &RestState,
    ctx: &RequestCtx,
    name: &str,
    scope: ApiScope,
    args: Value,
) -> Result<Value, ApiProblem> {
    ctx.caller.require_scope(scope)?;
    match name {
        "flow_status" => state.ops.status().await,
        "flow_models" => state.ops.models().await,
        "flow_list_characters" => state.ops.characters().await,
        "flow_list_voices" => state.ops.voices().await,
        "flow_create_character" => {
            let input: CharacterCreateInput = serde_json::from_value(args).map_err(|e| {
                ApiProblem::invalid(format!("Invalid character args: {e}"), Default::default())
            })?;
            state.ops.create_character(&ctx.caller, input).await
        }
        "flow_get_job" => {
            let id = args
                .get("job_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ApiProblem::invalid("job_id required", Default::default()))?;
            state.ops.get_job(&ctx.caller, id).await
        }
        "flow_wait_job" => {
            let id = args
                .get("job_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ApiProblem::invalid("job_id required", Default::default()))?;
            let timeout = args
                .get("timeout_sec")
                .and_then(|v| v.as_u64())
                .unwrap_or(API_WAIT_DEFAULT_SEC)
                .min(API_WAIT_MAX_SEC);
            let res = state.ops.wait_job(&ctx.caller, id, timeout).await?;
            let mut obj = res.job;
            if let Some(map) = obj.as_object_mut() {
                map.insert(
                    "waitResult".into(),
                    Value::String(res.result.as_str().to_string()),
                );
            }
            Ok(obj)
        }
        "flow_list_jobs" => {
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            let cursor = args.get("cursor").and_then(|v| v.as_str());
            state.ops.list_jobs(&ctx.caller, limit, cursor).await
        }
        "flow_cancel_job" => {
            let id = args
                .get("job_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ApiProblem::invalid("job_id required", Default::default()))?;
            state.ops.cancel_job(&ctx.caller, id).await
        }
        "flow_generate" => {
            let rid = require_request_id(&args)?;
            let input: JobCreateInput = serde_json::from_value(args).map_err(|e| {
                ApiProblem::invalid(format!("Invalid job args: {e}"), Default::default())
            })?;
            let res = state.ops.create_job(&ctx.caller, input, &rid).await?;
            let mut val = res.value;
            if let Some(map) = val.as_object_mut() {
                map.insert("replayed".into(), Value::Bool(!res.created));
            }
            Ok(val)
        }
        "flow_extend_video" | "flow_edit_video" => {
            let rid = require_request_id(&args)?;
            let output_id = args
                .get("output_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ApiProblem::invalid("output_id required", Default::default()))?;
            let prompt = args
                .get("prompt")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ApiProblem::invalid("prompt required", Default::default()))?;
            let action = if name == "flow_extend_video" {
                FollowUpAction::Extend
            } else {
                FollowUpAction::Edit
            };
            let res = state
                .ops
                .follow_up(&ctx.caller, output_id, action, prompt, &rid)
                .await?;
            let mut val = res.value;
            if let Some(map) = val.as_object_mut() {
                map.insert("replayed".into(), Value::Bool(!res.created));
            }
            Ok(val)
        }
        "flow_upscale" => {
            let rid = require_request_id(&args)?;
            let output_id = args
                .get("output_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ApiProblem::invalid("output_id required", Default::default()))?;
            let res = state.ops.upscale(&ctx.caller, output_id, &rid).await?;
            let mut val = res.value;
            if let Some(map) = val.as_object_mut() {
                map.insert("replayed".into(), Value::Bool(!res.created));
            }
            Ok(val)
        }
        "flow_upload_reference" => upload_reference_mcp(state, ctx, args).await,
        _ => Err(ApiProblem::internal("Unknown tool")),
    }
}

async fn upload_reference_mcp(
    state: &RestState,
    ctx: &RequestCtx,
    args: Value,
) -> Result<Value, ApiProblem> {
    let custom_name = args
        .get("name")
        .and_then(|v| v.as_str())
        .map(String::from);

    if let Some(b64) = args.get("data_base64").and_then(|v| v.as_str()) {
        let data = STANDARD
            .decode(b64)
            .map_err(|_| ApiProblem::invalid("Invalid base64 data", Default::default()))?;
        if data.len() as u64 > IMAGE_UPLOAD_MAX_BYTES {
            return Err(ApiProblem::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "Image too large (max 20 MB)",
                None,
            ));
        }
        let head = &data[..data.len().min(32)];
        let Some(sniffed) = sniff_media(head) else {
            return Err(ApiProblem::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                "Only JPG/PNG/WebP images accepted via data_base64",
                None,
            ));
        };
        if sniffed.kind != FlowKind::Image {
            return Err(ApiProblem::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                "Only images accepted via data_base64",
                None,
            ));
        }
        let name = custom_name.unwrap_or_else(|| format!("ref.{}", sniffed.ext));
        return state.ops.upload_image(&ctx.caller, &name, data).await;
    }

    let file_path = args
        .get("file_path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            ApiProblem::invalid(
                "Either file_path or data_base64 is required",
                Default::default(),
            )
        })?;

    if ctx.caller.remote {
        return Err(ApiProblem::forbidden(
            "remote_file_path",
            "file_path is not allowed on remote calls",
            "Remote callers must send images via data_base64 or videos via POST /v1/references.",
        ));
    }

    let canonical = tokio::fs::canonicalize(file_path).await.map_err(|_| {
        ApiProblem::invalid(
            "File cannot be read or does not exist",
            [("file_path".into(), "File not found".into())].into(),
        )
    })?;

    for private_dir in state.ops.private_dirs() {
        let priv_canon = tokio::fs::canonicalize(&private_dir)
            .await
            .unwrap_or(private_dir);
        if canonical.starts_with(&priv_canon) {
            return Err(ApiProblem::forbidden(
                "forbidden_path",
                "Access to FlowDock internal directories is forbidden",
                "file_path cannot point inside FlowDock data or library directories.",
            ));
        }
    }

    let meta = tokio::fs::metadata(&canonical).await.map_err(|_| {
        ApiProblem::invalid("File cannot be read", Default::default())
    })?;
    if !meta.is_file() {
        return Err(ApiProblem::invalid("Path is not a regular file", Default::default()));
    }

    let bytes = tokio::fs::read(&canonical)
        .await
        .map_err(|e| ApiProblem::invalid(format!("Failed to read file: {e}"), Default::default()))?;
    let head = &bytes[..bytes.len().min(32)];
    let sniffed = sniff_media(head);
    let ext = Path::new(&canonical)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let name = custom_name
        .or_else(|| {
            Path::new(file_path)
                .file_name()
                .and_then(|n| n.to_str())
                .map(String::from)
        })
        .unwrap_or_else(|| "upload".into());

    if sniffed.is_some_and(|s| s.kind == FlowKind::Image) {
        if bytes.len() as u64 > IMAGE_UPLOAD_MAX_BYTES {
            return Err(ApiProblem::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "Image too large (max 20 MB)",
                None,
            ));
        }
        return state.ops.upload_image(&ctx.caller, &name, bytes).await;
    }

    if EDIT_VIDEO_EXTS.contains(&ext.as_str()) {
        if args.get("rights_confirmed").and_then(|v| v.as_bool()) != Some(true) {
            return Err(ApiProblem::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "rights_required",
                "Video rights confirmation required",
                Some("Pass rights_confirmed: true".into()),
            ));
        }
        if bytes.len() as u64 > EDIT_VIDEO_MAX_BYTES {
            return Err(ApiProblem::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "too_large",
                "Video too large (max 1 GB)",
                None,
            ));
        }
        let upload_dir = state.ops.upload_dir();
        tokio::fs::create_dir_all(&upload_dir)
            .await
            .map_err(|e| ApiProblem::internal(format!("Upload dir error: {e}")))?;
        let staged = upload_dir.join(format!("{}.{ext}", Uuid::new_v4()));
        tokio::fs::write(&staged, &bytes)
            .await
            .map_err(|e| ApiProblem::internal(format!("Failed to stage video: {e}")))?;
        let res = state.ops.upload_video(&ctx.caller, &name, &staged).await;
        let _ = tokio::fs::remove_file(&staged).await;
        return res;
    }

    Err(ApiProblem::new(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "unsupported_media_type",
        "Unsupported file type",
        Some("Expected JPG/PNG/WebP image or MP4/MOV/AVI/WMV video".into()),
    ))
}
