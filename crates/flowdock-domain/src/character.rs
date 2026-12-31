use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceGender {
    Female,
    Male,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VoicePreset {
    pub id: &'static str,
    pub gender: VoiceGender,
    pub description: &'static str,
}

pub const VOICES: &[VoicePreset] = &[
    VoicePreset { id: "Achernar", gender: VoiceGender::Female, description: "Female, soft, high pitch" },
    VoicePreset { id: "Achird", gender: VoiceGender::Male, description: "Male, friendly, mid pitch" },
    VoicePreset { id: "Algenib", gender: VoiceGender::Male, description: "Male, gravelly, low pitch" },
    VoicePreset { id: "Algieba", gender: VoiceGender::Male, description: "Male, easy-going, mid-low pitch" },
    VoicePreset { id: "Alnilam", gender: VoiceGender::Male, description: "Male, firm, mid-low pitch" },
    VoicePreset { id: "Aoede", gender: VoiceGender::Female, description: "Female, breezy, mid pitch" },
    VoicePreset { id: "Autonoe", gender: VoiceGender::Female, description: "Female, bright, mid pitch" },
    VoicePreset { id: "Callirrhoe", gender: VoiceGender::Female, description: "Female, easy-going, mid pitch" },
    VoicePreset { id: "Charon", gender: VoiceGender::Male, description: "Male, informative, lower pitch" },
    VoicePreset { id: "Despina", gender: VoiceGender::Female, description: "Female, smooth, mid pitch" },
    VoicePreset { id: "Enceladus", gender: VoiceGender::Male, description: "Male, breathy, lower pitch" },
    VoicePreset { id: "Erinome", gender: VoiceGender::Female, description: "Female, clear, mid pitch" },
    VoicePreset { id: "Fenrir", gender: VoiceGender::Male, description: "Male, excitable, younger pitch" },
    VoicePreset { id: "Gacrux", gender: VoiceGender::Female, description: "Female, mature, mid pitch" },
    VoicePreset { id: "Iapetus", gender: VoiceGender::Male, description: "Male, clear, mid-low pitch" },
    VoicePreset { id: "Kore", gender: VoiceGender::Female, description: "Female, firm, mid pitch" },
    VoicePreset { id: "Laomedeia", gender: VoiceGender::Female, description: "Female, upbeat, mid-high pitch" },
    VoicePreset { id: "Leda", gender: VoiceGender::Female, description: "Female, youthful, mid-high pitch" },
    VoicePreset { id: "Orus", gender: VoiceGender::Male, description: "Male, firm, mid-low pitch" },
    VoicePreset { id: "Puck", gender: VoiceGender::Male, description: "Male, upbeat, mid pitch" },
    VoicePreset { id: "Pulcherrima", gender: VoiceGender::Neutral, description: "Ungendered, forward, mid-high pitch" },
    VoicePreset { id: "Rasalgethi", gender: VoiceGender::Male, description: "Male, informative, mid pitch" },
    VoicePreset { id: "Sadachbia", gender: VoiceGender::Male, description: "Male, lively, low pitch" },
    VoicePreset { id: "Sadaltager", gender: VoiceGender::Male, description: "Male, knowledgeable, mid pitch" },
    VoicePreset { id: "Schedar", gender: VoiceGender::Male, description: "Male, even, mid-low pitch" },
    VoicePreset { id: "Sulafat", gender: VoiceGender::Female, description: "Female, warm, mid pitch" },
    VoicePreset { id: "Umbriel", gender: VoiceGender::Male, description: "Male, smooth, lower pitch" },
    VoicePreset { id: "Vindemiatrix", gender: VoiceGender::Female, description: "Female, gentle, mid pitch" },
    VoicePreset { id: "Zephyr", gender: VoiceGender::Female, description: "Female, bright, mid-high pitch" },
    VoicePreset { id: "Zubenelgenubi", gender: VoiceGender::Male, description: "Male, casual, mid-low pitch" },
];

pub fn voice_by_id(id: &str) -> Option<&'static VoicePreset> {
    VOICES.iter().find(|v| v.id == id)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VoiceChoice {
    Auto,
    Preset { preset: String },
    Custom { base: String, description: String, sample: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingState {
    Missing,
    Ready,
    Stale,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterBinding {
    pub character_id: String,
    pub profile_id: String,
    pub state: BindingState,
    pub content_hash: String,
    pub flow_character_id: Option<String>,
    pub flow_voice_id: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Character {
    pub id: String,
    pub name: String,
    pub personality: String,
    pub portrait_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait_path: Option<String>,
    pub body_token: Option<String>,
    pub voice: VoiceChoice,
    pub content_hash: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterInput {
    pub name: String,
    pub personality: String,
    pub portrait: Option<String>,
    pub body: Option<String>,
    pub voice: VoiceChoice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptSegment {
    Text(String),
    Character { id: String, name: String },
}

pub fn normalize_char_name(name: &str) -> String {
    let nfc: String = name.nfc().collect();
    nfc.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn character_hash(
    name: &str,
    personality: &str,
    portrait: &str,
    body: Option<&str>,
    voice: &VoiceChoice,
) -> String {
    let payload = serde_json::json!([
        normalize_char_name(name),
        personality.trim(),
        portrait,
        body,
        voice
    ]);
    let bytes = payload.to_string().into_bytes();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Parses `@Name` mentions in prompts, preferring longest character names first.
pub fn parse_prompt_segments(prompt: &str, characters: &[(String, String)]) -> Vec<PromptSegment> {
    let mut sorted: Vec<(String, String)> = characters
        .iter()
        .map(|(id, name)| (id.clone(), normalize_char_name(name)))
        .filter(|(_, n)| !n.is_empty())
        .collect();
    sorted.sort_by(|a, b| b.1.chars().count().cmp(&a.1.chars().count()));

    let mut out = Vec::new();
    let mut text = String::new();
    let mut idx = 0;

    while idx < prompt.len() {
        let rest = &prompt[idx..];
        let at_boundary = idx == 0
            || prompt[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '"' | '\''));
        if rest.starts_with('@') && at_boundary {
            let after_at = &rest[1..];
            let lower_after = after_at.to_lowercase();
            if let Some((cid, cname)) = sorted.iter().find(|(_, cname)| {
                let lower_name = cname.to_lowercase();
                if !lower_after.starts_with(&lower_name) {
                    return false;
                }
                let next_char = after_at[lower_name.len()..].chars().next();
                next_char.is_none_or(|c| !c.is_alphanumeric() && c != '_')
            }) {
                if !text.is_empty() {
                    out.push(PromptSegment::Text(std::mem::take(&mut text)));
                }
                out.push(PromptSegment::Character {
                    id: cid.clone(),
                    name: cname.clone(),
                });
                idx += 1 + cname.len();
                continue;
            }
        }
        let ch = rest.chars().next().unwrap();
        text.push(ch);
        idx += ch.len_utf8();
    }
    if !text.is_empty() {
        out.push(PromptSegment::Text(text));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_longest_character_mention() {
        let chars = vec![
            ("1".into(), "Alice".into()),
            ("2".into(), "Alice Kim".into()),
        ];
        let segs = parse_prompt_segments("Hello @Alice Kim and @Alice!", &chars);
        assert_eq!(
            segs,
            vec![
                PromptSegment::Text("Hello ".into()),
                PromptSegment::Character { id: "2".into(), name: "Alice Kim".into() },
                PromptSegment::Text(" and ".into()),
                PromptSegment::Character { id: "1".into(), name: "Alice".into() },
                PromptSegment::Text("!".into()),
            ]
        );
    }
}
