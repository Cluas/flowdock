use serde::{Deserialize, Serialize};
use crate::flow::{FlowRefs, JobMode, JobSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WaitMode {
    #[default]
    Full,
    Light,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackingMode {
    Browser,
    Light,
    Closed,
}

pub const POLL_MS: &[u64] = &[10_000, 20_000, 30_000, 60_000];
pub const REQUEST_TIMEOUT_MS: u64 = 20_000;
pub const CAPTURE_MS: u64 = 25_000;
pub const DETACHED_MAX_MS: u64 = 15 * 60_000;
pub const DEADLINE_MS: u64 = 15 * 60_000;

pub fn is_light_mode(mode: JobMode) -> bool {
    matches!(
        mode,
        JobMode::VideoText
            | JobMode::VideoFrames
            | JobMode::VideoIngredients
            | JobMode::VideoEdit
            | JobMode::VideoExtend
    )
}

pub fn light_eligible(spec: &JobSpec, refs: Option<&FlowRefs>, saved_media_ids: &[String]) -> bool {
    if !is_light_mode(spec.mode) {
        return false;
    }
    if spec.mode == JobMode::VideoEdit && spec.edit_video.is_some() {
        return false;
    }
    let Some(r) = refs else {
        return false;
    };
    if r.outputs.is_empty() || r.outputs.iter().any(|o| o.media_id.is_empty()) {
        return false;
    }
    r.outputs
        .iter()
        .any(|o| !saved_media_ids.iter().any(|s| s == &o.media_id))
}

pub fn poll_delay_ms(attempt: usize, jitter_unit: f64) -> u64 {
    let base = POLL_MS[attempt.min(POLL_MS.len() - 1)] as f64;
    let factor = 0.9 + 0.2 * jitter_unit.clamp(0.0, 1.0);
    (base * factor).round() as u64
}
