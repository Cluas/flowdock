use flowdock_domain::{
    API_JSON_MAX_BYTES, API_PORT_DEFAULT, API_RATE_PER_MIN, API_WAIT_MAX_SEC,
};
use serde_json::{json, Value};

pub fn open_api_document(port: u16, version: &str, remote_base: Option<&str>) -> Value {
    let base = remote_base
        .map(String::from)
        .unwrap_or_else(|| format!("http://127.0.0.1:{}", if port == 0 { API_PORT_DEFAULT } else { port }));

    let problem_ref = json!({ "$ref": "#/components/schemas/Problem" });
    let common_errors = json!({
        "401": { "description": "Missing, invalid, or revoked API key", "content": { "application/problem+json": { "schema": problem_ref } } },
        "403": { "description": "Insufficient scope or forbidden Origin header", "content": { "application/problem+json": { "schema": problem_ref } } },
        "429": { "description": format!("Rate limit exceeded ({API_RATE_PER_MIN} req/min)"), "content": { "application/problem+json": { "schema": problem_ref } } }
    });

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "FlowDock Local API",
            "version": version,
            "description": format!(
                "Listening on {base}. Mutating endpoints require Idempotency-Key. JSON max {} KB, long-poll max {API_WAIT_MAX_SEC}s. Any Origin header is rejected (403).",
                API_JSON_MAX_BYTES / 1024
            )
        },
        "servers": [{ "url": base }],
        "security": [{ "bearer": [] }],
        "components": {
            "securitySchemes": {
                "bearer": { "type": "http", "scheme": "bearer", "description": "API key fsk_... or OAuth token fso_..." }
            },
            "schemas": {
                "Problem": {
                    "type": "object",
                    "required": ["type", "title", "status", "code"],
                    "properties": {
                        "type": { "type": "string" },
                        "title": { "type": "string" },
                        "status": { "type": "integer" },
                        "detail": { "type": "string" },
                        "code": { "type": "string" },
                        "errors": { "type": "object", "additionalProperties": { "type": "string" } }
                    }
                }
            }
        },
        "paths": {
            "/v1/health": { "get": { "summary": "Health check", "security": [], "responses": { "200": { "description": "OK" } } } },
            "/v1/openapi.json": { "get": { "summary": "OpenAPI 3.1 schema", "security": [], "responses": { "200": { "description": "OpenAPI JSON" } } } },
            "/v1/status": { "get": { "summary": "Profiles, queue, credits, eventCursor, and actionRequired (scope: read)", "responses": { "200": { "description": "Status" }, "401": common_errors["401"], "403": common_errors["403"], "429": common_errors["429"] } } },
            "/v1/events": { "get": { "summary": "Server-Sent Events (SSE) stream of job progress, completions, and needs_human alerts (?cursor=<seq>&once=1, scope: read)", "responses": { "200": { "description": "text/event-stream" } } } },
            "/v1/models": { "get": { "summary": "Supported models, 15 image aspect ratios, NB3 capabilities, and credit prices (scope: read)", "responses": { "200": { "description": "Models" } } } },
            "/v1/voices": { "get": { "summary": "30 preset voices (scope: read)", "responses": { "200": { "description": "Voices" } } } },
            "/v1/characters": {
                "get": { "summary": "List characters (scope: read)", "responses": { "200": { "description": "Characters" } } },
                "post": { "summary": "Create character (scope: characters)", "responses": { "201": { "description": "Created" } } }
            },
            "/v1/characters/{id}": {
                "patch": { "summary": "Update character (scope: characters)", "responses": { "200": { "description": "Updated" } } }
            },
            "/v1/references": {
                "post": { "summary": "Upload reference image (<=20MB) or video (<=1GB with X-Rights-Confirmed: true) (scope: generate)", "responses": { "201": { "description": "Uploaded" } } }
            },
            "/v1/jobs": {
                "post": { "summary": "Create generation job (scope: generate, requires Idempotency-Key)", "responses": { "201": { "description": "Queued" }, "200": { "description": "Idempotent replay" } } },
                "get": { "summary": "List jobs owned by this key (scope: read)", "responses": { "200": { "description": "Job list" } } }
            },
            "/v1/jobs/{id}": { "get": { "summary": "Get job (scope: read)", "responses": { "200": { "description": "Job" } } } },
            "/v1/jobs/{id}/wait": { "get": { "summary": "Long-poll job up to 50s (scope: read)", "responses": { "200": { "description": "Job" } } } },
            "/v1/jobs/{id}/cancel": { "post": { "summary": "Cancel job (scope: generate)", "responses": { "200": { "description": "Cancelled" } } } },
            "/v1/outputs/{id}/extend": { "post": { "summary": "Extend video (scope: generate, requires Idempotency-Key)", "responses": { "201": { "description": "Queued" } } } },
            "/v1/outputs/{id}/edit": { "post": { "summary": "Edit video or image (scope: generate, requires Idempotency-Key)", "responses": { "201": { "description": "Queued" } } } },
            "/v1/outputs/{id}/upscale": { "post": { "summary": "Upscale video (720p/1080p) or image (optional target: 2k|4k|8k) (scope: generate, requires Idempotency-Key)", "responses": { "201": { "description": "Queued" } } } },
            "/v1/outputs/{id}/segments": { "get": { "summary": "Detect or fetch Nano Banana 3 object segments on an image output (?refresh=1, scope: read)", "responses": { "200": { "description": "Segments" } } } },
            "/v1/outputs/{id}/layer": { "post": { "summary": "Run Nano Banana 3 layer/spatial control (edit, remove_background, extract_layer, recolor, remove_object, transform) (scope: generate, requires Idempotency-Key)", "responses": { "201": { "description": "Queued" } } } },
            "/v1/outputs/{id}/content": { "get": { "summary": "Download output file with Range support (scope: read or signed link)", "responses": { "200": { "description": "File" }, "206": { "description": "Partial content" } } } }
        }
    })
}
