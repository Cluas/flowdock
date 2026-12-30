use std::path::Path;

use flowdock_domain::FlowDockError;
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OwnedPrefs {
    /// `None` = leave Chrome's language settings as they are.
    pub languages: Option<Vec<String>>,
    /// Chrome display language (`Local State` -> `intl.app_locale`).
    pub ui_locale: Option<String>,
    pub proxied: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowPlacement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefsResult {
    pub has_window_placement: bool,
    pub window_placement: Option<WindowPlacement>,
}

fn as_obj_cloned(v: Option<&Value>) -> Map<String, Value> {
    v.and_then(|val| val.as_object()).cloned().unwrap_or_default()
}

pub fn apply_owned_prefs(current: &Value, owned: &OwnedPrefs) -> Value {
    let mut next = as_obj_cloned(Some(current));
    if let Some(langs) = &owned.languages {
        if !langs.is_empty() {
            let list = langs.join(",");
            let mut intl = as_obj_cloned(current.get("intl"));
            intl.insert("accept_languages".to_string(), Value::String(list.clone()));
            intl.insert("selected_languages".to_string(), Value::String(list));
            next.insert("intl".to_string(), Value::Object(intl));
        }
    }
    if owned.proxied {
        let mut webrtc = as_obj_cloned(current.get("webrtc"));
        webrtc.insert(
            "ip_handling_policy".to_string(),
            Value::String("disable_non_proxied_udp".to_string()),
        );
        next.insert("webrtc".to_string(), Value::Object(webrtc));
    }
    Value::Object(next)
}

fn read_json_object(path: &Path) -> Result<(Option<String>, Value), FlowDockError> {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((None, Value::Object(Map::new())));
        }
        Err(e) => {
            return Err(FlowDockError::chrome(format!(
                "Failed to read {}: {e}",
                path.display()
            )));
        }
    };

    match serde_json::from_str::<Value>(&raw) {
        Ok(Value::Object(map)) => Ok((Some(raw), Value::Object(map))),
        Ok(_) => Ok((Some(raw), Value::Object(Map::new()))),
        Err(_) => {
            let corrupt = path.with_file_name(format!(
                "{}.corrupt",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
            let _ = std::fs::rename(path, corrupt);
            Ok((None, Value::Object(Map::new())))
        }
    }
}

fn write_json_atomic(path: &Path, value: &Value) -> Result<(), FlowDockError> {
    let tmp = path.with_file_name(format!(
        "{}.fs-tmp",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    let encoded = serde_json::to_string(value)
        .map_err(|e| FlowDockError::internal(format!("Failed to serialize JSON prefs: {e}")))?;
    std::fs::write(&tmp, encoded)
        .map_err(|e| FlowDockError::chrome(format!("Failed to write {}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        FlowDockError::chrome(format!(
            "Failed to replace {} atomically: {e}",
            path.display()
        ))
    })
}

fn parse_window_placement(current: &Value) -> (bool, Option<WindowPlacement>) {
    let wp = current
        .get("browser")
        .and_then(|b| b.get("window_placement"))
        .and_then(|v| v.as_object());
    let Some(wp) = wp else {
        return (false, None);
    };
    let as_i32 = |k: &str| -> Option<i32> {
        wp.get(k)
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64)))
            .and_then(|n| i32::try_from(n).ok())
    };
    let left = as_i32("left");
    let top = as_i32("top");
    let right = as_i32("right");
    let bottom = as_i32("bottom");
    let has = right.is_some_and(|r| r != 0) || bottom.is_some_and(|b| b != 0);
    let placement = match (left, top, right, bottom) {
        (Some(l), Some(t), Some(r), Some(b)) if r > l && b > t => Some(WindowPlacement {
            x: l,
            y: t,
            width: (r - l) as u32,
            height: (b - t) as u32,
        }),
        _ => None,
    };
    (has, placement)
}

