use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use async_trait::async_trait;
use flowdock_chrome::modifiers;
use flowdock_domain::{normalize_char_name, VoiceChoice};
use regex::Regex;
use serde_json::Value;

use crate::driver::{FailureKind, FlowError};
use crate::ui::{
    voice_shown, CharacterPageState, Ctl, FocusState, PageState, PickerState, Query,
    VoiceDialogState,
};

pub const STORE_PROJECT_BASE_TITLE: &str = "FlowDock Characters";

static CHARACTER_IN_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"/project/[0-9a-f-]{36}/character/([0-9a-f-]{36})(?:[/?#]|$)").unwrap()
});

pub fn store_title_for(flow_project_id: &str) -> String {
    let tag: String = flow_project_id.chars().take(6).collect();
    format!("{STORE_PROJECT_BASE_TITLE} · {tag}")
}

pub fn character_url(project_url: &str, ref_id: Option<&str>) -> String {
    match ref_id {
        Some(r) => format!("{project_url}/character/{r}"),
        None => format!("{project_url}/character"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterBuild {
    pub name: String,
    pub personality: String,
    pub portrait_file: PathBuf,
    pub voice: VoiceChoice,
}

/// Narrow surface borrowed from `FlowDriver` for building and mentioning Flow characters.
#[async_trait]
pub trait CharacterAct: Send + Sync {
    fn ui_ms(&self) -> u64;
    fn page_ms(&self) -> u64;
    fn upload_ms(&self) -> u64;
    async fn navigate(&self, url: &str) -> Result<(), FlowError>;
    async fn page(&self) -> Result<PageState, FlowError>;
    async fn probe_json(&self, q: &Query) -> Result<Value, FlowError>;
    async fn click_point(&self, x: f64, y: f64, settle_ms: u64) -> Result<(), FlowError>;
    async fn key(&self, name: &str, mods: u8) -> Result<(), FlowError>;
    async fn insert_text(&self, text: &str) -> Result<(), FlowError>;
    async fn with_file_chooser_click(
        &self,
        files: Vec<String>,
        x: f64,
        y: f64,
    ) -> Result<(), FlowError>;
    async fn sleep(&self, ms: u64) -> Result<(), FlowError>;
    fn assert_account(&self, s: &PageState) -> Result<(), FlowError>;
}

async fn probe_typed<T: serde::de::DeserializeOwned>(
    a: &dyn CharacterAct,
    q: &Query,
) -> Result<T, FlowError> {
    let v = a.probe_json(q).await?;
    serde_json::from_value(v)
        .map_err(|e| FlowError::new(format!("Unexpected UI shape: {e}"), FailureKind::Transient, "ui_changed"))
}

pub async fn replace_text(
    a: &dyn CharacterAct,
    field: &Ctl,
    text: &str,
    commit: &str,
) -> Result<(), FlowError> {
    a.click_point(field.x, field.y, 250).await?;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(a.ui_ms());
    loop {
        let f: FocusState = probe_typed(a, &Query::Focus).await?;
        if f.editable {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            return Err(FlowError::new(
                "Timed out focusing Flow text field",
                FailureKind::Transient,
                "ui_changed",
            ));
        }
        a.sleep(250).await?;
    }

    #[cfg(target_os = "macos")]
    const SELECT_ALL_MOD: u8 = modifiers::META;
    #[cfg(not(target_os = "macos"))]
    const SELECT_ALL_MOD: u8 = modifiers::CTRL;

    a.key("a", SELECT_ALL_MOD).await?;
    a.key("Backspace", 0).await?;
    let mut focus: FocusState = probe_typed(a, &Query::Focus).await?;
    for _ in 0..2 {
        if focus.value.is_empty() {
            break;
        }
        a.key("End", 0).await?;
        for _ in 0..focus.value.chars().count() {
            a.key("Backspace", 0).await?;
        }
        focus = probe_typed(a, &Query::Focus).await?;
    }
    if !focus.editable || !focus.value.is_empty() {
        return Err(FlowError::new(
            "Could not clear existing text in Flow input",
            FailureKind::Transient,
            "ui_changed",
        ));
    }
    if !text.is_empty() {
        a.insert_text(text).await?;
    }
    a.key(commit, 0).await?;
    a.sleep(400).await?;
    Ok(())
}

/// Uploads a portrait to create a Flow character in the profile's store project (0 credits)
/// and returns Flow's assigned character UUID.
pub async fn create_character(
    a: &dyn CharacterAct,
    store_project_url: &str,
    build: &CharacterBuild,
    upload_dir: &Path,
) -> Result<String, FlowError> {
    if !build.portrait_file.is_file() {
        return Err(FlowError::new(
            format!("Portrait file for {} is missing on disk", build.name),
            FailureKind::Content,
            "portrait_missing",
        ));
    }

    a.navigate(&character_url(store_project_url, None)).await?;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(a.page_ms());
    let upload_btn = loop {
        let s = a.page().await?;
        a.assert_account(&s)?;
        if !s.url.contains("/character") && (s.home || s.new_project.is_some()) {
            return Err(FlowError::new(
                "Profile character store project no longer exists in Flow",
                FailureKind::Transient,
                "store_missing",
            ));
        }
        let ch: CharacterPageState = probe_typed(a, &Query::Character).await?;
        if let Some(btn) = ch.upload.filter(|b| !b.disabled) {
            break btn;
        }
        if tokio::time::Instant::now() > deadline {
            return Err(FlowError::new(
                "Flow UI changed: character Upload button not found",
                FailureKind::Transient,
                "ui_changed",
            ));
        }
        a.sleep(400).await?;
    };

    std::fs::create_dir_all(upload_dir).map_err(|e| {
        FlowError::new(
            format!("Failed to create upload dir: {e}"),
            FailureKind::Transient,
            "upload_dir",
        )
    })?;
    let ext = build
        .portrait_file
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("jpg")
        .to_ascii_lowercase();
    let temp_upload = upload_dir.join(format!("fs-char-{}.{ext}", uuid::Uuid::new_v4()));
    std::fs::copy(&build.portrait_file, &temp_upload).map_err(|e| {
        FlowError::new(
            format!("Failed to stage portrait upload: {e}"),
            FailureKind::Transient,
            "upload_copy",
        )
    })?;

    let upload_res = async {
        a.with_file_chooser_click(
            vec![temp_upload.to_string_lossy().into_owned()],
            upload_btn.x,
            upload_btn.y,
        )
        .await?;

        let up_deadline = tokio::time::Instant::now() + Duration::from_millis(a.upload_ms());
        loop {
            let s = a.page().await?;
            a.assert_account(&s)?;
            if let Some(cap) = CHARACTER_IN_URL_RE.captures(&s.url) {
                let ch: CharacterPageState = probe_typed(a, &Query::Character).await?;
                if ch.name.is_some() && !ch.busy {
                    return Ok(cap[1].to_string());
                }
            }
            if tokio::time::Instant::now() > up_deadline {
                return Err(FlowError::new(
                    "Timed out uploading character portrait to Flow",
                    FailureKind::Transient,
                    "upload_timeout",
                ));
            }
            a.sleep(400).await?;
        }
    }
    .await;

    let _ = std::fs::remove_file(&temp_upload);
    upload_res
}

async fn wait_character_settled(
    a: &dyn CharacterAct,
    ref_id: &str,
    missing_is_transient: bool,
) -> Result<CharacterPageState, FlowError> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(a.page_ms());
    let mut last_name: Option<String> = None;
    loop {
        let s = a.page().await?;
        a.assert_account(&s)?;
        if missing_is_transient
            && !s.url.contains("/character/")
            && (s.home || s.new_project.is_some())
        {
            return Err(FlowError::new(
                "In-progress character is missing from Flow",
                FailureKind::Transient,
                "character_missing",
            ));
        }
        let ch: CharacterPageState = probe_typed(a, &Query::Character).await?;
        if ch.character_id.as_deref() == Some(ref_id) && !ch.busy {
            if let Some(name_field) = &ch.name {
                if last_name.as_deref() == Some(name_field.value.as_str()) {
                    return Ok(ch);
                }
                last_name = Some(name_field.value.clone());
                a.sleep(600).await?;
                continue;
            }
        }
        if tokio::time::Instant::now() > deadline {
            return Err(FlowError::new(
                "Timed out waiting for character page to settle",
                FailureKind::Transient,
                "character_timeout",
            ));
        }
        a.sleep(400).await?;
    }
}

async fn apply_voice(a: &dyn CharacterAct, voice: &VoiceChoice) -> Result<(), FlowError> {
    if matches!(voice, VoiceChoice::Auto) {
        return Ok(());
    }
    let (base, custom_desc, custom_sample) = match voice {
        VoiceChoice::Auto => return Ok(()),
        VoiceChoice::Preset { preset } => (preset.as_str(), None, None),
        VoiceChoice::Custom {
            base,
            description,
            sample,
        } => (
            base.as_str(),
            Some(description.as_str()),
            Some(sample.as_str()),
        ),
    };

    let mut ch: CharacterPageState = probe_typed(a, &Query::Character).await?;
    if custom_desc.is_none() && voice_shown(ch.voice.as_deref(), base) {
        return Ok(());
    }
    if ch.voice.is_some() {
        if let Some(rm) = &ch.voice_remove {
            a.click_point(rm.x, rm.y, 500).await?;
            let deadline = tokio::time::Instant::now() + Duration::from_millis(a.ui_ms());
            loop {
                ch = probe_typed(a, &Query::Character).await?;
                if ch.voice_empty.is_some() {
                    break;
                }
                if tokio::time::Instant::now() > deadline {
                    return Err(FlowError::new(
                        "Timed out clearing previous voice",
                        FailureKind::Transient,
                        "ui_changed",
                    ));
                }
                a.sleep(300).await?;
            }
        }
    }

    let empty_btn = ch.voice_empty.ok_or_else(|| {
        FlowError::new(
            "Flow UI changed: Choose voice button missing",
            FailureKind::Transient,
            "ui_changed",
        )
    })?;
    a.click_point(empty_btn.x, empty_btn.y, 700).await?;

    let dlg_deadline = tokio::time::Instant::now() + Duration::from_millis(a.ui_ms());
    let dlg = loop {
        let d: VoiceDialogState = probe_typed(a, &Query::Voice).await?;
        if d.open {
            break d;
        }
        if tokio::time::Instant::now() > dlg_deadline {
            return Err(FlowError::new(
                "Voice picker dialog did not open",
                FailureKind::Transient,
                "ui_changed",
            ));
        }
        a.sleep(300).await?;
    };

    if let Some(search) = &dlg.search {
        a.click_point(search.x, search.y, 200).await?;
        a.insert_text(base).await?;
        a.sleep(800).await?;
    }

    let want = base.to_ascii_lowercase();
    let item_deadline = tokio::time::Instant::now() + Duration::from_millis(a.ui_ms());
    let item = loop {
        let d: VoiceDialogState = probe_typed(a, &Query::Voice).await?;
        if let Some(found) = d
            .items
            .into_iter()
            .find(|i| i.title.to_ascii_lowercase() == want)
        {
            break found;
        }
        if tokio::time::Instant::now() > item_deadline {
            return Err(FlowError::new(
                format!("Voice '{base}' is not available on this Flow account"),
                FailureKind::Content,
                "voice_missing",
            ));
        }
        a.sleep(300).await?;
    };
    a.click_point(item.rect.x, item.rect.y, 500).await?;

    let d_after: VoiceDialogState = probe_typed(a, &Query::Voice).await?;
    if d_after.open {
        if let (Some(sample), Some(field)) = (custom_sample, &d_after.sample) {
            if !sample.trim().is_empty() {
                replace_text(a, &field.ctl, sample.trim(), "Tab").await?;
            }
        }
        let d_after2: VoiceDialogState = probe_typed(a, &Query::Voice).await?;
        if let (Some(desc), Some(field)) = (custom_desc, &d_after2.performance) {
            if !desc.trim().is_empty() {
                replace_text(a, &field.ctl, desc.trim(), "Tab").await?;
            }
        }
        let d_final: VoiceDialogState = probe_typed(a, &Query::Voice).await?;
        let add_btn = d_final.add.filter(|b| !b.disabled).ok_or_else(|| {
            FlowError::new(
                "Add voice button is disabled",
                FailureKind::Transient,
                "ui_changed",
            )
        })?;
        a.click_point(add_btn.x, add_btn.y, 800).await?;
    } else if custom_desc.is_some() {
        return Err(FlowError::new(
            "Flow closed voice dialog before custom voice fields could be set",
            FailureKind::Transient,
            "ui_changed",
        ));
    }

    Ok(())
}

/// Applies name, personality, and voice to an existing character and verifies persistence.
pub async fn finish_character(
    a: &dyn CharacterAct,
    store_project_url: &str,
    ref_id: &str,
    build: &CharacterBuild,
) -> Result<(), FlowError> {
    let url = character_url(store_project_url, Some(ref_id));
    let cur = a.page().await?;
    if !cur.url.starts_with(&url) {
        a.navigate(&url).await?;
    }
    wait_character_settled(a, ref_id, true).await?;

    let target_name = normalize_char_name(&build.name);
    let ch: CharacterPageState = probe_typed(a, &Query::Character).await?;
    if let Some(name_field) = &ch.name {
        if name_field.value != target_name {
            let target_ctl = ch.edit_name.as_ref().unwrap_or(&name_field.ctl);
            replace_text(a, target_ctl, &target_name, "Enter").await?;
        }
    }
    let ch2: CharacterPageState = probe_typed(a, &Query::Character).await?;
    let target_pers = build.personality.trim();
    if let Some(pers) = &ch2.personality {
        if pers.value.trim() != target_pers {
            replace_text(a, &pers.ctl, target_pers, "Tab").await?;
        }
    }
    apply_voice(a, &build.voice).await?;
    a.sleep(1_200).await?;
    Ok(())
}

pub async fn rename_character(
    a: &dyn CharacterAct,
    store_project_url: &str,
    ref_id: &str,
    new_name: &str,
) -> Result<(), FlowError> {
    a.navigate(&character_url(store_project_url, Some(ref_id)))
        .await?;
    let ch = wait_character_settled(a, ref_id, false).await?;
    if let Some(name_field) = &ch.name {
        if name_field.value == new_name {
            return Ok(());
        }
        let target_ctl = ch.edit_name.as_ref().unwrap_or(&name_field.ctl);
        replace_text(a, target_ctl, new_name, "Enter").await?;
    }
    Ok(())
}

/// Inserts a Flow `@` character mention from the profile's store project and verifies the inserted entity ID.
pub async fn insert_mention(
    a: &dyn CharacterAct,
    store_title: &str,
    name: &str,
    ref_id: &str,
) -> Result<(), FlowError> {
    let before = a
        .page()
        .await?
        .composer
        .map(|c| c.mentions.len())
        .unwrap_or(0);
    a.insert_text("@").await?;

    let deadline = tokio::time::Instant::now() + Duration::from_millis(a.ui_ms());
    let mut p = loop {
        let cur: PickerState = probe_typed(a, &Query::Picker).await?;
        if cur.open {
            break cur;
        }
        if tokio::time::Instant::now() > deadline {
            return Err(FlowError::new(
                "Flow UI changed: typing '@' did not open asset picker",
                FailureKind::Transient,
                "ui_changed",
            ));
        }
        a.sleep(300).await?;
    };

    if let Some(proj) = &p.project {
        if proj.value != store_title {
            a.click_point(proj.ctl.x, proj.ctl.y, 500).await?;
            let opt_val = a
                .probe_json(&Query::ProjectOption {
                    title: store_title.to_string(),
                })
                .await?;
            if let (Some(x), Some(y)) = (
                opt_val.get("x").and_then(Value::as_f64),
                opt_val.get("y").and_then(Value::as_f64),
            ) {
                a.click_point(x, y, 700).await?;
                p = probe_typed(a, &Query::Picker).await?;
            } else {
                let _ = a.key("Escape", 0).await;
                return Err(FlowError::new(
                    "Store project not found in Flow asset picker",
                    FailureKind::Transient,
                    "store_missing",
                ));
            }
        }
    }

    if let Some(search) = &p.search {
        a.click_point(search.x, search.y, 200).await?;
        #[cfg(target_os = "macos")]
        const SELECT_ALL_MOD: u8 = modifiers::META;
        #[cfg(not(target_os = "macos"))]
        const SELECT_ALL_MOD: u8 = modifiers::CTRL;
        a.key("a", SELECT_ALL_MOD).await?;
        a.key("Backspace", 0).await?;
        a.insert_text(name).await?;
    }

    let want = normalize_char_name(name);
    let find_deadline = tokio::time::Instant::now() + Duration::from_millis(a.ui_ms() * 2);
    let chosen = loop {
        let cur: PickerState = probe_typed(a, &Query::Picker).await?;
        if let Some(opt) = cur
            .options
            .into_iter()
            .find(|o| normalize_char_name(&o.title) == want)
        {
            break opt;
        }
        if tokio::time::Instant::now() > find_deadline {
            let _ = a.key("Escape", 0).await;
            return Err(FlowError::new(
                format!("Character '{name}' not found in Flow store project"),
                FailureKind::Transient,
                "character_missing",
            ));
        }
        a.sleep(400).await?;
    };

    a.click_point(chosen.rect.x, chosen.rect.y, 700).await?;

    let mention_deadline = tokio::time::Instant::now() + Duration::from_millis(a.ui_ms() * 2);
    loop {
        let s = a.page().await?;
        if !s.picker {
            if let Some(comp) = s.composer {
                if comp.mentions.len() > before {
                    let got = &comp.mentions[comp.mentions.len() - 1];
                    if got.id != ref_id {
                        return Err(FlowError::new(
                            format!("Flow attached unexpected character id for '{name}'"),
                            FailureKind::Transient,
                            "character_mismatch",
                        ));
                    }
                    return Ok(());
                }
            }
        }
        if tokio::time::Instant::now() > mention_deadline {
            return Err(FlowError::new(
                format!("Timed out attaching character mention '{name}'"),
                FailureKind::Transient,
                "character_missing",
            ));
        }
        a.sleep(300).await?;
    }
}
