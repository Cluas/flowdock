use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use flowdock_domain::FlowKind;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct RpcFrame {
    pub rpc: String,
    pub data: Value,
    /// Error code Flow returned instead of data (e.g. 5 = not found).
    pub error: Option<i64>,
}

static UUID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?:_(?:720p_)?upsampled)?$")
        .unwrap()
});

static BATCH_EXEC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^https://flow\.google\.com/_/[A-Za-z]+/data/batchexecute\?").unwrap());

static SIGNED_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://flow-content\.google/(image|video|audio)/([0-9a-f-]{36}(?:_(?:720p_)?upsampled)?)\?")
        .unwrap()
});

static ASB_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://(?:lh3\.googleusercontent\.com|flow\.google\.com)/asb/[\w-]+").unwrap()
});

static ASB_SIZE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"=[\w-]+$").unwrap());

static MIME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(image|video|audio)/[a-z0-9.+-]+$").unwrap());

static PUBLIC_ERROR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"PUBLIC_ERROR_[A-Z0-9_]+").unwrap());

static VIDEO_UPLOAD_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://flow\.google\.com/upload/v1/flow/upload/video/[0-9a-f-]{36}\?").unwrap()
});

static DURATION_SEC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+(?:\.\d+)?)s$").unwrap());

pub fn is_flow_id(v: &str) -> bool {
    UUID_RE.is_match(v)
}

pub fn is_flow_id_val(v: &Value) -> bool {
    v.as_str().is_some_and(is_flow_id)
}

/// Generation submit RPC IDs and their roles.
pub const SUBMIT_RPCS: &[(&str, &str)] = &[
    ("ogiZ0b", "image"),
    ("YhhmEf", "text"),
    ("eb1hJf", "start"),
    ("nprQif", "start_end"),
    ("MZZa6b", "ingredients"),
    ("p0UkFb", "upscale"),
    ("fZytfe", "extend"),
    ("jIps6", "edit"),
    ("Z9cAtf", "image"),
];

pub fn submit_rpc_kind(rpc: &str) -> Option<&'static str> {
    SUBMIT_RPCS
        .iter()
        .find(|(id, _)| *id == rpc)
        .map(|(_, kind)| *kind)
}

pub fn is_submit_rpc(rpc: &str) -> bool {
    submit_rpc_kind(rpc).is_some()
}

pub const EXTEND_RPC: &str = "fZytfe";
pub const EDIT_RPC: &str = "jIps6";
pub const UPSCALE_RPC: &str = "p0UkFb";
pub const STATUS_RPC: &str = "iFxMud";
pub const STATUS_RPCS: &[&str] = &["iFxMud", "jwpduf"];
pub const MEDIA_RPC: &str = "as29s";
pub const CREDITS_RPC: &str = "nzlxg";

pub fn is_status_rpc(rpc: &str) -> bool {
    STATUS_RPCS.contains(&rpc)
}

pub const STATUS_PENDING: i64 = 6;
pub const STATUS_RUNNING: i64 = 2;
pub const STATUS_PROCESSING: i64 = 1;
pub const STATUS_DONE: i64 = 3;

pub fn is_finished_status(s: Option<i64>) -> bool {
    s == Some(STATUS_DONE)
}

pub fn is_failed_status(s: Option<i64>) -> bool {
    match s {
        None => false,
        Some(v) => v != STATUS_DONE && !matches!(v, 0 | STATUS_PROCESSING | STATUS_RUNNING | STATUS_PENDING),
    }
}