pub fn prepare_chrome_prefs(
    user_data_dir: &Path,
    owned: &OwnedPrefs,
) -> Result<PrefsResult, FlowDockError> {
    let default_dir = user_data_dir.join("Default");
    std::fs::create_dir_all(&default_dir).map_err(|e| {
        FlowDockError::chrome(format!(
            "Failed to create profile directory {}: {e}",
            default_dir.display()
        ))
    })?;

    if let Some(locale) = owned.ui_locale.as_deref().filter(|s| !s.is_empty()) {
        let local_state = user_data_dir.join("Local State");
        let (_, current_ls) = read_json_object(&local_state)?;
        let existing_locale = current_ls
            .get("intl")
            .and_then(|i| i.get("app_locale"))
            .and_then(|v| v.as_str());
        if existing_locale != Some(locale) {
            let mut next_ls = as_obj_cloned(Some(&current_ls));
            let mut intl = as_obj_cloned(current_ls.get("intl"));
            intl.insert("app_locale".to_string(), Value::String(locale.to_string()));
            next_ls.insert("intl".to_string(), Value::Object(intl));
            write_json_atomic(&local_state, &Value::Object(next_ls))?;
        }
    }

    let prefs_file = default_dir.join("Preferences");
    let (raw, current) = read_json_object(&prefs_file)?;
    let (has_window_placement, window_placement) = parse_window_placement(&current);
    let next = apply_owned_prefs(&current, owned);
    if raw.is_none() || next != current {
        write_json_atomic(&prefs_file, &next)?;
    }

    Ok(PrefsResult {
        has_window_placement,
        window_placement,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_prefs_and_local_state_atomically_and_reads_window_placement() {
        let tmp = std::env::temp_dir().join(format!("flowdock-prefs-{}", uuid::Uuid::new_v4()));
        let default_dir = tmp.join("Default");
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::write(
            default_dir.join("Preferences"),
            r#"{"profile":{"name":"Keep"},"browser":{"window_placement":{"left":10,"top":20,"right":1010,"bottom":720}}}"#,
        )
        .unwrap();

        let res = prepare_chrome_prefs(
            &tmp,
            &OwnedPrefs {
                languages: Some(vec!["ja-JP".into(), "ja".into()]),
                ui_locale: Some("ja".into()),
                proxied: true,
            },
        )
        .unwrap();

        assert!(res.has_window_placement);
        assert_eq!(
            res.window_placement,
            Some(WindowPlacement {
                x: 10,
                y: 20,
                width: 1000,
                height: 700,
            })
        );

        let prefs: Value =
            serde_json::from_str(&std::fs::read_to_string(default_dir.join("Preferences")).unwrap())
                .unwrap();
        assert_eq!(prefs["profile"]["name"], "Keep");
        assert_eq!(prefs["intl"]["accept_languages"], "ja-JP,ja");
        assert_eq!(prefs["intl"]["selected_languages"], "ja-JP,ja");
        assert_eq!(prefs["webrtc"]["ip_handling_policy"], "disable_non_proxied_udp");

        let ls: Value =
            serde_json::from_str(&std::fs::read_to_string(tmp.join("Local State")).unwrap())
                .unwrap();
        assert_eq!(ls["intl"]["app_locale"], "ja");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn backs_up_corrupt_preferences_and_rewrites() {
        let tmp = std::env::temp_dir().join(format!("flowdock-prefs-corrupt-{}", uuid::Uuid::new_v4()));
        let default_dir = tmp.join("Default");
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::write(default_dir.join("Preferences"), "{not valid json").unwrap();

        let res = prepare_chrome_prefs(
            &tmp,
            &OwnedPrefs {
                languages: Some(vec!["en-US".into()]),
                ui_locale: None,
                proxied: false,
            },
        )
        .unwrap();
        assert!(!res.has_window_placement);
        assert!(default_dir.join("Preferences.corrupt").exists());
        let prefs: Value =
            serde_json::from_str(&std::fs::read_to_string(default_dir.join("Preferences")).unwrap())
                .unwrap();
        assert_eq!(prefs["intl"]["accept_languages"], "en-US");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
