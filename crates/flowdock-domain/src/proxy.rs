use regex::Regex;
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyScheme {
    Http,
    Https,
    Socks5,
}

impl ProxyScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks5 => "socks5",
        }
    }

    /// SOCKS5 is always routed as `socks5h` so DNS is resolved through the proxy (no local DNS leak).
    pub fn upstream_scheme(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
            Self::Socks5 => "socks5h",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedProxy {
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub password: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyCheck {
    pub ok: bool,
    pub checked_at: i64,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub country_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub city: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub latency_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyView {
    pub scheme: ProxyScheme,
    pub host: String,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub username: Option<String>,
    pub has_password: bool,
    pub last_check: Option<ProxyCheck>,
}

static SCHEME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^([a-z][a-z0-9+.-]*)://").unwrap());
static HOSTNAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^([a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)(\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*$")
        .unwrap()
});

fn percent_decode(s: &str) -> std::result::Result<String, String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err("Invalid percent-encoding in proxy credentials".to_string());
            }
            let hex_str = std::str::from_utf8(&bytes[i + 1..i + 3])
                .map_err(|_| "Invalid percent-encoding".to_string())?;
            let val = u8::from_str_radix(hex_str, 16)
                .map_err(|_| "Invalid percent-encoding".to_string())?;
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "Proxy credentials are not valid UTF-8".to_string())
}

fn percent_encode_cred(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

fn parse_port(raw: &str) -> Option<u16> {
    if raw.is_empty() || raw.len() > 5 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = raw.parse().ok()?;
    if (1..=65535).contains(&n) {
        Some(n as u16)
    } else {
        None
    }
}

fn valid_host(host: &str, v6: bool) -> bool {
    if v6 {
        host.contains(':') && host.parse::<Ipv6Addr>().is_ok()
    } else {
        host.parse::<Ipv4Addr>().is_ok() || (!host.is_empty() && host.len() <= 253 && HOSTNAME_RE.is_match(host))
    }
}

fn split_host_port(s: &str) -> Option<(String, String, Option<String>, bool)> {
    if let Some(after_open) = s.strip_prefix('[') {
        let end = after_open.find(']')?;
        let rest_after_bracket = &after_open[end + 1..];
        let after_colon = rest_after_bracket.strip_prefix(':')?;
        let host = after_open[..end].to_string();
        if let Some(colon) = after_colon.find(':') {
            Some((
                host,
                after_colon[..colon].to_string(),
                Some(after_colon[colon + 1..].to_string()),
                true,
            ))
        } else {
            Some((host, after_colon.to_string(), None, true))
        }
    } else {
        let mut parts = s.splitn(3, ':');
        let host = parts.next()?.to_string();
        let port = parts.next()?.to_string();
        let rest = parts.next().map(|r| r.to_string());
        Some((host, port, rest, false))
    }
}

pub fn parse_proxy_line(input: &str) -> std::result::Result<ParsedProxy, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err("Proxy cannot be empty".to_string());
    }
    if raw.chars().any(|c| c.is_whitespace()) {
        return Err("Proxy cannot contain whitespace".to_string());
    }

    let mut scheme = ProxyScheme::Http;
    let mut rest = raw.to_string();
    if let Some(cap) = SCHEME_RE.captures(raw) {
        let s = cap.get(1).unwrap().as_str().to_ascii_lowercase();
        scheme = match s.as_str() {
            "http" => ProxyScheme::Http,
            "https" => ProxyScheme::Https,
            "socks" | "socks5" | "socks5h" => ProxyScheme::Socks5,
            other => {
                return Err(format!(
                    "Unsupported proxy scheme \"{other}\" — use http, https, or socks5"
                ))
            }
        };
        rest = raw[cap.get(0).unwrap().end()..].trim_end_matches('/').to_string();
    }
    if rest.is_empty() {
        return Err("Missing proxy host and port".to_string());
    }

    let mut username: Option<String> = None;
    let mut password: Option<String> = None;
    let mut host_part = rest.as_str();

    if let Some(at_idx) = rest.rfind('@') {
        let cred = &rest[..at_idx];
        host_part = &rest[at_idx + 1..];
        let (u_raw, p_raw) = match cred.find(':') {
            Some(c) => (&cred[..c], Some(&cred[c + 1..])),
            None => (cred, None),
        };
        let u = percent_decode(u_raw)?;
        if u.is_empty() {
            return Err("Missing proxy username before @".to_string());
        }
        let p = match p_raw {
            Some(pr) => {
                let decoded = percent_decode(pr)?;
                if decoded.is_empty() {
                    None
                } else {
                    Some(decoded)
                }
            }
            None => None,
        };
        username = Some(u);
        password = p;
    }

    let (host, port_str, trailing, is_v6) =
        split_host_port(host_part).ok_or_else(|| "Expected host:port, e.g. 1.2.3.4:8080".to_string())?;
    if !valid_host(&host, is_v6) {
        return Err(format!("Invalid proxy host \"{host}\""));
    }
    let port = parse_port(&port_str).ok_or_else(|| "Proxy port must be 1..=65535".to_string())?;

    if let Some(tail) = trailing {
        if username.is_some() {
            return Err("Proxy has both user@ and :user:pass — use only one format".to_string());
        }
        let colon = tail.find(':').ok_or_else(|| "Expected host:port:user:pass".to_string())?;
        if colon == 0 {
            return Err("Expected host:port:user:pass".to_string());
        }
        let u = percent_decode(&tail[..colon])?;
        let p = percent_decode(&tail[colon + 1..])?;
        username = Some(u);
        password = if p.is_empty() { None } else { Some(p) };
    }

    Ok(ParsedProxy {
        scheme,
        host: host.to_ascii_lowercase(),
        port,
        username,
        password,
    })
}