pub fn rpc_ids_of(raw_url: &str) -> Vec<String> {
    let Ok(parsed) = url::Url::parse(raw_url) else {
        return Vec::new();
    };
    parsed
        .query_pairs()
        .find(|(k, _)| k == "rpcids")
        .map(|(_, v)| {
            v.split(',')
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn is_batch_execute(url: &str) -> bool {
    BATCH_EXEC_RE.is_match(url)
}

/// Splits a Flow `batchexecute` response body into its `wrb.fr` frames.
pub fn parse_batch_execute(body: &str) -> Vec<RpcFrame> {
    let text = body
        .strip_prefix(")]}'")
        .unwrap_or(body)
        .trim_start();

    let mut frames = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if !l.starts_with('[') {
            continue;
        }
        let Ok(Value::Array(outer)) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        for f in outer {
            let Some(arr) = f.as_array() else {
                continue;
            };
            if arr.first().and_then(Value::as_str) != Some("wrb.fr") {
                continue;
            }
            let Some(rpc) = arr.get(1).and_then(Value::as_str) else {
                continue;
            };
            let data = match arr.get(2).and_then(Value::as_str) {
                Some(inner) => serde_json::from_str::<Value>(inner).unwrap_or(Value::Null),
                None => Value::Null,
            };
            let err_code = arr
                .get(5)
                .and_then(Value::as_array)
                .and_then(|e| e.first())
                .and_then(Value::as_i64);
            let error = if data.is_null() { err_code } else { None };
            frames.push(RpcFrame {
                rpc: rpc.to_string(),
                data,
                error,
            });
        }
    }
    frames
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignedKind {
    Image,
    Video,
    Audio,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedUrls {
    pub image: Option<String>,
    pub video: Option<String>,
    pub audio: Option<String>,
}

impl SignedUrls {
    pub fn get(&self, kind: FlowKind) -> Option<&str> {
        match kind {
            FlowKind::Image => self.image.as_deref(),
            FlowKind::Video => self.video.as_deref(),
        }
    }

    pub fn set_kind(&mut self, kind: SignedKind, url: String) {
        match kind {
            SignedKind::Image => self.image = Some(url),
            SignedKind::Video => self.video = Some(url),
            SignedKind::Audio => self.audio = Some(url),
        }
    }

    pub fn merge_from(&mut self, other: &SignedUrls) {
        if let Some(u) = &other.image {
            self.image = Some(u.clone());
        }
        if let Some(u) = &other.video {
            self.video = Some(u.clone());
        }
        if let Some(u) = &other.audio {
            self.audio = Some(u.clone());
        }
    }

    pub fn pick_media(&self) -> Self {
        Self {
            image: self.image.clone(),
            video: self.video.clone(),
            audio: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaState {
    pub media_id: String,
    pub item_id: Option<String>,
    pub project_id: Option<String>,
    pub status: Option<i64>,
    pub status_inferred: bool,
    pub bytes: Option<u64>,
    pub urls: SignedUrls,
}

pub fn is_asb_url(v: &str) -> bool {
    ASB_RE.is_match(v)
}

/// Full-size link for Flow's 12/2026 `/asb/<token>` URLs: images get `=s0`, videos/audio strip size suffixes.
pub fn asb_full(url: &str, kind: SignedKind) -> String {
    let base = ASB_SIZE_RE.replace(url, "");
    match kind {
        SignedKind::Image => format!("{base}=s0"),
        SignedKind::Video | SignedKind::Audio => base.into_owned(),
    }
}

fn is_media_entry(arr: &[Value]) -> bool {
    arr.len() >= 3
        && is_flow_id_val(&arr[0])
        && is_flow_id_val(&arr[2])
        && (arr[1].is_null() || is_flow_id_val(&arr[1]))
}

fn asb_urls(entry: &[Value]) -> SignedUrls {
    let mut urls = Vec::new();
    let mut kinds = HashSet::new();

    fn walk(n: &Value, depth: usize, urls: &mut Vec<String>, kinds: &mut HashSet<SignedKind>) {
        match n {
            Value::String(s) => {
                if ASB_RE.is_match(s) {
                    urls.push(s.clone());
                } else if let Some(cap) = MIME_RE.captures(s) {
                    match &cap[1] {
                        "video" => {
                            kinds.insert(SignedKind::Video);
                        }
                        "audio" => {
                            kinds.insert(SignedKind::Audio);
                        }
                        _ => {
                            kinds.insert(SignedKind::Image);
                        }
                    }
                }
            }
            Value::Array(arr) if depth < 12 => {
                if depth > 0 && is_media_entry(arr) {
                    return;
                }
                for child in arr {
                    walk(child, depth + 1, urls, kinds);
                }
            }
            _ => {}
        }
    }

    for child in entry {
        walk(child, 1, &mut urls, &mut kinds);
    }

    if urls.is_empty() {
        return SignedUrls::default();
    }

    let main = entry
        .get(5)
        .and_then(Value::as_array)
        .and_then(|meta| meta.get(10))
        .and_then(Value::as_str)
        .filter(|s| is_asb_url(s))
        .map(ToString::to_string)
        .unwrap_or_else(|| urls[0].clone());

    let kind = if kinds.contains(&SignedKind::Video) {
        SignedKind::Video
    } else if kinds.contains(&SignedKind::Audio) {
        SignedKind::Audio
    } else {
        SignedKind::Image
    };

    let mut out = SignedUrls::default();
    out.set_kind(kind, asb_full(&main, kind));
    if kind == SignedKind::Video {
        if let Some(poster) = urls.iter().find(|u| *u != &main) {
            out.image = Some(asb_full(poster, SignedKind::Image));
        }
    }
    out
}

/// Maps `mediaId -> SignedUrls` for every `https://flow-content.google/...` URL inside `node`.
pub fn signed_urls(node: &Value) -> HashMap<String, SignedUrls> {
    let mut out = HashMap::new();
    collect_signed_urls(node, &mut out);
    out
}

fn collect_signed_urls(node: &Value, out: &mut HashMap<String, SignedUrls>) {
    match node {
        Value::String(s) => {
            if let Some(cap) = SIGNED_RE.captures(s) {
                let kind = match &cap[1] {
                    "image" => SignedKind::Image,
                    "video" => SignedKind::Video,
                    "audio" => SignedKind::Audio,
                    _ => return,
                };
                let media_id = cap[2].to_string();
                out.entry(media_id)
                    .or_default()
                    .set_kind(kind, s.clone());
            }
        }
        Value::Array(arr) => {
            for child in arr {
                collect_signed_urls(child, out);
            }
        }
        _ => {}
    }
}

fn status_of(meta: Option<&Value>) -> Option<i64> {
    let arr = meta?.as_array()?;
    let at = |idx: usize| -> Option<i64> {
        let inner = arr.get(idx)?.as_array()?;
        if inner.len() == 1 {
            let v = inner[0].as_i64()?;
            if (0..50).contains(&v) {
                return Some(v);
            }
        }
        None
    };
    at(8).or_else(|| at(7)).or_else(|| at(9))
}

/// Extracts media entries shaped `[mediaId, projectId|null, itemId, ..., meta]` from a Flow payload.
pub fn extract_media(data: &Value) -> Vec<MediaState> {
    let mut order: Vec<String> = Vec::new();
    let mut found: HashMap<String, MediaState> = HashMap::new();

    fn walk(
        n: &Value,
        depth: usize,
        order: &mut Vec<String>,
        found: &mut HashMap<String, MediaState>,
    ) {
        if depth > 14 {
            return;
        }
        let Some(arr) = n.as_array() else {
            return;
        };
        if is_media_entry(arr) {
            let id = arr[0].as_str().unwrap().to_string();
            let item_id = arr[2].as_str().map(ToString::to_string);
            let project_id = arr[1].as_str().filter(|s| is_flow_id(s)).map(ToString::to_string);
            let meta = arr.get(5);
            let own = signed_urls(n)
                .remove(&id)
                .unwrap_or_else(|| asb_urls(arr));
            let explicit = status_of(meta);
            let image_only = own.image.is_some() && own.video.is_none();
            let bytes = meta
                .and_then(Value::as_array)
                .and_then(|m| m.get(13))
                .and_then(Value::as_u64);

            let prev = found.get(&id);
            let status = explicit
                .or_else(|| prev.and_then(|p| p.status))
                .or_else(|| if image_only { Some(STATUS_DONE) } else { None });
            let status_inferred = if explicit.is_some() {
                false
            } else if let Some(p) = prev {
                if p.status.is_some() {
                    p.status_inferred
                } else {
                    image_only
                }
            } else {
                image_only
            };

            let mut urls = prev.map(|p| p.urls.clone()).unwrap_or_default();
            urls.merge_from(&own.pick_media());

            let next = MediaState {
                media_id: id.clone(),
                item_id: item_id.or_else(|| prev.and_then(|p| p.item_id.clone())),
                project_id: project_id.or_else(|| prev.and_then(|p| p.project_id.clone())),
                status,
                status_inferred,
                bytes: bytes.or_else(|| prev.and_then(|p| p.bytes)),
                urls,
            };

            if !found.contains_key(&id) {
                order.push(id.clone());
            }
            found.insert(id, next);
        }

        for child in arr {
            walk(child, depth + 1, order, found);
        }
    }

    walk(data, 0, &mut order, &mut found);
    order
        .into_iter()
        .filter_map(|id| found.remove(&id))
        .collect()
}

pub fn merge_media(prev: Option<&MediaState>, next: MediaState) -> MediaState {
    let Some(p) = prev else {
        return next;
    };
    let fresh =
        next.status.is_some() && !(next.status_inferred && p.status.is_some() && !p.status_inferred);
    let mut urls = p.urls.clone();
    urls.merge_from(&next.urls);
    MediaState {
        media_id: next.media_id,
        item_id: next.item_id.or_else(|| p.item_id.clone()),
        project_id: next.project_id.or_else(|| p.project_id.clone()),
        status: if fresh { next.status } else { p.status },
        status_inferred: if fresh {
            next.status_inferred
        } else {
            p.status_inferred
        },
        bytes: next.bytes.or(p.bytes),
        urls,
    }
}

pub fn is_media_ready(m: Option<&MediaState>, kind: FlowKind) -> bool {
    let Some(m) = m else {
        return false;
    };
    if !is_finished_status(m.status) {
        return false;
    }
    kind == FlowKind::Image || !m.status_inferred || m.urls.video.is_some()
}

/// Extracts remaining credits from a Flow `batchexecute` frame if reported.
pub fn credits_from(frame: &RpcFrame) -> Option<i64> {
    fn first_credit_int(v: &Value, depth: usize) -> Option<i64> {
        if depth > 4 {
            return None;
        }
        if let Some(n) = v.as_i64() {
            // Reject negative numbers and epoch timestamps (> 100M).
            return (0..=100_000_000).contains(&n).then_some(n);
        }
        if let Some(arr) = v.as_array() {
            for item in arr {
                if let Some(found) = first_credit_int(item, depth + 1) {
                    return Some(found);
                }
            }
        }
        None
    }

    let arr = frame.data.as_array()?;
    if frame.rpc == CREDITS_RPC {
        return first_credit_int(&frame.data, 0);
    }
    if arr.first().is_some_and(Value::is_null)
        && (is_submit_rpc(&frame.rpc) || is_status_rpc(&frame.rpc))
    {
        let v = arr.get(1)?.as_i64()?;
        return (v >= 0).then_some(v);
    }
    if is_status_rpc(&frame.rpc) && arr.len() == 2 && arr[0].is_array() {
        let v = arr[1].as_i64()?;
        return (v >= 0).then_some(v);
    }
    None
}

/// Finds a Flow `PUBLIC_ERROR_*` code anywhere in a response body.
pub fn public_error(body: &str) -> Option<String> {
    PUBLIC_ERROR_RE.find(body).map(|m| m.as_str().to_string())
}

pub fn describe_flow_error(code: &str) -> String {
    if code.contains("UNUSUAL_ACTIVITY") {
        "Google reported unusual activity — profile paused until you check Flow and resume".into()
    } else if code.contains("QUOTA") || code.contains("CREDIT") || code.contains("INSUFFICIENT") {
        "Account does not have enough credits or reached quota".into()
    } else if code.contains("SAFETY")
        || code.contains("POLICY")
        || code.contains("BLOCK")
        || code.contains("RAI")
        || code.contains("HARM")
    {
        "Flow rejected the prompt/image under safety policy".into()
    } else {
        format!("Flow reported error ({code})")
    }
}

/// Extracts the Flow scene ID trailing an extend response media entry.
pub fn scene_id_from(data: &Value, media_id: &str) -> Option<String> {
    fn walk(n: &Value, media_id: &str, depth: usize) -> Option<String> {
        if depth > 14 {
            return None;
        }
        let arr = n.as_array()?;
        if arr.first().and_then(Value::as_str) == Some(media_id)
            && arr.get(2).is_some_and(is_flow_id_val)
        {
            if let Some(last) = arr.last().and_then(Value::as_str) {
                if is_flow_id(last)
                    && Some(last) != arr[0].as_str()
                    && Some(last) != arr.get(1).and_then(Value::as_str)
                    && Some(last) != arr.get(2).and_then(Value::as_str)
                {
                    return Some(last.to_string());
                }
            }
            return None;
        }
        for child in arr {
            if let Some(hit) = walk(child, media_id, depth + 1) {
                return Some(hit);
            }
        }
        None
    }
    walk(data, media_id, 0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedVideo {
    pub media_id: String,
    pub item_id: String,
    pub project_id: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
}

pub fn parse_uploaded_video(body: &str) -> Option<UploadedVideo> {
    let val: Value = serde_json::from_str(body).ok()?;
    let media_id = val.get("mediaId")?.as_str()?;
    let item_id = val.get("workflow")?.get("name")?.as_str()?;
    if !is_flow_id(media_id) || !is_flow_id(item_id) {
        return None;
    }
    let project_id = val
        .get("media")
        .and_then(|m| m.get("projectId"))
        .and_then(Value::as_str)
        .filter(|s| is_flow_id(s))
        .map(ToString::to_string);
    let dim = val
        .get("media")
        .and_then(|m| m.get("video"))
        .and_then(|v| v.get("dimensions"));
    let width = dim
        .and_then(|d| d.get("width"))
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    let height = dim
        .and_then(|d| d.get("height"))
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    let duration_ms = dim
        .and_then(|d| d.get("length"))
        .and_then(Value::as_str)
        .and_then(|s| DURATION_SEC_RE.captures(s))
        .and_then(|c| c[1].parse::<f64>().ok())
        .map(|secs| (secs * 1000.0).round() as u64);

    Some(UploadedVideo {
        media_id: media_id.to_string(),
        item_id: item_id.to_string(),
        project_id,
        width,
        height,
        duration_ms,
    })
}

pub fn is_video_upload_url(url: &str) -> bool {
    VIDEO_UPLOAD_URL_RE.is_match(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE_EDIT_SUBMIT: &str = r#")]}'

1033
[["wrb.fr","jIps6","[null,912,[[\"870f1ba1-5787-46d6-a2a3-4c5c301ed962\",null,null,[\"Orange cat jumps onto windowsill\",[1793701298,250684000],null,null,\"cb84df2a-9714-42a0-82a7-bfd090693b74\",\"C19D5A4C-7421-4038-BA07-417C77E609FA\",[1793701305,456891000]],\"9907357f-117e-4823-b106-6cc1c77427e9\"]],[[\"c79b041e-dbc8-4ee0-9d91-ce68ce8530ac\",\"9907357f-117e-4823-b106-6cc1c77427e9\",\"870f1ba1-5787-46d6-a2a3-4c5c301ed962\",null,null,[[1793704844,284428000],\"make it a snowy winter night outside the window\",null,null,null,null,[null,[[\"abra_edit_360p\",4,[10],null,2,4],null,[[null,null,null,\"cb84df2a-9714-42a0-82a7-bfd090693b74\"]]],[[null,null,[[[\"make it a snowy winter night outside the window\"]]]]],null,1],null,[6],1],null,[[null,0,null,null,null,null,null,\"make it a snowy winter night outside the window\",null,null,null,null,\"abra_edit_360p\",\"\",null,false,2],[null,null,[4]],[\"c79b041e-dbc8-4ee0-9d91-ce68ce8530ac\"]]]]]",null,null,null,"generic"],["di",4215],["af.httprm",4215,"8179105146358100864",32]]
26
[["e",4,null,null,1071]]"#;

    const FIXTURE_EXTEND_SUBMIT: &str = r#")]}'

1345
[["wrb.fr","fZytfe","[null,922,[[\"ac8e4bfd-2200-4c31-8352-257b6db9a9c4\",null,null,[\"Paper boat drifts away\",[1793704144,933684000],null,null,\"cdc25f22-9bbd-484b-aa91-2fa83a6864ad\",\"FB87AE71-D912-4CF0-A4D1-3547319E0C3B\",[1793704148,438630000]],\"ad1656e5-0d41-459f-88a8-ef118a8a68a0\"]],[[\"cdc25f22-9bbd-484b-aa91-2fa83a6864ad\",\"ad1656e5-0d41-459f-88a8-ef118a8a68a0\",\"ac8e4bfd-2200-4c31-8352-257b6db9a9c4\",null,null,[[1793704144,933684000],\"Morning fog rolls in and the paper boat drifts slowly away\",null,null,null,null,[null,[[\"models/veo-3.1-lite-generate-002;backend_beyond\",5,[4],null,2,1],null,[[null,null,null,\"08ce22df-4544-44c7-a008-ed09a842dc04\"]]],[[null,null,[[[\"Morning fog rolls in and the paper boat drifts slowly away\"]]]]],null,1],null,[6],1],null,[[null,469857,null,null,null,null,null,\"\\u003croot\\u003e\\n  \\u003ccontext\\u003e\\n  \\u003c/context\\u003e\\n  \\u003cinstruction\\u003e\\n    \\u003cprompt\\u003eMorning fog rolls in and the paper boat drifts slowly away\\u003c/prompt\\u003e\\n  \\u003c/instruction\\u003e\\n\\u003c/root\\u003e\",null,null,null,null,\"veo_3_1_extension_lite\",\"\",null,false,2],[null,null,[8]],[\"cdc25f22-9bbd-484b-aa91-2fa83a6864ad\"]],\"d4dd1c4b-f17b-4876-a9fc-1123c6550dc4\"]]]",null,null,null,"generic"],["di",5557],["af.httprm",5556,"-409220084533081674",30]]
26
[["e",4,null,null,1383]]"#;

    const FIXTURE_EXTEND_STATUS: &str = r#")]}'

1040
[["wrb.fr","jwpduf","[null,922,[[\"cdc25f22-9bbd-484b-aa91-2fa83a6864ad\",\"ad1656e5-0d41-459f-88a8-ef118a8a68a0\",\"ac8e4bfd-2200-4c31-8352-257b6db9a9c4\",null,null,[[1793704144,933684000],\"Morning fog rolls in and the paper boat drifts slowly away\",null,null,null,null,[null,[[\"models/veo-3.1-lite-generate-002;backend_beyond\",5,[4],null,2,1],null,[[null,null,null,\"08ce22df-4544-44c7-a008-ed09a842dc04\"]]],[[null,null,[[[\"Morning fog rolls in and the paper boat drifts slowly away\"]]]]],null,1],null,[3],1],null,[[null,469857,null,null,null,null,null,\"\\u003croot\\u003e\\n  \\u003ccontext\\u003e\\n  \\u003c/context\\u003e\\n  \\u003cinstruction\\u003e\\n    \\u003cprompt\\u003eMorning fog rolls in and the paper boat drifts slowly away\\u003c/prompt\\u003e\\n  \\u003c/instruction\\u003e\\n\\u003c/root\\u003e\",null,null,null,null,\"veo_3_1_extension_lite\",\"\",null,false,2],[null,null,[8]],[\"cdc25f22-9bbd-484b-aa91-2fa83a6864ad\"]]]]]",null,null,null,"generic"],["di",512],["af.httprm",512,"-3651991213373283219",24]]
26
[["e",4,null,null,1078]]"#;

    const FIXTURE_UPLOAD_VIDEO: &str = r#"{
  "mediaId": "183191dc-cff9-4635-9518-9024a5bafd73",
  "media": {
    "name": "183191dc-cff9-4635-9518-9024a5bafd73",
    "projectId": "9907357f-117e-4823-b106-6cc1c77427e9",
    "workflowId": "84d35fa0-d1fb-4891-80d1-8a4a38b2f524",
    "video": {
      "dimensions": {
        "width": 1280,
        "height": 720,
        "length": "3.920s"
      }
    }
  },
  "workflow": {
    "name": "84d35fa0-d1fb-4891-80d1-8a4a38b2f524"
  }
}"#;

    #[test]
    fn parses_flow_edit_submit_fixture() {
        let frames = parse_batch_execute(FIXTURE_EDIT_SUBMIT);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].rpc, EDIT_RPC);
        assert_eq!(frames[0].error, None);
        assert_eq!(credits_from(&frames[0]), Some(912));

        let media = extract_media(&frames[0].data);
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].media_id, "c79b041e-dbc8-4ee0-9d91-ce68ce8530ac");
        assert_eq!(
            media[0].project_id.as_deref(),
            Some("9907357f-117e-4823-b106-6cc1c77427e9")
        );
        assert_eq!(
            media[0].item_id.as_deref(),
            Some("870f1ba1-5787-46d6-a2a3-4c5c301ed962")
        );
        assert_eq!(media[0].status, Some(STATUS_PENDING));
        assert!(!is_finished_status(media[0].status));
        assert!(!is_failed_status(media[0].status));

        // Verify resilient nzlxg credit shapes (flat, leading null, nested, and timestamp skipping)
        let flat = RpcFrame { rpc: CREDITS_RPC.into(), data: serde_json::json!([9706]), error: None };
        let leading_null = RpcFrame { rpc: CREDITS_RPC.into(), data: serde_json::json!([null, 1250, "PRO"]), error: None };
        let nested = RpcFrame { rpc: CREDITS_RPC.into(), data: serde_json::json!([[4500, "ULTRA"]]), error: None };
        let with_ts = RpcFrame { rpc: CREDITS_RPC.into(), data: serde_json::json!([1798742322057_i64, 800]), error: None };
        assert_eq!(credits_from(&flat), Some(9706));
        assert_eq!(credits_from(&leading_null), Some(1250));
        assert_eq!(credits_from(&nested), Some(4500));
        assert_eq!(credits_from(&with_ts), Some(800));
    }

    #[test]
    fn parses_flow_extend_submit_and_status_fixtures() {
        let sub_frames = parse_batch_execute(FIXTURE_EXTEND_SUBMIT);
        assert_eq!(sub_frames.len(), 1);
        assert_eq!(sub_frames[0].rpc, EXTEND_RPC);
        assert_eq!(credits_from(&sub_frames[0]), Some(922));
        let sub_media = extract_media(&sub_frames[0].data);
        assert_eq!(sub_media.len(), 1);
        assert_eq!(sub_media[0].media_id, "cdc25f22-9bbd-484b-aa91-2fa83a6864ad");
        assert_eq!(sub_media[0].status, Some(STATUS_PENDING));
        assert_eq!(
            scene_id_from(&sub_frames[0].data, "cdc25f22-9bbd-484b-aa91-2fa83a6864ad").as_deref(),
            Some("d4dd1c4b-f17b-4876-a9fc-1123c6550dc4")
        );

        let st_frames = parse_batch_execute(FIXTURE_EXTEND_STATUS);
        assert_eq!(st_frames.len(), 1);
        assert!(is_status_rpc(&st_frames[0].rpc));
        let st_media = extract_media(&st_frames[0].data);
        assert_eq!(st_media.len(), 1);
        assert_eq!(st_media[0].status, Some(STATUS_DONE));
        assert!(is_media_ready(Some(&st_media[0]), FlowKind::Video));

        let merged = merge_media(Some(&sub_media[0]), st_media[0].clone());
        assert_eq!(merged.status, Some(STATUS_DONE));
    }

    #[test]
    fn parses_flow_upload_video_fixture() {
        let up = parse_uploaded_video(FIXTURE_UPLOAD_VIDEO).unwrap();
        assert_eq!(up.media_id, "183191dc-cff9-4635-9518-9024a5bafd73");
        assert_eq!(up.item_id, "84d35fa0-d1fb-4891-80d1-8a4a38b2f524");
        assert_eq!(
            up.project_id.as_deref(),
            Some("9907357f-117e-4823-b106-6cc1c77427e9")
        );
        assert_eq!(up.width, Some(1280));
        assert_eq!(up.height, Some(720));
        assert_eq!(up.duration_ms, Some(3920));
    }

    #[test]
    fn handles_asb_urls_signed_urls_public_error_and_merge_rules() {
        assert_eq!(
            asb_full("https://lh3.googleusercontent.com/asb/abc123=w400", SignedKind::Image),
            "https://lh3.googleusercontent.com/asb/abc123=s0"
        );
        assert_eq!(
            asb_full("https://flow.google.com/asb/vid999=w400", SignedKind::Video),
            "https://flow.google.com/asb/vid999"
        );
        assert_eq!(
            public_error("prefix PUBLIC_ERROR_UNUSUAL_ACTIVITY suffix").as_deref(),
            Some("PUBLIC_ERROR_UNUSUAL_ACTIVITY")
        );

        let mid = "11111111-2222-3333-4444-555555555555";
        let signed = serde_json::json!([
            format!("https://flow-content.google/video/{mid}?sig=1"),
            format!("https://flow-content.google/image/{mid}?sig=2")
        ]);
        let map = signed_urls(&signed);
        assert!(map[mid].video.as_deref().unwrap().contains("/video/"));
        assert!(map[mid].image.as_deref().unwrap().contains("/image/"));

        // Explicit non-done status must not be overwritten by an inferred image-only done status
        let explicit = MediaState {
            media_id: mid.into(),
            item_id: None,
            project_id: None,
            status: Some(STATUS_RUNNING),
            status_inferred: false,
            bytes: None,
            urls: SignedUrls::default(),
        };
        let inferred = MediaState {
            media_id: mid.into(),
            item_id: None,
            project_id: None,
            status: Some(STATUS_DONE),
            status_inferred: true,
            bytes: None,
            urls: SignedUrls {
                image: Some("https://flow-content.google/image/x".into()),
                ..Default::default()
            },
        };
        let merged = merge_media(Some(&explicit), inferred);
        assert_eq!(merged.status, Some(STATUS_RUNNING));
        assert!(!merged.status_inferred);
        assert!(merged.urls.image.is_some());
    }
}
