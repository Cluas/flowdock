use std::path::PathBuf;

use flowdock_domain::FlowDockError;

/// Switches that must never appear: they open debugging to other processes or mark the browser as automated.
pub const FORBIDDEN_SWITCHES: &[&str] = &[
    "--remote-debugging-port",
    "--remote-debugging-address",
    "--enable-automation",
    "--headless",
    "--disable-web-security",
    "--no-sandbox",
    "--proxy-bypass-list",
    "--load-extension",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromeLaunchSpec {
    pub user_data_dir: PathBuf,
    /// Loopback forwarder `"127.0.0.1:<port>"`, or `None` for a profile with no proxy.
    pub proxy_server: Option<String>,
    /// `http(s)` URL, or `"about:blank"` when the session navigates after applying timezone override.
    pub start_url: String,
    pub window_size: Option<(u32, u32)>,
    /// Chrome display language (e.g. `en-US`, `vi`, `ja`).
    pub lang: Option<String>,
    pub window_position: Option<(i32, i32)>,
    /// `true` = control mode (`--remote-debugging-pipe`); `false` = plain mode (no debug switches).
    pub control: bool,
    /// `true` = run with `--headless=new` (full Chrome, zero OS window / Dock icon, renders inside FlowDock Live Viewer).
    pub headless: bool,
    /// Recognizable profile window title.
    pub window_name: Option<String>,
}

impl Default for ChromeLaunchSpec {
    fn default() -> Self {
        Self {
            user_data_dir: PathBuf::new(),
            proxy_server: None,
            start_url: "about:blank".to_string(),
            window_size: None,
            lang: None,
            window_position: None,
            control: true,
            headless: false,
            window_name: None,
        }
    }
}

/// Letters (any script), digits, spaces and a few safe separators; at most 60 characters.
pub fn safe_window_name(name: Option<&str>) -> Option<String> {
    let raw = name?;
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let allowed = ch.is_alphabetic()
            || ch.is_numeric()
            || matches!(
                ch,
                ' ' | '\u{00B7}' | '-' | '_' | '(' | ')' | '.' | ',' | '#' | '&' | '+'
            );
        if allowed {
            cleaned.push(ch);
        } else {
            cleaned.push(' ');
        }
    }
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = collapsed.chars().take(60).collect();
    let trimmed = truncated.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn is_safe_start_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return false;
    }
    let rest = if lower.starts_with("https://") {
        &url[8..]
    } else {
        &url[7..]
    };
    !rest.is_empty() && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn is_valid_loopback_proxy(proxy: &str) -> bool {
    let Some(port_str) = proxy.strip_prefix("127.0.0.1:") else {
        return false;
    };
    if port_str.is_empty() || port_str.len() > 5 || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(port_str.parse::<u32>(), Ok(1..=65535))
}

fn is_valid_lang(lang: &str) -> bool {
    let mut parts = lang.split('-');
    let Some(primary) = parts.next() else {
        return false;
    };
    if !(2..=3).contains(&primary.len()) || !primary.bytes().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(region) => {
            if parts.next().is_some() {
                return false;
            }
            (2..=3).contains(&region.len())
                && region
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        }
    }
}

pub fn check_forbidden_switches(args: &[String]) -> Result<(), FlowDockError> {
    for arg in args {
        if arg == "--headless=new" {
            continue;
        }
        for forbidden in FORBIDDEN_SWITCHES {
            if arg == forbidden
                || arg
                    .strip_prefix(forbidden)
                    .is_some_and(|rest| rest.starts_with('='))
            {
                return Err(FlowDockError::validation(format!("forbidden switch {arg}")));
            }
        }
    }
    Ok(())
}

