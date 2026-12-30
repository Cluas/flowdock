use serde::{Deserialize, Serialize};
use crate::proxy::ProxyCheck;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FollowMode {
    #[default]
    Proxy,
    System,
    Fixed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowPref {
    pub mode: FollowMode,
    pub value: Option<String>,
}

impl Default for FollowPref {
    fn default() -> Self {
        Self {
            mode: FollowMode::Proxy,
            value: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct NetworkPrefs {
    pub timezone: FollowPref,
    pub language: FollowPref,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkIdentity {
    pub timezone: Option<String>,
    pub languages: Option<Vec<String>>,
}

pub fn country_languages(country_code: &str) -> Vec<String> {
    match country_code.to_ascii_uppercase().as_str() {
        "US" => vec!["en-US", "en"],
        "GB" => vec!["en-GB", "en"],
        "CA" => vec!["en-CA", "en"],
        "AU" => vec!["en-AU", "en"],
        "NZ" => vec!["en-NZ", "en"],
        "IE" => vec!["en-IE", "en"],
        "IN" => vec!["en-IN", "en"],
        "SG" => vec!["en-SG", "en"],
        "VN" => vec!["vi-VN", "vi"],
        "JP" => vec!["ja-JP", "ja"],
        "KR" => vec!["ko-KR", "ko"],
        "TW" => vec!["zh-TW", "zh"],
        "HK" => vec!["zh-HK", "zh"],
        "CN" => vec!["zh-CN", "zh"],
        "TH" => vec!["th-TH", "th"],
        "ID" => vec!["id-ID", "id"],
        "MY" => vec!["ms-MY", "ms", "en"],
        "DE" => vec!["de-DE", "de"],
        "AT" => vec!["de-AT", "de"],
        "CH" => vec!["de-CH", "de"],
        "FR" => vec!["fr-FR", "fr"],
        "NL" => vec!["nl-NL", "nl"],
        "ES" => vec!["es-ES", "es"],
        "MX" => vec!["es-MX", "es"],
        "BR" => vec!["pt-BR", "pt"],
        "PT" => vec!["pt-PT", "pt"],
        "IT" => vec!["it-IT", "it"],
        "PL" => vec!["pl-PL", "pl"],
        "RU" => vec!["ru-RU", "ru"],
        "TR" => vec!["tr-TR", "tr"],
        "AE" => vec!["ar-AE", "ar", "en"],
        _ => vec!["en-US", "en"],
    }
    .into_iter()
    .map(String::from)
    .collect()
}

pub fn single_zone_for_country(country_code: &str) -> Option<&'static str> {
    match country_code.to_ascii_uppercase().as_str() {
        "VN" => Some("Asia/Ho_Chi_Minh"),
        "JP" => Some("Asia/Tokyo"),
        "KR" => Some("Asia/Seoul"),
        "SG" => Some("Asia/Singapore"),
        "TH" => Some("Asia/Bangkok"),
        "PH" => Some("Asia/Manila"),
        "IN" => Some("Asia/Kolkata"),
        "HK" => Some("Asia/Hong_Kong"),
        "TW" => Some("Asia/Taipei"),
        "CN" => Some("Asia/Shanghai"),
        "MY" => Some("Asia/Kuala_Lumpur"),
        "GB" => Some("Europe/London"),
        "IE" => Some("Europe/Dublin"),
        "DE" => Some("Europe/Berlin"),
        "FR" => Some("Europe/Paris"),
        "NL" => Some("Europe/Amsterdam"),
        "IT" => Some("Europe/Rome"),
        "PL" => Some("Europe/Warsaw"),
        "AT" => Some("Europe/Vienna"),
        "CH" => Some("Europe/Zurich"),
        "TR" => Some("Europe/Istanbul"),
        "AE" => Some("Asia/Dubai"),
        "NZ" => Some("Pacific/Auckland"),
        _ => None,
    }
}

pub fn chrome_ui_locale(tag: &str) -> Option<String> {
    let trimmed = tag.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let res = match lower.as_str() {
        "en-gb" | "en-au" | "en-nz" | "en-ie" | "en-in" | "en-sg" => "en-GB",
        "en" | "en-us" | "en-ca" => "en-US",
        "zh-tw" => "zh-TW",
        "zh-hk" | "zh-mo" => "zh-HK",
        "zh" | "zh-cn" => "zh-CN",
        "pt-pt" => "pt-PT",
        "pt" | "pt-br" => "pt-BR",
        "es-mx" | "es-ar" | "es-co" | "es-419" => "es-419",
        "es" | "es-es" => "es",
        _ => trimmed.split('-').next()?,
    };
    Some(res.to_string())
}

pub fn resolve_network(
    prefs: &NetworkPrefs,
    has_proxy: bool,
    check: Option<&ProxyCheck>,
) -> std::result::Result<NetworkIdentity, String> {
    let exit = if has_proxy {
        check.filter(|c| c.ok)
    } else {
        None
    };

    let timezone = match prefs.timezone.mode {
        FollowMode::Fixed => prefs.timezone.value.clone().filter(|v| !v.trim().is_empty()),
        FollowMode::System => None,
        FollowMode::Proxy if has_proxy => {
            let c = exit.ok_or_else(|| "Proxy check required before resolving timezone".to_string())?;
            let single = c.country_code.as_deref().and_then(single_zone_for_country).map(String::from);
            let tz = single.or_else(|| c.timezone.clone().filter(|s| !s.trim().is_empty()));
            Some(tz.ok_or_else(|| "Could not determine timezone for proxy exit IP".to_string())?)
        }
        FollowMode::Proxy => None,
    };

    let languages = match prefs.language.mode {
        FollowMode::Fixed => prefs.language.value.as_ref().map(|v| {
            let base = v.split('-').next().unwrap_or(v);
            if base == v {
                vec![v.clone()]
            } else {
                vec![v.clone(), base.to_string()]
            }
        }),
        FollowMode::System => None,
        FollowMode::Proxy if has_proxy => {
            let c = exit.ok_or_else(|| "Proxy check required before resolving language".to_string())?;
            Some(
                c.country_code
                    .as_deref()
                    .map(country_languages)
                    .unwrap_or_else(|| vec!["en-US".into(), "en".into()]),
            )
        }
        FollowMode::Proxy => None,
    };

    Ok(NetworkIdentity {
        timezone,
        languages,
    })
}
