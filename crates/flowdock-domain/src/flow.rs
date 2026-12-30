use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowKind {
    Image,
    Video,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobMode {
    Image,
    VideoText,
    VideoFrames,
    VideoIngredients,
    VideoUpscale,
    VideoExtend,
    VideoEdit,
    CharacterSync,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpscaleTarget {
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputVariant {
    Original,
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
    Extended,
    Edited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FollowUpKind {
    Extend,
    Edit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStage {
    Waiting,
    Opening,
    Project,
    Settings,
    Assets,
    Images,
    Prompt,
    Price,
    Submitting,
    Generating,
    Downloading,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: FlowKind,
    pub menu: &'static str,
    pub blurb: &'static str,
    pub resolutions: &'static [&'static str],
    pub durations: &'static [u8],
    pub default_duration: Option<u8>,
}

pub const MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "nano-banana-2.1",
        label: "Nano Banana 2.1",
        kind: FlowKind::Image,
        menu: "Nano Banana 2.1",
        blurb: "Fast, crisp, 0 credits",
        resolutions: &[],
        durations: &[],
        default_duration: None,
    },
    ModelInfo {
        id: "nano-banana-3",
        label: "Nano Banana 3",
        kind: FlowKind::Image,
        menu: "Nano Banana 3",
        blurb: "Latest image model, 0 credits",
        resolutions: &[],
        durations: &[],
        default_duration: None,
    },
    ModelInfo {
        id: "nano-banana-pro",
        label: "Nano Banana Pro",
        kind: FlowKind::Image,
        menu: "Nano Banana Pro",
        blurb: "Highest detail image, 0 credits",
        resolutions: &[],
        durations: &[],
        default_duration: None,
    },
    ModelInfo {
        id: "nano-banana-2-lite",
        label: "Nano Banana 2 Lite",
        kind: FlowKind::Image,
        menu: "Nano Banana 2 Lite",
        blurb: "Lightest image model, 0 credits",
        resolutions: &[],
        durations: &[],
        default_duration: None,
    },
    ModelInfo {
        id: "omni-1.2-flash",
        label: "Omni 1.2 Flash",
        kind: FlowKind::Video,
        menu: "Omni 1.2 Flash",
        blurb: "3-15s video; >10s requires paid plan",
        resolutions: &["360p", "720p"],
        durations: &[3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        default_duration: Some(10),
    },
    ModelInfo {
        id: "omni-1.1-flash",
        label: "Omni 1.1 Flash",
        kind: FlowKind::Video,
        menu: "Omni 1.1 Flash",
        blurb: "Budget 360p/720p, 4-10s",
        resolutions: &["360p", "720p"],
        durations: &[4, 6, 8, 10],
        default_duration: Some(4),
    },
    ModelInfo {
        id: "veo-3.1-lite",
        label: "Veo 3.1 Lite",
        kind: FlowKind::Video,
        menu: "Veo 3.1 - Lite",
        blurb: "8s 720p, extendable",
        resolutions: &[],
        durations: &[],
        default_duration: None,
    },
    ModelInfo {
        id: "veo-3.1-fast",
        label: "Veo 3.1 Fast",
        kind: FlowKind::Video,
        menu: "Veo 3.1 - Fast",
        blurb: "8s 720p, higher quality",
        resolutions: &[],
        durations: &[],
        default_duration: None,
    },
    ModelInfo {
        id: "veo-3.1-quality",
        label: "Veo 3.1 Quality",
        kind: FlowKind::Video,
        menu: "Veo 3.1 - Quality",
        blurb: "8s 720p, highest quality",
        resolutions: &[],
        durations: &[],
        default_duration: None,
    },
];

pub const IMAGE_ASPECTS: &[&str] = &["16:9", "4:3", "1:1", "3:4", "9:16"];
pub const VIDEO_ASPECTS: &[&str] = &["16:9", "9:16"];
pub const PROMPT_MAX: usize = 4000;
pub const BATCH_MAX: usize = 200;
pub const MAX_REF_IMAGES: usize = 3;
pub const OMNI_MAX_INGREDIENTS: usize = 6;
pub const VEO_INGREDIENT_SLOTS: usize = 3;
pub const CHARACTER_SLOTS: usize = 2;
pub const EDIT_VIDEO_MAX_BYTES: u64 = 1024 * 1024 * 1024;
pub const IMAGE_UPLOAD_MAX_BYTES: u64 = 20 * 1024 * 1024;
pub const EDIT_VIDEO_MAX_SEC: u64 = 60;
pub const MAX_ATTEMPTS: u32 = 3;

pub fn model_by_id(id: &str) -> Option<&'static ModelInfo> {
    MODELS.iter().find(|m| m.id == id)
}

pub fn kind_of(mode: JobMode) -> FlowKind {
    match mode {
        JobMode::Image | JobMode::CharacterSync => FlowKind::Image,
        _ => FlowKind::Video,
    }
}

pub fn is_omni(model_id: &str) -> bool {
    model_id == "omni-1.1-flash" || model_id == "omni-1.2-flash"
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpscaleSource {
    pub job_id: String,
    pub index: u32,
    pub media_id: String,
    pub item_id: String,
    pub project_id: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub scene_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSpec {
    pub mode: JobMode,
    pub prompt: String,
    pub model: String,
    pub aspect: String,
    pub count: u8,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub resolution: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub duration_sec: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub start_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub end_image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ref_images: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub characters: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub source: Option<UpscaleSource>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub upscale_to: Option<UpscaleTarget>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub edit_video: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowOutputRef {
    pub media_id: String,
    pub item_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlowRefs {
    pub project_id: String,
    pub outputs: Vec<FlowOutputRef>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub scene_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FollowUps {
    pub extend: bool,
    pub edit: bool,
    pub upscale: Option<UpscaleTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputLogoInfo {
    pub state: crate::logo::LogoState,
    pub note: Option<String>,
    pub has_original: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Output {
    pub id: String,
    pub index: u32,
    pub kind: FlowKind,
    pub name: String,
    pub bytes: u64,
    pub url: String,
    #[serde(default)]
    pub favorite: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub variant: Option<OutputVariant>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub follow_ups: Option<FollowUps>,
    #[serde(default)]
    pub in_flow: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub logo: Option<OutputLogoInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobOrigin {
    Studio,
    Batch,
    Api,
    Mcp,
    Sync,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub batch_id: String,
    pub profile_id: Option<String>,
    pub pool: Vec<String>,
    pub pinned: bool,
    pub spec: JobSpec,
    pub status: JobStatus,
    pub stage: Option<JobStage>,
    pub note: Option<String>,
    pub error: Option<String>,
    pub error_code: Option<String>,
    pub estimate: i64,
    pub price: Option<i64>,
    pub charged: Option<i64>,
    pub credits_after: Option<i64>,
    pub attempts: u32,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub submitted_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub outputs: Vec<Output>,
    pub expected: u32,
    pub resumable: bool,
    pub uncertain: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub paid_retry: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub parent_output_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub origin: Option<JobOrigin>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub owner_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub character_ids: Option<Vec<String>>,
}

pub fn unit_price(spec: &JobSpec) -> i64 {
    if kind_of(spec.mode) == FlowKind::Image {
        return 0;
    }
    if spec.mode == JobMode::VideoUpscale {
        return if spec.model == "omni-1.2-flash" { 5 } else { 0 };
    }
    if spec.mode == JobMode::VideoExtend && spec.model != "omni-1.2-flash" {
        return 10;
    }
    if spec.mode == JobMode::VideoEdit && !(spec.source.is_some() && spec.model == "omni-1.2-flash") {
        return if spec.source.is_some() { 10 } else { 20 };
    }
    if spec.model == "omni-1.2-flash" {
        let d = spec.duration_sec.unwrap_or(10) as i64;
        let mult = if spec.resolution.as_deref() == Some("720p") {
            3
        } else {
            1
        };
        return (d.min(10) + (d - 10).max(0) * 2) * mult;
    }
    if spec.model == "omni-1.1-flash" {
        let d = spec.duration_sec.unwrap_or(4);
        let r = spec.resolution.as_deref().unwrap_or("360p");
        return match (r, d) {
            ("360p", 4) => 4,
            ("360p", 6) => 5,
            ("360p", 8) => 6,
            ("360p", 10) => 7,
            ("720p", 4) => 7,
            ("720p", 6) => 10,
            ("720p", 8) => 12,
            ("720p", 10) => 15,
            _ => 0,
        };
    }
    match spec.model.as_str() {
        "veo-3.1-lite" => 10,
        "veo-3.1-fast" => 20,
        "veo-3.1-quality" => 100,
        _ => 0,
    }
}

pub fn estimate_credits(spec: &JobSpec) -> i64 {
    unit_price(spec) * (spec.count as i64)
}

pub fn validate_spec(raw: &JobSpec) -> std::result::Result<JobSpec, BTreeMap<String, String>> {
    let mut spec = raw.clone();
    spec.prompt = spec.prompt.trim().to_string();
    let mut errors = BTreeMap::new();

    if spec.mode == JobMode::CharacterSync {
        let chars = spec.characters.clone().unwrap_or_default();
        if chars.is_empty() || chars.len() > 20 {
            errors.insert("characters".into(), "Select 1-20 characters to sync".into());
            return Err(errors);
        }
        spec.prompt = "Sync characters".into();
        spec.model = "nano-banana-2.1".into();
        spec.aspect = "16:9".into();
        spec.count = 1;
        return Ok(spec);
    }

    if spec.prompt.is_empty() {
        errors.insert("prompt".into(), "Prompt is required".into());
    } else if spec.prompt.chars().count() > PROMPT_MAX {
        errors.insert("prompt".into(), format!("Prompt max length is {PROMPT_MAX}"));
    }

    let Some(model) = model_by_id(&spec.model) else {
        errors.insert("model".into(), format!("Unknown model '{}'", spec.model));
        return Err(errors);
    };
    if model.kind != kind_of(spec.mode) {
        errors.insert("model".into(), "Model kind does not match job mode".into());
    }

    let valid_aspects = if model.kind == FlowKind::Image {
        IMAGE_ASPECTS
    } else {
        VIDEO_ASPECTS
    };
    if !valid_aspects.contains(&spec.aspect.as_str()) {
        errors.insert("aspect".into(), format!("Unsupported aspect '{}'", spec.aspect));
    }
    if !(1..=4).contains(&spec.count) {
        errors.insert("count".into(), "Count must be 1..=4".into());
    }

    if !model.resolutions.is_empty() {
        let res = spec.resolution.get_or_insert_with(|| "360p".to_string());
        if !model.resolutions.contains(&res.as_str()) {
            errors.insert("resolution".into(), format!("Unsupported resolution '{res}'"));
        }
    }
    if !model.durations.is_empty()
        && matches!(
            spec.mode,
            JobMode::VideoText | JobMode::VideoFrames | JobMode::VideoIngredients
        )
    {
        let dur = spec.duration_sec.get_or_insert(model.default_duration.unwrap_or(4));
        if !model.durations.contains(dur) {
            errors.insert("durationSec".into(), format!("Unsupported duration {dur}s"));
        }
    }

    if spec.mode == JobMode::VideoFrames && spec.start_image.is_none() {
        errors.insert("startImage".into(), "Start frame image is required".into());
    }

    if spec.mode == JobMode::VideoIngredients {
        let refs = spec.ref_images.as_ref().map(|v| v.len()).unwrap_or(0);
        let chars = spec.characters.as_ref().map(|v| v.len()).unwrap_or(0);
        if refs + chars == 0 {
            spec.mode = JobMode::VideoText;
        } else if spec.model == "veo-3.1-quality" {
            errors.insert("refImages".into(), "Veo 3.1 Quality does not support ingredients".into());
        } else if is_omni(&spec.model) && refs + chars > OMNI_MAX_INGREDIENTS {
            errors.insert("refImages".into(), format!("Max {OMNI_MAX_INGREDIENTS} ingredients for Omni"));
        } else if !is_omni(&spec.model) && refs + chars * CHARACTER_SLOTS > VEO_INGREDIENT_SLOTS {
            errors.insert("refImages".into(), format!("Veo allows max {VEO_INGREDIENT_SLOTS} ingredient slots"));
        }
    }

    if errors.is_empty() {
        Ok(spec)
    } else {
        Err(errors)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SniffedMedia {
    pub kind: FlowKind,
    pub ext: &'static str,
    pub mime: &'static str,
}

pub fn sniff_media(head: &[u8]) -> Option<SniffedMedia> {
    if head.len() >= 3 && head[0] == 0xff && head[1] == 0xd8 && head[2] == 0xff {
        return Some(SniffedMedia {
            kind: FlowKind::Image,
            ext: "jpg",
            mime: "image/jpeg",
        });
    }
    if head.len() >= 4 && head[0] == 0x89 && &head[1..4] == b"PNG" {
        return Some(SniffedMedia {
            kind: FlowKind::Image,
            ext: "png",
            mime: "image/png",
        });
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Some(SniffedMedia {
            kind: FlowKind::Image,
            ext: "webp",
            mime: "image/webp",
        });
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        return Some(SniffedMedia {
            kind: FlowKind::Video,
            ext: "mp4",
            mime: "video/mp4",
        });
    }
    None
}

pub fn variant_of(spec: &JobSpec) -> OutputVariant {
    match spec.mode {
        JobMode::VideoUpscale => match spec.upscale_to.unwrap_or(UpscaleTarget::P1080) {
            UpscaleTarget::P1080 => OutputVariant::P1080,
            UpscaleTarget::P720 => OutputVariant::P720,
        },
        JobMode::VideoExtend => OutputVariant::Extended,
        JobMode::VideoEdit => OutputVariant::Edited,
        _ => OutputVariant::Original,
    }
}

pub fn upscaled_media_id(media_id: &str, target: UpscaleTarget) -> String {
    match target {
        UpscaleTarget::P1080 => format!("{media_id}_upsampled"),
        UpscaleTarget::P720 => format!("{media_id}_720p_upsampled"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedJob {
    pub id: String,
    pub profile_id: Option<String>,
    pub pool: Vec<String>,
    pub pinned: bool,
    pub not_before: Option<i64>,
    pub estimate: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchedProfile {
    pub id: String,
    pub credits: Option<i64>,
    pub last_active_at: Option<i64>,
}

pub fn assign_jobs(
    jobs: &[SchedJob],
    free: &[SchedProfile],
    now: i64,
) -> Vec<(String, String)> {
    let mut ranked: Vec<SchedProfile> = free.to_vec();
    ranked.sort_by(|a, b| {
        let ca = a.credits.unwrap_or(-1);
        let cb = b.credits.unwrap_or(-1);
        cb.cmp(&ca)
            .then_with(|| a.last_active_at.unwrap_or(0).cmp(&b.last_active_at.unwrap_or(0)))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    for job in jobs {
        if job.not_before.is_some_and(|t| t > now) {
            continue;
        }
        let chosen = if let Some(pid) = &job.profile_id {
            ranked
                .iter()
                .find(|p| !used.contains(&p.id) && &p.id == pid && p.credits.is_none_or(|c| c >= job.estimate))
                .map(|p| p.id.clone())
        } else {
            ranked
                .iter()
                .find(|p| {
                    !used.contains(&p.id)
                        && job.pool.contains(&p.id)
                        && p.credits.is_none_or(|c| c >= job.estimate)
                })
                .map(|p| p.id.clone())
        };
        if let Some(pid) = chosen {
            used.insert(pid.clone());
            out.push((job.id.clone(), pid));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculates_omni12_and_veo_prices() {
        let omni12 = JobSpec {
            mode: JobMode::VideoText,
            prompt: "rain".into(),
            model: "omni-1.2-flash".into(),
            aspect: "16:9".into(),
            count: 2,
            resolution: Some("720p".into()),
            duration_sec: Some(12),
            start_image: None,
            end_image: None,
            ref_images: None,
            characters: None,
            source: None,
            upscale_to: None,
            edit_video: None,
        };
        // (10 + 2*2) * 3 = 42 per output, 84 for count 2
        assert_eq!(unit_price(&omni12), 42);
        assert_eq!(estimate_credits(&omni12), 84);
    }

    #[test]
    fn sniffs_media_magic_bytes() {
        assert_eq!(sniff_media(&[0xff, 0xd8, 0xff, 0xe0]).unwrap().ext, "jpg");
        assert_eq!(sniff_media(b"\x89PNG\r\n\x1a\n").unwrap().ext, "png");
        assert_eq!(sniff_media(b"\x00\x00\x00\x18ftypmp42").unwrap().ext, "mp4");
        assert!(sniff_media(b"<html>not media</html>").is_none());
    }
}