pub fn host_port(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

pub fn upstream_url(p: &ParsedProxy) -> String {
    let scheme = p.scheme.upstream_scheme();
    let hp = host_port(&p.host, p.port);
    match (&p.username, &p.password) {
        (Some(u), Some(pw)) => format!(
            "{scheme}://{}:{}@{hp}",
            percent_encode_cred(u),
            percent_encode_cred(pw)
        ),
        (Some(u), None) => format!("{scheme}://{}@{hp}", percent_encode_cred(u)),
        (None, _) => format!("{scheme}://{hp}"),
    }
}

pub fn mask_proxy(p: &ParsedProxy) -> String {
    let hp = host_port(&p.host, p.port);
    match (&p.username, &p.password) {
        (Some(u), Some(_)) => format!("{}://{u}:••••@{hp}", p.scheme.as_str()),
        (Some(u), None) => format!("{}://{u}@{hp}", p.scheme.as_str()),
        (None, _) => format!("{}://{hp}", p.scheme.as_str()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkProxyLine {
    pub line: usize,
    pub raw: String,
    pub parsed: std::result::Result<ParsedProxy, String>,
}

pub fn parse_proxy_list(text: &str) -> Vec<BulkProxyLine> {
    text.lines()
        .enumerate()
        .map(|(i, raw)| (i + 1, raw.trim().to_string()))
        .filter(|(_, raw)| !raw.is_empty() && !raw.starts_with('#'))
        .map(|(line, raw)| {
            let parsed = parse_proxy_line(&raw);
            BulkProxyLine { line, raw, parsed }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_supported_proxy_forms() {
        let a = parse_proxy_line("1.2.3.4:8080").unwrap();
        assert_eq!(a.scheme, ProxyScheme::Http);
        assert_eq!(a.host, "1.2.3.4");
        assert_eq!(a.port, 8080);

        let b = parse_proxy_line("1.2.3.4:1080:alice:pa:ss:word").unwrap();
        assert_eq!(b.username.as_deref(), Some("alice"));
        assert_eq!(b.password.as_deref(), Some("pa:ss:word"));

        let c = parse_proxy_line("socks5://user%401:p%3Ass@proxy.example.com:1080").unwrap();
        assert_eq!(c.scheme, ProxyScheme::Socks5);
        assert_eq!(c.username.as_deref(), Some("user@1"));
        assert_eq!(c.password.as_deref(), Some("p:ss"));
        assert!(upstream_url(&c).starts_with("socks5h://"));

        let d = parse_proxy_line("https://[2001:db8::1]:8443").unwrap();
        assert_eq!(d.scheme, ProxyScheme::Https);
        assert_eq!(d.host, "2001:db8::1");
        assert_eq!(d.port, 8443);
    }

    #[test]
    fn rejects_invalid_proxy_forms() {
        assert!(parse_proxy_line("").is_err());
        assert!(parse_proxy_line("ftp://1.2.3.4:21").is_err());
        assert!(parse_proxy_line("1.2.3.4:99999").is_err());
        assert!(parse_proxy_line("u@1.2.3.4:8080:u:p").is_err());
    }
}
