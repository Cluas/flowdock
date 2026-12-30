use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use flowdock_domain::REMOTE_LINK_TTL_SEC;
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde_json::Value;
use sha2::Sha256;
use std::collections::HashMap;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkVerifyError {
    Bad,
    Expired,
}

#[derive(Clone)]
pub struct LinkSigner {
    secret: [u8; 32],
}

impl LinkSigner {
    pub fn from_bytes(secret: [u8; 32]) -> Self {
        Self { secret }
    }

    pub fn random() -> Self {
        let mut secret = [0u8; 32];
        rand::rng().fill_bytes(&mut secret);
        Self { secret }
    }

    fn mac(&self, output_id: &str, key_id: &str, exp: i64) -> String {
        let mut mac = HmacSha256::new_from_slice(&self.secret).expect("HMAC key size");
        let msg = format!("flowdock-link.v1.{output_id}.{key_id}.{exp}");
        mac.update(msg.as_bytes());
        URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
    }

    /// Generates an absolute signed download URL valid for 1 hour (rounded to minute).
    pub fn link(&self, base: &str, output_id: &str, key_id: &str, now_ms: i64) -> String {
        let exp = ((now_ms + 59_999) / 60_000) * 60 + REMOTE_LINK_TTL_SEC as i64;
        let sig = self.mac(output_id, key_id, exp);
        let base = base.trim_end_matches('/');
        format!("{base}/v1/outputs/{output_id}/content?k={key_id}&exp={exp}&sig={sig}")
    }

    pub fn verify(
        &self,
        output_id: &str,
        params: &HashMap<String, String>,
        now_ms: i64,
    ) -> Result<String, LinkVerifyError> {
        let key_id = params.get("k").map(String::as_str).unwrap_or("");
        let exp_raw = params.get("exp").map(String::as_str).unwrap_or("");
        let sig = params.get("sig").map(String::as_str).unwrap_or("");

        if Uuid::parse_str(key_id).is_err() || Uuid::parse_str(output_id).is_err() {
            return Err(LinkVerifyError::Bad);
        }
        let exp: i64 = exp_raw.parse().map_err(|_| LinkVerifyError::Bad)?;
        if sig.len() != 43 {
            return Err(LinkVerifyError::Bad);
        }

        let want = self.mac(output_id, key_id, exp);
        if !constant_time_eq(want.as_bytes(), sig.as_bytes()) {
            return Err(LinkVerifyError::Bad);
        }
        if exp * 1000 < now_ms {
            return Err(LinkVerifyError::Expired);
        }
        Ok(key_id.to_string())
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn has_link_query(params: &HashMap<String, String>) -> bool {
    params.contains_key("sig") || params.contains_key("exp") || params.contains_key("k")
}

/// Recursively adds `downloadUrl` next to every `contentUrl` of `/v1/outputs/{uuid}/content`.
pub fn decorate_links(val: Value, signer: &LinkSigner, base: &str, key_id: &str, now_ms: i64) -> Value {
    match val {
        Value::Array(arr) => Value::Array(
            arr.into_iter()
                .map(|item| decorate_links(item, signer, base, key_id, now_ms))
                .collect(),
        ),
        Value::Object(mut map) => {
            let content_url = map
                .get("contentUrl")
                .and_then(|v| v.as_str())
                .map(String::from);
            for (_, v) in map.iter_mut() {
                let taken = std::mem::replace(v, Value::Null);
                *v = decorate_links(taken, signer, base, key_id, now_ms);
            }
            if let Some(url) = content_url
                && let Some(rest) = url.strip_prefix("/v1/outputs/")
                && let Some(id) = rest.strip_suffix("/content")
                && Uuid::parse_str(id).is_ok()
            {
                let signed = signer.link(base, id, key_id, now_ms);
                map.insert("downloadUrl".into(), Value::String(signed));
            }
            Value::Object(map)
        }
        other => other,
    }
}
