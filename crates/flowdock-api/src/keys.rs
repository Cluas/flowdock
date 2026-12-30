use rand::RngCore;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

pub const API_KEY_PREFIX: &str = "fsk_";
pub const API_KEY_SECRET_LEN: usize = 32;
const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// Generates a new API key `fsk_<32 base62 chars>` using rejection sampling from OS CSPRNG.
pub fn new_api_key() -> String {
    let mut out = String::with_capacity(API_KEY_PREFIX.len() + API_KEY_SECRET_LEN);
    out.push_str(API_KEY_PREFIX);
    let mut buf = [0u8; 48];
    let mut rng = rand::rng();
    while out.len() < API_KEY_PREFIX.len() + API_KEY_SECRET_LEN {
        rng.fill_bytes(&mut buf);
        for &b in &buf {
            if b >= 248 {
                continue;
            }
            out.push(BASE62[(b % 62) as usize] as char);
            if out.len() == API_KEY_PREFIX.len() + API_KEY_SECRET_LEN {
                break;
            }
        }
    }
    out
}

pub fn hash_api_key(key: &str) -> String {
    hex::encode(Sha256::digest(key.as_bytes()))
}

pub fn key_visible_prefix(key: &str) -> String {
    key.chars().take(12).collect()
}

pub fn is_valid_key_format(token: &str) -> bool {
    let Some(rest) = token.strip_prefix(API_KEY_PREFIX) else {
        return false;
    };
    rest.len() == API_KEY_SECRET_LEN && rest.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Extracts `Bearer fsk_...` from an Authorization header.
pub fn bearer_key(header: Option<&str>) -> Option<&str> {
    let h = header?.trim();
    let (scheme, token) = h.split_once(char::is_whitespace)?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let tok = token.trim();
    if is_valid_key_format(tok) {
        Some(tok)
    } else {
        None
    }
}

/// Constant-time comparison of two hex-encoded digests.
pub fn same_hash_hex(a: &str, b: &str) -> bool {
    let Ok(x) = hex::decode(a) else {
        return false;
    };
    let Ok(y) = hex::decode(b) else {
        return false;
    };
    if x.len() != y.len() {
        return false;
    }
    let mut diff = 0u8;
    for (bx, by) in x.iter().zip(y.iter()) {
        diff |= bx ^ by;
    }
    diff == 0
}

/// Sliding-window rate limiter (default 60 req/min per key).
pub struct RateLimiter {
    limit: usize,
    window_ms: i64,
    buckets: Mutex<HashMap<String, VecDeque<i64>>>,
}

impl RateLimiter {
    pub fn new(limit_per_min: usize) -> Self {
        Self {
            limit: limit_per_min,
            window_ms: 60_000,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn take(&self, key: &str, now_ms: i64) -> Result<(), u64> {
        let mut map = self.buckets.lock().unwrap();
        let q = map.entry(key.to_string()).or_default();
        let cutoff = now_ms - self.window_ms;
        while q.front().is_some_and(|&ts| ts <= cutoff) {
            q.pop_front();
        }
        if q.len() >= self.limit {
            let oldest = *q.front().unwrap_or(&now_ms);
            let wait_ms = (oldest + self.window_ms - now_ms).max(1000);
            let retry_after = ((wait_ms + 999) / 1000) as u64;
            return Err(retry_after);
        }
        q.push_back(now_ms);
        Ok(())
    }

    pub fn forget(&self, key: &str) {
        self.buckets.lock().unwrap().remove(key);
    }
}