pub fn build_chrome_args(spec: &ChromeLaunchSpec) -> Result<Vec<String>, FlowDockError> {
    if !spec.user_data_dir.is_absolute() {
        return Err(FlowDockError::validation("userDataDir must be absolute"));
    }
    if spec.start_url != "about:blank" && !is_safe_start_url(&spec.start_url) {
        return Err(FlowDockError::validation("startUrl must be http(s)"));
    }

    let mut args = vec![format!("--user-data-dir={}", spec.user_data_dir.display())];
    if spec.control {
        args.push("--remote-debugging-pipe".to_string());
        if spec.headless {
            args.push("--headless=new".to_string());
        }
    }
    args.push("--no-first-run".to_string());
    args.push("--no-default-browser-check".to_string());
    if spec.control {
        args.push("--disable-features=CalculateNativeWinOcclusion".to_string());
        args.push("--disable-backgrounding-occluded-windows".to_string());
    }

    if let Some(proxy) = &spec.proxy_server {
        if !is_valid_loopback_proxy(proxy) {
            return Err(FlowDockError::validation(
                "proxyServer must be the loopback forwarder",
            ));
        }
        args.push(format!("--proxy-server=http://{proxy}"));
        args.push("--force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string());
    }

    if let Some(lang) = &spec.lang {
        if !is_valid_lang(lang) {
            return Err(FlowDockError::validation("invalid lang"));
        }
        args.push(format!("--lang={lang}"));
    }

    if let Some((w, h)) = spec.window_size {
        args.push(format!("--window-size={w},{h}"));
    }
    if let Some((x, y)) = spec.window_position {
        args.push(format!("--window-position={x},{y}"));
    }
    if let Some(name) = safe_window_name(spec.window_name.as_deref()) {
        args.push(format!("--window-name={name}"));
    }

    args.push(spec.start_url.clone());

    check_forbidden_switches(&args)?;
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_control_mode_args_with_proxy_and_window_name() {
        let spec = ChromeLaunchSpec {
            user_data_dir: PathBuf::from("/tmp/flowdock-profile-1"),
            proxy_server: Some("127.0.0.1:41234".into()),
            start_url: "about:blank".into(),
            window_size: Some((1280, 800)),
            lang: Some("en-US".into()),
            window_position: Some((100, 50)),
            control: true,
            headless: false,
            window_name: Some("Profile #1 --remote-debugging-port=9222".into()),
        };
        let args = build_chrome_args(&spec).unwrap();
        assert!(args.contains(&"--user-data-dir=/tmp/flowdock-profile-1".to_string()));
        assert!(args.contains(&"--remote-debugging-pipe".to_string()));
        assert!(args.contains(&"--proxy-server=http://127.0.0.1:41234".to_string()));
        assert!(args.contains(&"--force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_string()));
        assert!(args.contains(&"--lang=en-US".to_string()));
        assert!(args.contains(&"--window-size=1280,800".to_string()));
        assert!(args.contains(&"--window-position=100,50".to_string()));
        assert_eq!(args.last().unwrap(), "about:blank");
        check_forbidden_switches(&args).unwrap();
    }

    #[test]
    fn builds_plain_mode_without_debugging_switches() {
        let spec = ChromeLaunchSpec {
            user_data_dir: PathBuf::from("/tmp/flowdock-plain"),
            proxy_server: Some("127.0.0.1:8080".into()),
            start_url: "https://flow.google.com/".into(),
            control: false,
            ..Default::default()
        };
        let args = build_chrome_args(&spec).unwrap();
        assert!(!args.iter().any(|a| a.contains("debugging")));
        assert!(!args.iter().any(|a| a.contains("Occlusion")));
        assert!(args.contains(&"--proxy-server=http://127.0.0.1:8080".to_string()));
    }

    #[test]
    fn rejects_invalid_inputs_and_forbidden_switches() {
        let rel = ChromeLaunchSpec {
            user_data_dir: PathBuf::from("relative/dir"),
            ..Default::default()
        };
        assert!(build_chrome_args(&rel).is_err());

        let bad_proxy = ChromeLaunchSpec {
            user_data_dir: PathBuf::from("/tmp/p"),
            proxy_server: Some("10.0.0.1:8080".into()),
            ..Default::default()
        };
        assert!(build_chrome_args(&bad_proxy).is_err());

        let bad_url = ChromeLaunchSpec {
            user_data_dir: PathBuf::from("/tmp/p"),
            start_url: "file:///etc/passwd".into(),
            ..Default::default()
        };
        assert!(build_chrome_args(&bad_url).is_err());

        let bad_lang = ChromeLaunchSpec {
            user_data_dir: PathBuf::from("/tmp/p"),
            lang: Some("en_US".into()),
            ..Default::default()
        };
        assert!(build_chrome_args(&bad_lang).is_err());

        for sw in FORBIDDEN_SWITCHES {
            assert!(check_forbidden_switches(&[sw.to_string()]).is_err());
            assert!(check_forbidden_switches(&[format!("{sw}=1")]).is_err());
        }
    }
}
