use std::path::{Path, PathBuf};

use flowdock_domain::ChromeEnvInfo;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromeInstall {
    pub found: bool,
    pub path: Option<String>,
    pub version: Option<String>,
}

impl From<ChromeInstall> for ChromeEnvInfo {
    fn from(value: ChromeInstall) -> Self {
        Self {
            found: value.found,
            path: value.path,
            version: value.version,
        }
    }
}

pub fn chrome_candidates() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        vec![PathBuf::from(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        )]
    } else if cfg!(target_os = "windows") {
        let mut roots = Vec::new();
        for key in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
            if let Ok(val) = std::env::var(key) {
                if !val.is_empty() && !roots.contains(&val) {
                    roots.push(val);
                }
            }
        }
        for fallback in [r"C:\Program Files", r"C:\Program Files (x86)"] {
            let s = fallback.to_string();
            if !roots.contains(&s) {
                roots.push(s);
            }
        }
        roots
            .into_iter()
            .map(|r| {
                PathBuf::from(r)
                    .join("Google")
                    .join("Chrome")
                    .join("Application")
                    .join("chrome.exe")
            })
            .collect()
    } else {
        vec![
            PathBuf::from("/usr/bin/google-chrome-stable"),
            PathBuf::from("/usr/bin/google-chrome"),
            PathBuf::from("/opt/google/chrome/chrome"),
            PathBuf::from("/usr/bin/chromium"),
            PathBuf::from("/usr/bin/chromium-browser"),
        ]
    }
}

/// Parses `CFBundleShortVersionString` from a macOS `.app/Contents/Info.plist`.
pub fn read_version_from_plist(plist_path: &Path) -> Option<String> {
    let value = plist::Value::from_file(plist_path).ok()?;
    let dict = value.as_dictionary()?;
    dict.get("CFBundleShortVersionString")
        .and_then(|v| v.as_string())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn is_dotted_quad_version(s: &str) -> bool {
    let mut parts = s.split('.');
    let mut count = 0;
    for part in &mut parts {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        count += 1;
    }
    count == 4
}

fn cmp_dotted_version(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> [u32; 4] {
        let mut out = [0u32; 4];
        for (i, part) in s.split('.').take(4).enumerate() {
            out[i] = part.parse().unwrap_or(0);
        }
        out
    };
    parse(a).cmp(&parse(b))
}

/// Reads the Chrome version for the given executable path.
///
/// On macOS, resolves `.../Contents/MacOS/Google Chrome` -> `.../Contents/Info.plist`
/// and reads `CFBundleShortVersionString`. Falls back to sibling `<version>` directories
/// (Windows layout) if no `Info.plist` is present.
pub fn read_version(exe: &Path) -> Option<String> {
    // macOS bundle layout: <App>.app/Contents/MacOS/<binary> -> <App>.app/Contents/Info.plist
    if let Some(macos_dir) = exe.parent() {
        if let Some(contents_dir) = macos_dir.parent() {
            let plist_path = contents_dir.join("Info.plist");
            if plist_path.is_file() {
                if let Some(ver) = read_version_from_plist(&plist_path) {
                    return Some(ver);
                }
            }
        }
        // Fallback: sibling dotted-quad version directories next to executable
        if let Ok(entries) = std::fs::read_dir(macos_dir) {
            let mut versions: Vec<String> = entries
                .filter_map(|e| e.ok())
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|name| is_dotted_quad_version(name))
                .collect();
            versions.sort_by(|a, b| cmp_dotted_version(a, b));
            if let Some(latest) = versions.pop() {
                return Some(latest);
            }
        }
    }
    None
}

/// Finds an installed Chrome executable (or verifies an explicit override path).
pub fn locate_chrome(override_path: Option<&str>) -> ChromeInstall {
    let candidates: Vec<PathBuf> = match override_path.map(str::trim).filter(|s| !s.is_empty()) {
        Some(path) => vec![PathBuf::from(path)],
        None => chrome_candidates(),
    };

    for candidate in candidates {
        if candidate.is_file() {
            let version = read_version(&candidate);
            return ChromeInstall {
                found: true,
                path: Some(candidate.to_string_lossy().into_owned()),
                version,
            };
        }
    }

    ChromeInstall {
        found: false,
        path: override_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        version: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_macos_bundle_plist_version() {
        let tmp = std::env::temp_dir().join(format!("flowdock-locate-{}", uuid::Uuid::new_v4()));
        let macos = tmp.join("Google Chrome.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let exe = macos.join("Google Chrome");
        std::fs::write(&exe, b"").unwrap();
        let plist = tmp.join("Google Chrome.app/Contents/Info.plist");
        std::fs::write(
            &plist,
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleShortVersionString</key>
  <string>136.0.7103.93</string>
</dict>
</plist>"#,
        )
        .unwrap();

        let install = locate_chrome(Some(exe.to_str().unwrap()));
        assert!(install.found);
        assert_eq!(install.version.as_deref(), Some("136.0.7103.93"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn returns_not_found_for_missing_override() {
        let missing = "/nonexistent/path/to/Google Chrome";
        let install = locate_chrome(Some(missing));
        assert!(!install.found);
        assert_eq!(install.path.as_deref(), Some(missing));
        assert_eq!(install.version, None);
    }
}
