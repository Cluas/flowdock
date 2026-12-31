use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use flowdock_domain::{FlowDockError, Result};
use rand::RngCore;
use std::sync::Mutex;

const BLOB_VERSION: u8 = 1;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

pub const KEYCHAIN_SERVICE: &str = "com.flowdock.app";
pub const KEYCHAIN_ACCOUNT: &str = "master-key";

/// Encryption vault for sensitive secrets (e.g. proxy passwords, tunnel tokens).
/// Implementations MUST fail closed when unavailable and never store plaintext.
pub trait Vault: Send + Sync {
    fn available(&self) -> bool;
    fn encrypt(&self, plain: &str) -> Result<Vec<u8>>;
    fn decrypt(&self, blob: &[u8]) -> Result<String>;
}

fn encrypt_with_key(key: &[u8; KEY_LEN], plain: &str) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| FlowDockError::vault(format!("Invalid vault key: {e}")))?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plain.as_bytes())
        .map_err(|e| FlowDockError::vault(format!("Vault encryption failed: {e}")))?;

    let mut out = Vec::with_capacity(1 + NONCE_LEN + ciphertext.len());
    out.push(BLOB_VERSION);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

fn decrypt_with_key(key: &[u8; KEY_LEN], blob: &[u8]) -> Result<String> {
    if blob.len() < 1 + NONCE_LEN + 16 {
        return Err(FlowDockError::vault("Encrypted vault blob is truncated"));
    }
    if blob[0] != BLOB_VERSION {
        return Err(FlowDockError::vault(format!(
            "Unsupported vault blob version {}",
            blob[0]
        )));
    }
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|e| FlowDockError::vault(format!("Invalid vault key: {e}")))?;
    let nonce = Nonce::from_slice(&blob[1..1 + NONCE_LEN]);
    let plaintext = cipher
        .decrypt(nonce, &blob[1 + NONCE_LEN..])
        .map_err(|_| FlowDockError::vault("Vault decryption failed (invalid key or corrupted blob)"))?;
    String::from_utf8(plaintext)
        .map_err(|_| FlowDockError::vault("Decrypted vault payload is not valid UTF-8"))
}

/// Ephemeral in-memory AES-256-GCM vault for tests and non-persistent runs.
pub struct MemoryVault {
    key: [u8; KEY_LEN],
}

impl MemoryVault {
    pub fn new() -> Self {
        let mut key = [0u8; KEY_LEN];
        rand::rng().fill_bytes(&mut key);
        Self { key }
    }

    pub fn from_key(key: [u8; KEY_LEN]) -> Self {
        Self { key }
    }
}

impl Default for MemoryVault {
    fn default() -> Self {
        Self::new()
    }
}

impl Vault for MemoryVault {
    fn available(&self) -> bool {
        true
    }

    fn encrypt(&self, plain: &str) -> Result<Vec<u8>> {
        encrypt_with_key(&self.key, plain)
    }

    fn decrypt(&self, blob: &[u8]) -> Result<String> {
        decrypt_with_key(&self.key, blob)
    }
}

/// Fail-closed vault stub for testing unavailability or platforms without a secure enclave.
pub struct UnavailableVault {
    reason: String,
}

impl UnavailableVault {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl Default for UnavailableVault {
    fn default() -> Self {
        Self::new("OS vault is unavailable")
    }
}

impl Vault for UnavailableVault {
    fn available(&self) -> bool {
        false
    }

    fn encrypt(&self, _plain: &str) -> Result<Vec<u8>> {
        Err(FlowDockError::vault(self.reason.clone()))
    }

    fn decrypt(&self, _blob: &[u8]) -> Result<String> {
        Err(FlowDockError::vault(self.reason.clone()))
    }
}

/// macOS Keychain-backed vault: stores a 32-byte master key under service `"com.flowdock.app"`
/// and account `"master-key"`, then encrypts/decrypts blobs locally with AES-256-GCM.
/// Strictly fail-closed if Keychain access fails.
pub struct MacOsKeychainVault {
    service: String,
    account: String,
    cached_key: Mutex<Option<[u8; KEY_LEN]>>,
    cached_available: Mutex<Option<bool>>,
}

impl MacOsKeychainVault {
    pub fn new() -> Self {
        Self {
            service: KEYCHAIN_SERVICE.to_string(),
            account: KEYCHAIN_ACCOUNT.to_string(),
            cached_key: Mutex::new(None),
            cached_available: Mutex::new(None),
        }
    }

    pub fn with_item(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
            cached_key: Mutex::new(None),
            cached_available: Mutex::new(None),
        }
    }

