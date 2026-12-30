use std::path::{Path, PathBuf};

use flowdock_domain::{CookieLike, FlowDockError};
use rusqlite::{Connection, OpenFlags};

/// Chrome stores cookie timestamps as microseconds since 1601-01-01 UTC.
pub const CHROME_EPOCH_OFFSET_MS: i64 = 11_644_473_600_000;

pub fn chrome_time(unix_ms: i64) -> i64 {
    unix_ms.saturating_add(CHROME_EPOCH_OFFSET_MS).saturating_mul(1000)
}

/// Candidate locations of Chrome's default profile cookie database.
pub fn cookie_files(user_data_dir: &Path) -> [PathBuf; 2] {
    let default_dir = user_data_dir.join("Default");
    [
        default_dir.join("Network").join("Cookies"),
        default_dir.join("Cookies"),
    ]
}

/// Read-only query of Chrome's SQLite cookie store returning ONLY `(host_key, name)`
/// for unexpired cookies. Never selects `encrypted_value` or `value`.
///
/// Returns `Ok(None)` if no cookie database exists yet for this profile.
pub fn read_cookie_names(
    user_data_dir: &Path,
    now_ms: i64,
) -> Result<Option<Vec<CookieLike>>, FlowDockError> {
    let Some(file) = cookie_files(user_data_dir).into_iter().find(|p| p.is_file()) else {
        return Ok(None);
    };

    let conn = Connection::open_with_flags(
        &file,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| FlowDockError::chrome(format!("Failed to open Chrome cookie store: {e}")))?;

    let threshold = chrome_time(now_ms);
    let mut stmt = conn
        .prepare("SELECT host_key, name FROM cookies WHERE expires_utc = 0 OR expires_utc > ?1")
        .map_err(|e| FlowDockError::chrome(format!("Failed to query Chrome cookie store: {e}")))?;

    let rows = stmt
        .query_map([threshold], |row| {
            let domain: String = row.get(0)?;
            let name: String = row.get(1)?;
            Ok(CookieLike { name, domain })
        })
        .map_err(|e| FlowDockError::chrome(format!("Failed to read Chrome cookies: {e}")))?;

    let mut out = Vec::new();
    for row in rows {
        if let Ok(cookie) = row {
            out.push(cookie);
        }
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowdock_domain::{infer_session_from_cookies, SessionState};

    #[test]
    fn reads_only_unexpired_cookie_host_and_name() {
        let tmp = std::env::temp_dir().join(format!("flowdock-cookies-{}", uuid::Uuid::new_v4()));
        let net_dir = tmp.join("Default/Network");
        std::fs::create_dir_all(&net_dir).unwrap();
        let db_path = net_dir.join("Cookies");

        let now_ms = 1_750_000_000_000i64;
        let future_utc = chrome_time(now_ms + 60_000);
        let past_utc = chrome_time(now_ms - 60_000);

        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE cookies (
                host_key TEXT NOT NULL,
                name TEXT NOT NULL,
                encrypted_value BLOB NOT NULL,
                expires_utc INTEGER NOT NULL
            );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO cookies (host_key, name, encrypted_value, expires_utc) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![".google.com", "__Secure-1PSID", b"secret-bytes", future_utc],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO cookies (host_key, name, encrypted_value, expires_utc) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![".google.com", "SID", b"expired-secret", past_utc],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO cookies (host_key, name, encrypted_value, expires_utc) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params!["flow.google.com", "SESSION_ONLY", b"session", 0i64],
        )
        .unwrap();
        drop(conn);

        let cookies = read_cookie_names(&tmp, now_ms).unwrap().unwrap();
        assert_eq!(cookies.len(), 2);
        assert!(cookies
            .iter()
            .any(|c| c.domain == ".google.com" && c.name == "__Secure-1PSID"));
        assert!(cookies
            .iter()
            .any(|c| c.domain == "flow.google.com" && c.name == "SESSION_ONLY"));
        assert!(!cookies.iter().any(|c| c.name == "SID"));
        assert_eq!(
            infer_session_from_cookies(Some(&cookies)),
            SessionState::SignedIn
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn falls_back_to_legacy_cookies_path_and_none_when_missing() {
        let tmp = std::env::temp_dir().join(format!("flowdock-cookies-legacy-{}", uuid::Uuid::new_v4()));
        assert_eq!(read_cookie_names(&tmp, 1_750_000_000_000).unwrap(), None);

        let default_dir = tmp.join("Default");
        std::fs::create_dir_all(&default_dir).unwrap();
        let conn = Connection::open(default_dir.join("Cookies")).unwrap();
        conn.execute_batch(
            "CREATE TABLE cookies (host_key TEXT, name TEXT, expires_utc INTEGER);
             INSERT INTO cookies VALUES ('.google.com', 'PREF', 0);",
        )
        .unwrap();
        drop(conn);

        let cookies = read_cookie_names(&tmp, 1_750_000_000_000).unwrap().unwrap();
        assert_eq!(cookies.len(), 1);
        assert_eq!(cookies[0].name, "PREF");
        assert_eq!(
            infer_session_from_cookies(Some(&cookies)),
            SessionState::SignedOut
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