    #[cfg(target_os = "macos")]
    fn probe_available(&self) -> bool {
        if self.cached_key.lock().ok().is_some_and(|g| g.is_some()) {
            return true;
        }
        if let Ok(guard) = self.cached_available.lock()
            && let Some(cached) = *guard
        {
            return cached;
        }
        // Check default Keychain availability without reading secret bytes
        // (avoids blocking app startup on an interactive Keychain prompt when
        // no encrypted secrets have been requested yet; encrypt/decrypt still
        // strictly fail closed via load_or_create_key()).
        let ok = security_framework::os::macos::keychain::SecKeychain::default().is_ok();
        if let Ok(mut guard) = self.cached_available.lock() {
            *guard = Some(ok);
        }
        ok
    }

    #[cfg(not(target_os = "macos"))]
    fn probe_available(&self) -> bool {
        false
    }

    #[cfg(target_os = "macos")]
    fn load_or_create_key(&self) -> Result<[u8; KEY_LEN]> {
        let mut guard = self
            .cached_key
            .lock()
            .map_err(|_| FlowDockError::vault("Keychain vault lock poisoned"))?;
        if let Some(key) = *guard {
            return Ok(key);
        }

        const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

        match security_framework::passwords::get_generic_password(&self.service, &self.account) {
            Ok(bytes) => {
                if bytes.len() != KEY_LEN {
                    return Err(FlowDockError::vault(format!(
                        "Keychain master key has invalid length {} (expected {KEY_LEN})",
                        bytes.len()
                    )));
                }
                let mut key = [0u8; KEY_LEN];
                key.copy_from_slice(&bytes);
                *guard = Some(key);
                Ok(key)
            }
            Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => {
                let mut key = [0u8; KEY_LEN];
                rand::rng().fill_bytes(&mut key);
                security_framework::passwords::set_generic_password(
                    &self.service,
                    &self.account,
                    &key,
                )
                .map_err(|e| {
                    FlowDockError::vault(format!("Failed to store master key in macOS Keychain: {e}"))
                })?;
                *guard = Some(key);
                Ok(key)
            }
            Err(err) => Err(FlowDockError::vault(format!(
                "macOS Keychain unavailable ({}): {}",
                err.code(),
                err.message().unwrap_or_default()
            ))),
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn load_or_create_key(&self) -> Result<[u8; KEY_LEN]> {
        Err(FlowDockError::vault(
            "macOS Keychain is not available on this platform",
        ))
    }
}

impl Default for MacOsKeychainVault {
    fn default() -> Self {
        Self::new()
    }
}

impl Vault for MacOsKeychainVault {
    fn available(&self) -> bool {
        self.probe_available()
    }

    fn encrypt(&self, plain: &str) -> Result<Vec<u8>> {
        let key = self.load_or_create_key()?;
        encrypt_with_key(&key, plain)
    }

    fn decrypt(&self, blob: &[u8]) -> Result<String> {
        let key = self.load_or_create_key()?;
        decrypt_with_key(&key, blob)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flowdock_domain::ErrorCode;

    #[test]
    fn memory_vault_roundtrip_and_tamper_detection() {
        let vault = MemoryVault::new();
        assert!(vault.available());

        let secret = "p@ssw0rd:with:colons!🔐";
        let blob1 = vault.encrypt(secret).unwrap();
        let blob2 = vault.encrypt(secret).unwrap();
        // Random nonce ensures distinct ciphertexts.
        assert_ne!(blob1, blob2);
        assert_eq!(vault.decrypt(&blob1).unwrap(), secret);
        assert_eq!(vault.decrypt(&blob2).unwrap(), secret);

        // Tampering with ciphertext fails closed.
        let mut tampered = blob1.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xff;
        let err = vault.decrypt(&tampered).unwrap_err();
        assert_eq!(err.code, ErrorCode::Vault);

        // Wrong key fails closed.
        let other = MemoryVault::new();
        let err = other.decrypt(&blob1).unwrap_err();
        assert_eq!(err.code, ErrorCode::Vault);
    }

    #[test]
    fn unavailable_vault_fails_closed() {
        let vault = UnavailableVault::new("Keychain locked");
        assert!(!vault.available());
        let enc_err = vault.encrypt("secret").unwrap_err();
        assert_eq!(enc_err.code, ErrorCode::Vault);
        assert!(enc_err.message.contains("Keychain locked"));

        let dec_err = vault.decrypt(&[1, 2, 3]).unwrap_err();
        assert_eq!(dec_err.code, ErrorCode::Vault);
    }
}
