use crate::vault::Vault;
use flowdock_domain::{
    ApiKeyView, ApiScope, AppliedNetwork, BindingState, Character, CharacterBinding, ChromeView,
    FlowAccountView, FlowDockError, FlowKind, FlowRefs, FollowUps, ImageSegmentBox, Job, JobOrigin,
    JobSpec, JobStage, JobStatus, LogoState, NetworkPrefs, NetworkView, OAuthGrantView, Output,
    OutputLogoInfo, OutputVariant, ParsedProxy, Profile, ProxyCheck, ProxyView, Result,
    SessionState, SessionView, Settings, VoiceChoice,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

const SCHEMA_VERSION: i64 = 2;
pub const API_AUDIT_KEEP_MS: i64 = 7 * 24 * 60 * 60 * 1000;
pub const API_AUDIT_MAX_ROWS: i64 = 5000;

fn db_err(e: rusqlite::Error) -> FlowDockError {
    FlowDockError::internal(format!("Database error: {e}"))
}

fn serde_err(e: serde_json::Error) -> FlowDockError {
    FlowDockError::internal(format!("JSON serialization error: {e}"))
}

pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

// ───────────────────────── Auxiliary Records ─────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewProfile {
    pub id: String,
    pub name: String,
    pub avatar: u8,
    pub note: String,
    pub proxy: Option<ParsedProxy>,
    pub network: Option<NetworkPrefs>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewJob {
    pub id: String,
    pub batch_id: String,
    pub profile_id: Option<String>,
    pub pool: Vec<String>,
    pub pinned: bool,
    pub spec: JobSpec,
    pub estimate: i64,
    pub owner: String,
    pub turn_id: Option<String>,
    pub idempotency_key: Option<String>,
    pub request_hash: Option<String>,
    pub parent_output_id: Option<String>,
    pub origin: Option<JobOrigin>,
    pub owner_label: Option<String>,
    pub character_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRecord {
    pub job: Job,
    pub seq: i64,
    pub not_before: Option<i64>,
    pub flow_refs: Option<FlowRefs>,
    pub submit_uncertain: bool,
    pub pressed_at: Option<i64>,
    pub updated_at: i64,
    pub owner: String,
    pub turn_id: String,
    pub idempotency_key: Option<String>,
    pub request_hash: Option<String>,
    pub stage_at: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct JobPatch {
    pub profile_id: Option<Option<String>>,
    pub not_before: Option<Option<i64>>,
    pub status: Option<JobStatus>,
    pub stage: Option<Option<JobStage>>,
    pub note: Option<Option<String>>,
    pub error: Option<Option<String>>,
    pub error_code: Option<Option<String>>,
    pub price: Option<Option<i64>>,
    pub charged: Option<Option<i64>>,
    pub credits_after: Option<Option<i64>>,
    pub attempts: Option<u32>,
    pub flow_refs: Option<Option<FlowRefs>>,
    pub submit_uncertain: Option<bool>,
    pub resumable: Option<bool>,
    pub paid_retry: Option<Option<bool>>,
    pub pressed_at: Option<Option<i64>>,
    pub submitted_at: Option<Option<i64>>,
    pub started_at: Option<Option<i64>>,
    pub finished_at: Option<Option<i64>>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobsPage {
    pub jobs: Vec<Job>,
    pub count_more: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputRecord {
    pub id: String,
    pub job_id: String,
    pub index: u32,
    pub kind: FlowKind,
    pub name: String,
    pub local_path: String,
    pub bytes: u64,
    pub sha256: String,
    pub mime: String,
    pub media_id: String,
    pub created_at: i64,
    pub project_id: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
    pub variant: OutputVariant,
    pub favorite: bool,
    pub deleted_at: Option<i64>,
    pub logo_state: Option<LogoState>,
    pub logo_note: Option<String>,
    pub has_original: bool,
    pub original_path: Option<String>,
    pub in_flow: bool,
    pub follow_ups: Option<FollowUps>,
    #[serde(default)]
    pub has_alpha: bool,
}

impl OutputRecord {
    pub fn to_domain(&self) -> Output {
        Output {
            id: self.id.clone(),
            index: self.index,
            kind: self.kind,
            name: self.name.clone(),
            bytes: self.bytes,
            url: self.local_path.clone(),
            favorite: self.favorite,
            variant: Some(self.variant),
            width: self.width,
            height: self.height,
            duration_ms: self.duration_ms,
            follow_ups: self.follow_ups.clone(),
            in_flow: self.in_flow,
            logo: self.logo_state.map(|state| OutputLogoInfo {
                state,
                note: self.logo_note.clone(),
                has_original: self.has_original,
            }),
            has_alpha: self.has_alpha,
            segments: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetRecord {
    pub token: String,
    pub name: String,
    pub local_path: String,
    pub bytes: u64,
    pub kind: FlowKind,
    pub mime: Option<String>,
    pub duration_ms: Option<u64>,
    pub rights_confirmed_at: Option<i64>,
    pub source: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyRecord {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub sha256: String,
    pub scopes: Vec<ApiScope>,
    pub daily_cap: i64,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub remote: bool,
}

impl ApiKeyRecord {
    pub fn to_view(&self, spent_today: i64) -> ApiKeyView {
        ApiKeyView {
            id: self.id.clone(),
            name: self.name.clone(),
            prefix: self.prefix.clone(),
            scopes: self.scopes.clone(),
            daily_cap: self.daily_cap,
            spent_today,
            created_at: self.created_at,
            last_used_at: self.last_used_at,
            revoked_at: self.revoked_at,
            remote: self.remote,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdempotencyRecord {
    pub key_id: String,
    pub idem_key: String,
    pub request_hash: String,
    pub job_id: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthClientRecord {
    pub id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
    pub created_at: i64,
    pub granted_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthGrantRecord {
    pub id: String,
    pub client_id: String,
    pub key_id: String,
    pub scopes: Vec<ApiScope>,
    pub redirect_uri: String,
    pub access_sha256: String,
    pub access_expires: i64,
    pub refresh_sha256: String,
    pub refresh_expires: i64,
    pub prev_refresh_sha256: Option<String>,
    pub prev_refresh_until: Option<i64>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

impl OAuthGrantRecord {
    pub fn to_view(&self, client_name: String, key_name: String) -> OAuthGrantView {
        let redirect_host = self
            .redirect_uri
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .and_then(|authority| authority.split(':').next())
            .filter(|h| !h.is_empty())
            .unwrap_or(&self.redirect_uri)
            .to_string();
        OAuthGrantView {
            id: self.id.clone(),
            client_name,
            redirect_host,
            key_id: self.key_id.clone(),
            key_name,
            scopes: self.scopes.clone(),
            created_at: self.created_at,
            last_used_at: self.last_used_at,
            expires_at: self.refresh_expires,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiAuditRecord {
    pub ts: i64,
    pub key_id: Option<String>,
    pub transport: String,
    pub method: String,
    pub route: String,
    pub status: u16,
    pub ms: u64,
    pub remote: bool,
    pub ip: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct StoredNetwork {
    #[serde(default)]
    prefs: NetworkPrefs,
    #[serde(default)]
    applied: Option<AppliedNetwork>,
}

// ───────────────────────── Store ─────────────────────────

pub struct Store {
    conn: Mutex<Connection>,
    vault: Arc<dyn Vault>,
}

impl Store {
    pub fn open(path: impl AsRef<Path>, vault: Arc<dyn Vault>) -> Result<Self> {
        let conn = Connection::open(path).map_err(db_err)?;
        Self::init(conn, vault)
    }

    pub fn open_in_memory(vault: Arc<dyn Vault>) -> Result<Self> {
        let conn = Connection::open_in_memory().map_err(db_err)?;
        Self::init(conn, vault)
    }

    fn init(conn: Connection, vault: Arc<dyn Vault>) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;",
        )
        .map_err(db_err)?;
        let store = Self {
            conn: Mutex::new(conn),
            vault,
        };
        store.migrate()?;
        Ok(store)
    }

    pub fn vault_available(&self) -> bool {
        self.vault.available()
    }

    pub fn backup(&self, to: impl AsRef<Path>) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let escaped = to.as_ref().to_string_lossy().replace('\'', "''");
        conn.execute_batch(&format!("VACUUM INTO '{escaped}'"))
            .map_err(db_err)
    }

    fn migrate(&self) -> Result<()> {
        let mut conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(db_err)?;
        if version > SCHEMA_VERSION {
            return Err(FlowDockError::internal(format!(
                "Database schema version {version} is newer than supported {SCHEMA_VERSION}"
            )));
        }
        if version < 1 {
            let tx = conn.transaction().map_err(db_err)?;
            Self::apply_v1(&tx)?;
            tx.commit().map_err(db_err)?;
        }
        if version < 2 {
            let tx = conn.transaction().map_err(db_err)?;
            Self::apply_v2(&tx)?;
            tx.commit().map_err(db_err)?;
        }
        Ok(())
    }

    fn apply_v2(tx: &Transaction<'_>) -> Result<()> {
        let has_col: bool = tx
            .prepare("PRAGMA table_info(outputs)")
            .map_err(db_err)?
            .query_map([], |r| r.get::<_, String>(1))
            .map_err(db_err)?
            .filter_map(|r| r.ok())
            .any(|name| name == "has_alpha");
        if !has_col {
            tx.execute_batch("ALTER TABLE outputs ADD COLUMN has_alpha INTEGER NOT NULL DEFAULT 0;")
                .map_err(db_err)?;
        }
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS output_segments (
                output_id TEXT PRIMARY KEY REFERENCES outputs(id) ON DELETE CASCADE,
                segments_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
            PRAGMA user_version = 2;",
        )
        .map_err(db_err)
    }

    fn apply_v1(tx: &Transaction<'_>) -> Result<()> {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS kv_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS profiles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                avatar INTEGER NOT NULL,
                note TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                last_opened_at INTEGER,
                proxy_json TEXT,
                proxy_secret BLOB,
                proxy_check_json TEXT,
                network_json TEXT,
                session_state TEXT NOT NULL DEFAULT 'unknown',
                session_checked_at INTEGER,
                flow_project TEXT,
                flow_credits INTEGER,
                flow_credits_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS jobs (
                id TEXT PRIMARY KEY,
                batch_id TEXT NOT NULL,
                profile_id TEXT REFERENCES profiles(id) ON DELETE SET NULL,
                pool_json TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                not_before INTEGER,
                seq INTEGER NOT NULL,
                spec_json TEXT NOT NULL,
                status TEXT NOT NULL,
                stage TEXT,
                note TEXT,
                error TEXT,
                error_code TEXT,
                estimate INTEGER NOT NULL,
                price INTEGER,
                charged INTEGER,
                credits_after INTEGER,
                attempts INTEGER NOT NULL DEFAULT 0,
                flow_refs_json TEXT,
                submit_uncertain INTEGER NOT NULL DEFAULT 0,
                resumable INTEGER NOT NULL DEFAULT 0,
                paid_retry INTEGER,
                expected INTEGER NOT NULL DEFAULT 1,
                pressed_at INTEGER,
                submitted_at INTEGER,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                started_at INTEGER,
                finished_at INTEGER,
                owner TEXT NOT NULL DEFAULT 'ui',
                turn_id TEXT NOT NULL,
                idempotency_key TEXT,
                request_hash TEXT,
                parent_output_id TEXT,
                stage_at INTEGER,
                origin TEXT NOT NULL DEFAULT 'batch',
                owner_label TEXT,
                character_ids_json TEXT
            );
            CREATE INDEX IF NOT EXISTS jobs_status_idx ON jobs (status, created_at, seq);
            CREATE INDEX IF NOT EXISTS jobs_created_idx ON jobs (created_at, seq);
            CREATE INDEX IF NOT EXISTS jobs_owner_idx ON jobs (owner, created_at);

            CREATE TABLE IF NOT EXISTS outputs (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                idx INTEGER NOT NULL,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                local_path TEXT NOT NULL,
                bytes INTEGER NOT NULL,
                sha256 TEXT NOT NULL,
                mime TEXT NOT NULL,
                media_id TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                project_id TEXT,
                width INTEGER,
                height INTEGER,
                duration_ms INTEGER,
                variant TEXT NOT NULL DEFAULT 'original',
                favorite INTEGER NOT NULL DEFAULT 0,
                deleted_at INTEGER,
                logo_state TEXT,
                logo_note TEXT,
                has_original INTEGER NOT NULL DEFAULT 0,
                original_path TEXT,
                in_flow INTEGER NOT NULL DEFAULT 1,
                follow_ups_json TEXT
            );
            CREATE INDEX IF NOT EXISTS outputs_job_idx ON outputs (job_id, idx);
            CREATE INDEX IF NOT EXISTS outputs_created_idx ON outputs (created_at);

            CREATE TABLE IF NOT EXISTS assets (
                token TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                local_path TEXT NOT NULL,
                bytes INTEGER NOT NULL,
                kind TEXT NOT NULL DEFAULT 'image',
                mime TEXT,
                duration_ms INTEGER,
                rights_confirmed_at INTEGER,
                source TEXT NOT NULL DEFAULT 'picked',
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS asset_owners (
                asset_token TEXT NOT NULL,
                owner TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                PRIMARY KEY (asset_token, owner)
            );
            CREATE TABLE IF NOT EXISTS asset_uploads (
                asset_token TEXT NOT NULL,
                profile_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
                project_id TEXT NOT NULL,
                flow_media_id TEXT NOT NULL,
                flow_item_id TEXT,
                uploaded_at INTEGER NOT NULL,
                PRIMARY KEY (asset_token, profile_id, project_id)
            );

            CREATE TABLE IF NOT EXISTS characters (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                personality TEXT NOT NULL DEFAULT '',
                portrait_token TEXT NOT NULL,
                body_token TEXT,
                voice_json TEXT NOT NULL,
                content_hash TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                deleted_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS character_bindings (
                character_id TEXT NOT NULL REFERENCES characters(id) ON DELETE CASCADE,
                profile_id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
                project_id TEXT NOT NULL DEFAULT '',
                flow_character_id TEXT,
                flow_voice_id TEXT,
                content_hash TEXT NOT NULL,
                state TEXT NOT NULL,
                error TEXT,
                synced_at INTEGER NOT NULL,
                PRIMARY KEY (character_id, profile_id, project_id)
            );

            CREATE TABLE IF NOT EXISTS api_keys (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                prefix TEXT NOT NULL,
                sha256 TEXT NOT NULL UNIQUE,
                scopes_json TEXT NOT NULL,
                daily_cap INTEGER NOT NULL DEFAULT 0,
                remote INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                last_used_at INTEGER,
                revoked_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS idempotency_keys (
                key_id TEXT NOT NULL,
                idem_key TEXT NOT NULL,
                request_hash TEXT NOT NULL,
                job_id TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                PRIMARY KEY (key_id, idem_key)
            );
            CREATE TABLE IF NOT EXISTS oauth_clients (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                redirect_uris_json TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                granted_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS oauth_grants (
                id TEXT PRIMARY KEY,
                client_id TEXT NOT NULL REFERENCES oauth_clients(id) ON DELETE CASCADE,
                key_id TEXT NOT NULL,
                scopes_json TEXT NOT NULL,
                redirect_uri TEXT NOT NULL,
                access_sha256 TEXT NOT NULL UNIQUE,
                access_expires INTEGER NOT NULL,
                refresh_sha256 TEXT NOT NULL UNIQUE,
                refresh_expires INTEGER NOT NULL,
                prev_refresh_sha256 TEXT,
                prev_refresh_until INTEGER,
                created_at INTEGER NOT NULL,
                last_used_at INTEGER,
                revoked_at INTEGER
            );
            CREATE INDEX IF NOT EXISTS oauth_grants_key_idx ON oauth_grants (key_id);
            CREATE INDEX IF NOT EXISTS oauth_grants_prev_idx ON oauth_grants (prev_refresh_sha256);

            CREATE TABLE IF NOT EXISTS api_audit (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts INTEGER NOT NULL,
                key_id TEXT,
                transport TEXT NOT NULL,
                method TEXT NOT NULL,
                route TEXT NOT NULL,
                status INTEGER NOT NULL,
                ms INTEGER NOT NULL,
                remote INTEGER NOT NULL DEFAULT 0,
                ip TEXT
            );
            CREATE INDEX IF NOT EXISTS api_audit_ts_idx ON api_audit (ts);

            CREATE TABLE IF NOT EXISTS secrets (
                name TEXT PRIMARY KEY,
                blob BLOB NOT NULL,
                updated_at INTEGER NOT NULL
            );

            PRAGMA user_version = 1;",
        )
        .map_err(db_err)
    }

    // ───────────────────────── Profiles ─────────────────────────

    fn encrypt_proxy(&self, proxy: Option<&ParsedProxy>) -> Result<(Option<String>, Option<Vec<u8>>)> {
        let Some(p) = proxy else {
            return Ok((None, None));
        };
        let secret = match p.password.as_deref() {
            Some(pw) if !pw.is_empty() => Some(self.vault.encrypt(pw)?),
            _ => None,
        };
        let stripped = ParsedProxy {
            scheme: p.scheme,
            host: p.host.clone(),
            port: p.port,
            username: p.username.clone(),
            password: None,
        };
        let json = serde_json::to_string(&stripped).map_err(serde_err)?;
        Ok((Some(json), secret))
    }

    fn row_to_profile(row: &rusqlite::Row<'_>) -> rusqlite::Result<Profile> {
        let proxy_json: Option<String> = row.get("proxy_json")?;
        let proxy_secret: Option<Vec<u8>> = row.get("proxy_secret")?;
        let proxy_check_json: Option<String> = row.get("proxy_check_json")?;
        let network_json: Option<String> = row.get("network_json")?;
        let session_state_str: String = row.get("session_state")?;
        let session_checked_at: Option<i64> = row.get("session_checked_at")?;
        let flow_credits: Option<i64> = row.get("flow_credits")?;
        let flow_credits_at: Option<i64> = row.get("flow_credits_at")?;

        let last_check: Option<ProxyCheck> = proxy_check_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());

        let proxy = proxy_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<ParsedProxy>(s).ok())
            .map(|p| ProxyView {
                scheme: p.scheme,
                host: p.host,
                port: p.port,
                username: p.username,
                has_password: proxy_secret.as_ref().is_some_and(|b| !b.is_empty()),
                last_check,
            });

        let stored_net: StoredNetwork = network_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();

        let session_state = match session_state_str.as_str() {
            "signed_in" => SessionState::SignedIn,
            "signed_out" => SessionState::SignedOut,
            _ => SessionState::Unknown,
        };

        Ok(Profile {
            id: row.get("id")?,
            name: row.get("name")?,
            avatar: row.get::<_, i64>("avatar")? as u8,
            note: row.get("note")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
            last_opened_at: row.get("last_opened_at")?,
            proxy,
            chrome: ChromeView::default(),
            session: SessionView {
                state: session_state,
                checked_at: session_checked_at,
            },
            network: NetworkView {
                prefs: stored_net.prefs,
                applied: stored_net.applied,
            },
            flow: FlowAccountView {
                credits: flow_credits,
                credits_at: flow_credits_at,
            },
        })
    }

    pub fn insert_profile(&self, input: &NewProfile, now: i64) -> Result<Profile> {
        let (proxy_json, proxy_secret) = self.encrypt_proxy(input.proxy.as_ref())?;
        let net = StoredNetwork {
            prefs: input.network.clone().unwrap_or_default(),
            applied: None,
        };
        let network_json = serde_json::to_string(&net).map_err(serde_err)?;

        {
            let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
            conn.execute(
                "INSERT INTO profiles (id, name, avatar, note, created_at, updated_at, proxy_json, proxy_secret, network_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    input.id,
                    input.name,
                    input.avatar as i64,
                    input.note,
                    now,
                    now,
                    proxy_json,
                    proxy_secret,
                    network_json,
                ],
            )
            .map_err(db_err)?;
        }

        self.get_profile(&input.id)?
            .ok_or_else(|| FlowDockError::internal("Inserted profile missing"))
    }

    pub fn get_profile(&self, id: &str) -> Result<Option<Profile>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.query_row(
            "SELECT * FROM profiles WHERE id = ?1",
            params![id],
            Self::row_to_profile,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn list_profiles(&self) -> Result<Vec<Profile>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let mut stmt = conn
            .prepare("SELECT * FROM profiles ORDER BY created_at ASC, rowid ASC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], Self::row_to_profile)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Updates profile metadata and optionally replaces proxy (`Some(Some(p))` sets, `Some(None)` clears, `None` keeps)
    /// and/or network preferences.
    pub fn update_profile(
        &self,
        id: &str,
        name: &str,
        avatar: u8,
        note: &str,
        proxy: Option<Option<&ParsedProxy>>,
        network: Option<&NetworkPrefs>,
        now: i64,
    ) -> Result<Profile> {
        let encrypted = match proxy {
            Some(p) => Some(self.encrypt_proxy(p)?),
            None => None,
        };

        {
            let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
            if let Some(prefs) = network {
                let existing_net: Option<String> = conn
                    .query_row(
                        "SELECT network_json FROM profiles WHERE id = ?1",
                        params![id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(db_err)?
                    .flatten();
                let mut stored: StoredNetwork = existing_net
                    .as_deref()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_default();
                stored.prefs = prefs.clone();
                let net_json = serde_json::to_string(&stored).map_err(serde_err)?;
                conn.execute(
                    "UPDATE profiles SET network_json = ?1 WHERE id = ?2",
                    params![net_json, id],
                )
                .map_err(db_err)?;
            }

            match encrypted {
                Some((proxy_json, proxy_secret)) => {
                    conn.execute(
                        "UPDATE profiles
                         SET name = ?1, avatar = ?2, note = ?3, updated_at = ?4,
                             proxy_json = ?5, proxy_secret = ?6, proxy_check_json = NULL
                         WHERE id = ?7",
                        params![name, avatar as i64, note, now, proxy_json, proxy_secret, id],
                    )
                    .map_err(db_err)?;
                }
                None => {
                    conn.execute(
                        "UPDATE profiles SET name = ?1, avatar = ?2, note = ?3, updated_at = ?4 WHERE id = ?5",
                        params![name, avatar as i64, note, now, id],
                    )
                    .map_err(db_err)?;
                }
            }
        }

        self.get_profile(id)?
            .ok_or_else(|| FlowDockError::not_found(format!("Profile {id} not found")))
    }

    pub fn delete_profile(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute("DELETE FROM profiles WHERE id = ?1", params![id])
            .map_err(db_err)?;
        Ok(())
    }

    /// Returns the full `ParsedProxy` including decrypted password. Fails closed if the vault cannot decrypt.
    pub fn profile_proxy_secret(&self, id: &str) -> Result<Option<ParsedProxy>> {
        let (proxy_json, proxy_secret): (Option<String>, Option<Vec<u8>>) = {
            let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
            let row = conn
                .query_row(
                    "SELECT proxy_json, proxy_secret FROM profiles WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(db_err)?;
            match row {
                Some(pair) => pair,
                None => return Ok(None),
            }
        };

        let Some(json) = proxy_json else {
            return Ok(None);
        };
        let mut parsed: ParsedProxy = serde_json::from_str(&json).map_err(serde_err)?;
        if let Some(blob) = proxy_secret.filter(|b| !b.is_empty()) {
            parsed.password = Some(self.vault.decrypt(&blob)?);
        }
        Ok(Some(parsed))
    }

    pub fn set_proxy_check(&self, id: &str, check: &ProxyCheck) -> Result<()> {
        let json = serde_json::to_string(check).map_err(serde_err)?;
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE profiles SET proxy_check_json = ?1 WHERE id = ?2 AND proxy_json IS NOT NULL",
            params![json, id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn set_session(&self, id: &str, state: SessionState, checked_at: i64) -> Result<()> {
        let state_str = match state {
            SessionState::SignedIn => "signed_in",
            SessionState::SignedOut => "signed_out",
            SessionState::Unknown => "unknown",
        };
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE profiles SET session_state = ?1, session_checked_at = ?2 WHERE id = ?3",
            params![state_str, checked_at, id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn set_network_applied(&self, id: &str, applied: Option<&AppliedNetwork>) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let existing_net: Option<String> = conn
            .query_row(
                "SELECT network_json FROM profiles WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?
            .flatten();
        let mut stored: StoredNetwork = existing_net
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default();
        stored.applied = applied.cloned();
        let net_json = serde_json::to_string(&stored).map_err(serde_err)?;
        conn.execute(
            "UPDATE profiles SET network_json = ?1 WHERE id = ?2",
            params![net_json, id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn touch_profile_opened(&self, id: &str, at: i64) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE profiles SET last_opened_at = ?1 WHERE id = ?2",
            params![at, id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn set_flow_project(&self, id: &str, project_id: Option<&str>) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE profiles SET flow_project = ?1 WHERE id = ?2",
            params![project_id, id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn set_flow_credits(&self, id: &str, credits: i64, at: i64) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE profiles SET flow_credits = ?1, flow_credits_at = ?2 WHERE id = ?3",
            params![credits, at, id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    // ───────────────────────── Jobs ─────────────────────────

    fn parse_enum<T: for<'de> Deserialize<'de>>(raw: &str) -> Option<T> {
        serde_json::from_str(&format!("\"{raw}\"")).ok()
    }

    fn enum_str<T: Serialize>(val: &T) -> String {
        serde_json::to_string(val)
            .unwrap_or_default()
            .trim_matches('"')
            .to_string()
    }

    fn row_to_job_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<JobRecord> {
        let pool_json: String = row.get("pool_json")?;
        let pool: Vec<String> = serde_json::from_str(&pool_json).unwrap_or_default();
        let spec_json: String = row.get("spec_json")?;
        let spec: JobSpec = serde_json::from_str(&spec_json).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })?;
        let status_str: String = row.get("status")?;
        let status = Self::parse_enum(&status_str).unwrap_or(JobStatus::Failed);
        let stage_str: Option<String> = row.get("stage")?;
        let stage = stage_str.as_deref().and_then(Self::parse_enum);
        let origin_str: String = row.get("origin")?;
        let origin = Self::parse_enum(&origin_str);
        let flow_refs_json: Option<String> = row.get("flow_refs_json")?;
        let flow_refs: Option<FlowRefs> = flow_refs_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());
        let char_ids_json: Option<String> = row.get("character_ids_json")?;
        let character_ids: Option<Vec<String>> = char_ids_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());
        let paid_retry: Option<i64> = row.get("paid_retry")?;

        let job = Job {
            id: row.get("id")?,
            batch_id: row.get("batch_id")?,
            profile_id: row.get("profile_id")?,
            pool,
            pinned: row.get::<_, i64>("pinned")? != 0,
            spec,
            status,
            stage,
            note: row.get("note")?,
            error: row.get("error")?,
            error_code: row.get("error_code")?,
            estimate: row.get("estimate")?,
            price: row.get("price")?,
            charged: row.get("charged")?,
            credits_after: row.get("credits_after")?,
            attempts: row.get::<_, i64>("attempts")? as u32,
            created_at: row.get("created_at")?,
            started_at: row.get("started_at")?,
            submitted_at: row.get("submitted_at")?,
            finished_at: row.get("finished_at")?,
            outputs: Vec::new(),
            expected: row.get::<_, i64>("expected")? as u32,
            resumable: row.get::<_, i64>("resumable")? != 0,
            uncertain: row.get::<_, i64>("submit_uncertain")? != 0,
            paid_retry: paid_retry.map(|v| v != 0),
            parent_output_id: row.get("parent_output_id")?,
            origin,
            owner_label: row.get("owner_label")?,
            character_ids,
        };

        Ok(JobRecord {
            job,
            seq: row.get("seq")?,
            not_before: row.get("not_before")?,
            flow_refs,
            submit_uncertain: row.get::<_, i64>("submit_uncertain")? != 0,
            pressed_at: row.get("pressed_at")?,
            updated_at: row.get("updated_at")?,
            owner: row.get("owner")?,
            turn_id: row.get("turn_id")?,
            idempotency_key: row.get("idempotency_key")?,
            request_hash: row.get("request_hash")?,
            stage_at: row.get("stage_at")?,
        })
    }

    fn attach_outputs(conn: &Connection, records: &mut [JobRecord]) -> Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        let ids: Vec<&str> = records.iter().map(|r| r.job.id.as_str()).collect();
        let ids_json = serde_json::to_string(&ids).map_err(serde_err)?;
        let mut stmt = conn
            .prepare(
                "SELECT * FROM outputs WHERE job_id IN (SELECT value FROM json_each(?1)) AND deleted_at IS NULL ORDER BY job_id, idx",
            )
            .map_err(db_err)?;
        let outputs = stmt
            .query_map(params![ids_json], Self::row_to_output)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;

        for rec in records.iter_mut() {
            rec.job.outputs = outputs
                .iter()
                .filter(|o| o.job_id == rec.job.id)
                .map(OutputRecord::to_domain)
                .collect();
        }
        Ok(())
    }

    pub fn insert_jobs(&self, jobs: &[NewJob], now: i64) -> Result<()> {
        let mut conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let tx = conn.transaction().map_err(db_err)?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO jobs (
                        id, batch_id, profile_id, pool_json, pinned, seq, spec_json, status,
                        estimate, attempts, expected, created_at, updated_at, owner, turn_id,
                        idempotency_key, request_hash, parent_output_id, origin, owner_label, character_ids_json
                     ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, ?7, 'queued',
                        ?8, 0, ?9, ?10, ?11, ?12, ?13,
                        ?14, ?15, ?16, ?17, ?18, ?19
                     )",
                )
                .map_err(db_err)?;

            for (idx, j) in jobs.iter().enumerate() {
                let pool_json = serde_json::to_string(&j.pool).map_err(serde_err)?;
                let spec_json = serde_json::to_string(&j.spec).map_err(serde_err)?;
                let turn_id = j.turn_id.as_deref().unwrap_or(&j.batch_id);
                let origin = j.origin.unwrap_or(JobOrigin::Batch);
                let origin_str = Self::enum_str(&origin);
                let char_ids_json = j
                    .character_ids
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(serde_err)?;
                stmt.execute(params![
                    j.id,
                    j.batch_id,
                    j.profile_id,
                    pool_json,
                    if j.pinned { 1 } else { 0 },
                    idx as i64,
                    spec_json,
                    j.estimate,
                    j.spec.count as i64,
                    now,
                    now,
                    j.owner,
                    turn_id,
                    j.idempotency_key,
                    j.request_hash,
                    j.parent_output_id,
                    origin_str,
                    j.owner_label,
                    char_ids_json,
                ])
                .map_err(db_err)?;
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn get_job(&self, id: &str) -> Result<Option<JobRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let mut rec = conn
            .query_row("SELECT * FROM jobs WHERE id = ?1", params![id], Self::row_to_job_record)
            .optional()
            .map_err(db_err)?;
        if let Some(ref mut r) = rec {
            Self::attach_outputs(&conn, std::slice::from_mut(r))?;
        }
        Ok(rec)
    }

    pub fn load_jobs(&self, limit: usize, before_created_at: Option<i64>) -> Result<JobsPage> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let fetch_limit = (limit as i64).saturating_add(1);
        let mut records = if let Some(before) = before_created_at {
            let mut stmt = conn
                .prepare(
                    "SELECT * FROM jobs WHERE created_at < ?1 ORDER BY created_at DESC, seq DESC LIMIT ?2",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![before, fetch_limit], Self::row_to_job_record)
                .map_err(db_err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        } else {
            let mut stmt = conn
                .prepare("SELECT * FROM jobs ORDER BY created_at DESC, seq DESC LIMIT ?1")
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![fetch_limit], Self::row_to_job_record)
                .map_err(db_err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };

        let has_more = records.len() > limit;
        if has_more {
            records.truncate(limit);
        }
        let count_more = if let Some(last) = records.last() {
            conn.query_row(
                "SELECT COUNT(*) FROM jobs WHERE created_at < ?1 OR (created_at = ?1 AND seq < ?2)",
                params![last.job.created_at, last.seq],
                |r| r.get::<_, i64>(0),
            )
            .map_err(db_err)? as usize
        } else {
            0
        };

        Self::attach_outputs(&conn, &mut records)?;
        Ok(JobsPage {
            jobs: records.into_iter().map(|r| r.job).collect(),
            count_more,
        })
    }

    pub fn queued_jobs(&self) -> Result<Vec<JobRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let mut stmt = conn
            .prepare("SELECT * FROM jobs WHERE status = 'queued' ORDER BY created_at ASC, seq ASC")
            .map_err(db_err)?;
        let mut records = stmt
            .query_map([], Self::row_to_job_record)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Self::attach_outputs(&conn, &mut records)?;
        Ok(records)
    }

    pub fn update_job(&self, id: &str, patch: &JobPatch) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let mut sets: Vec<&'static str> = vec!["updated_at = ?"];
        let mut vals: Vec<rusqlite::types::Value> = vec![patch.updated_at.into()];

        if let Some(ref v) = patch.profile_id {
            sets.push("profile_id = ?");
            vals.push(v.clone().into());
        }
        if let Some(v) = patch.not_before {
            sets.push("not_before = ?");
            vals.push(v.into());
        }
        if let Some(v) = patch.status {
            sets.push("status = ?");
            vals.push(Self::enum_str(&v).into());
        }
        if let Some(ref v) = patch.stage {
            sets.push("stage = ?");
            vals.push(v.map(|s| Self::enum_str(&s)).into());
            sets.push("stage_at = ?");
            vals.push(Some(patch.updated_at).into());
        }
        if let Some(ref v) = patch.note {
            sets.push("note = ?");
            vals.push(v.clone().into());
        }
        if let Some(ref v) = patch.error {
            sets.push("error = ?");
            vals.push(v.clone().into());
        }
        if let Some(ref v) = patch.error_code {
            sets.push("error_code = ?");
            vals.push(v.clone().into());
        }
        if let Some(v) = patch.price {
            sets.push("price = ?");
            vals.push(v.into());
        }
        if let Some(v) = patch.charged {
            sets.push("charged = ?");
            vals.push(v.into());
        }
        if let Some(v) = patch.credits_after {
            sets.push("credits_after = ?");
            vals.push(v.into());
        }
        if let Some(v) = patch.attempts {
            sets.push("attempts = ?");
            vals.push((v as i64).into());
        }
        if let Some(ref v) = patch.flow_refs {
            let json = v.as_ref().map(serde_json::to_string).transpose().map_err(serde_err)?;
            sets.push("flow_refs_json = ?");
            vals.push(json.into());
        }
        if let Some(v) = patch.submit_uncertain {
            sets.push("submit_uncertain = ?");
            vals.push(if v { 1i64 } else { 0i64 }.into());
        }
        if let Some(v) = patch.resumable {
            sets.push("resumable = ?");
            vals.push(if v { 1i64 } else { 0i64 }.into());
        }
        if let Some(v) = patch.paid_retry {
            sets.push("paid_retry = ?");
            vals.push(v.map(|b| if b { 1i64 } else { 0i64 }).into());
        }
        if let Some(v) = patch.pressed_at {
            sets.push("pressed_at = ?");
            vals.push(v.into());
        }
        if let Some(v) = patch.submitted_at {
            sets.push("submitted_at = ?");
            vals.push(v.into());
        }
        if let Some(v) = patch.started_at {
            sets.push("started_at = ?");
            vals.push(v.into());
        }
        if let Some(v) = patch.finished_at {
            sets.push("finished_at = ?");
            vals.push(v.into());
        }

        vals.push(id.to_string().into());
        let sql = format!("UPDATE jobs SET {} WHERE id = ?", sets.join(", "));
        conn.execute(&sql, rusqlite::params_from_iter(vals))
            .map_err(db_err)?;
        Ok(())
    }

    /// Crash recovery on startup: any `running` job is moved back to `queued` so the scheduler
    /// can resume or inspect it. Critically, `flow_refs_json` and `submitted_at` are NEVER cleared,
    /// and if `submitted_at`, `flow_refs_json`, or `submit_uncertain` is set, the job stays marked
    /// `resumable = 1` so Flow will NOT re-submit it.
    pub fn recover_crashed_jobs(&self, now: i64) -> Result<Vec<JobRecord>> {
        let mut conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let tx = conn.transaction().map_err(db_err)?;
        let mut recovered = {
            let mut stmt = tx
                .prepare("SELECT * FROM jobs WHERE status = 'running' ORDER BY created_at ASC, seq ASC")
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], Self::row_to_job_record)
                .map_err(db_err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(db_err)?;
            rows
        };

        for rec in &mut recovered {
            let has_submitted_state = rec.job.submitted_at.is_some()
                || rec.flow_refs.is_some()
                || rec.submit_uncertain;
            if has_submitted_state {
                tx.execute(
                    "UPDATE jobs
                     SET status = 'queued', stage = NULL, resumable = 1, updated_at = ?1,
                         note = COALESCE(note, 'Recovered after restart')
                     WHERE id = ?2",
                    params![now, rec.job.id],
                )
                .map_err(db_err)?;
                rec.job.status = JobStatus::Queued;
                rec.job.stage = None;
                rec.job.resumable = true;
            } else {
                tx.execute(
                    "UPDATE jobs
                     SET status = 'queued', stage = NULL,
                         profile_id = CASE WHEN pinned = 1 THEN profile_id ELSE NULL END,
                         updated_at = ?1
                     WHERE id = ?2",
                    params![now, rec.job.id],
                )
                .map_err(db_err)?;
                rec.job.status = JobStatus::Queued;
                rec.job.stage = None;
                if !rec.job.pinned {
                    rec.job.profile_id = None;
                }
            }
            rec.updated_at = now;
        }
        tx.commit().map_err(db_err)?;
        Self::attach_outputs(&conn, &mut recovered)?;
        Ok(recovered)
    }

    pub fn delete_jobs(&self, ids: &[String]) -> Result<()> {
        let mut conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let tx = conn.transaction().map_err(db_err)?;
        {
            let mut stmt = tx
                .prepare("DELETE FROM jobs WHERE id = ?1 AND status <> 'running'")
                .map_err(db_err)?;
            for id in ids {
                stmt.execute(params![id]).map_err(db_err)?;
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    // ───────────────────────── Outputs ─────────────────────────

    fn row_to_output(row: &rusqlite::Row<'_>) -> rusqlite::Result<OutputRecord> {
        let kind_str: String = row.get("kind")?;
        let kind = if kind_str == "video" {
            FlowKind::Video
        } else {
            FlowKind::Image
        };
        let variant_str: String = row.get("variant")?;
        let variant = Self::parse_enum(&variant_str).unwrap_or(OutputVariant::Original);
        let logo_state_str: Option<String> = row.get("logo_state")?;
        let logo_state = logo_state_str.as_deref().and_then(Self::parse_enum);
        let follow_ups_json: Option<String> = row.get("follow_ups_json")?;
        let follow_ups = follow_ups_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok());

        Ok(OutputRecord {
            id: row.get("id")?,
            job_id: row.get("job_id")?,
            index: row.get::<_, i64>("idx")? as u32,
            kind,
            name: row.get("name")?,
            local_path: row.get("local_path")?,
            bytes: row.get::<_, i64>("bytes")? as u64,
            sha256: row.get("sha256")?,
            mime: row.get("mime")?,
            media_id: row.get("media_id")?,
            created_at: row.get("created_at")?,
            project_id: row.get("project_id")?,
            width: row.get::<_, Option<i64>>("width")?.map(|v| v as u32),
            height: row.get::<_, Option<i64>>("height")?.map(|v| v as u32),
            duration_ms: row.get::<_, Option<i64>>("duration_ms")?.map(|v| v as u64),
            variant,
            favorite: row.get::<_, i64>("favorite")? != 0,
            deleted_at: row.get("deleted_at")?,
            logo_state,
            logo_note: row.get("logo_note")?,
            has_original: row.get::<_, i64>("has_original")? != 0,
            original_path: row.get("original_path")?,
            in_flow: row.get::<_, i64>("in_flow")? != 0,
            follow_ups,
            has_alpha: row.get::<_, i64>("has_alpha").unwrap_or(0) != 0,
        })
    }

    pub fn insert_output(&self, o: &OutputRecord) -> Result<()> {
        let kind_str = Self::enum_str(&o.kind);
        let variant_str = Self::enum_str(&o.variant);
        let logo_state_str = o.logo_state.as_ref().map(Self::enum_str);
        let follow_ups_json = o
            .follow_ups
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(serde_err)?;

        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO outputs (
                id, job_id, idx, kind, name, local_path, bytes, sha256, mime, media_id,
                created_at, project_id, width, height, duration_ms, variant, favorite,
                deleted_at, logo_state, logo_note, has_original, original_path, in_flow, follow_ups_json,
                has_alpha
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25
             )",
            params![
                o.id,
                o.job_id,
                o.index as i64,
                kind_str,
                o.name,
                o.local_path,
                o.bytes as i64,
                o.sha256,
                o.mime,
                o.media_id,
                o.created_at,
                o.project_id,
                o.width.map(|v| v as i64),
                o.height.map(|v| v as i64),
                o.duration_ms.map(|v| v as i64),
                variant_str,
                if o.favorite { 1 } else { 0 },
                o.deleted_at,
                logo_state_str,
                o.logo_note,
                if o.has_original { 1 } else { 0 },
                o.original_path,
                if o.in_flow { 1 } else { 0 },
                follow_ups_json,
                if o.has_alpha { 1 } else { 0 },
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn set_output_segments(
        &self,
        output_id: &str,
        segments: &[ImageSegmentBox],
        now: i64,
    ) -> Result<()> {
        let json = serde_json::to_string(segments).map_err(serde_err)?;
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO output_segments (output_id, segments_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(output_id) DO UPDATE SET
               segments_json = excluded.segments_json,
               updated_at = excluded.updated_at",
            params![output_id, json, now],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn get_output_segments(&self, output_id: &str) -> Result<Option<Vec<ImageSegmentBox>>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT segments_json FROM output_segments WHERE output_id = ?1",
                params![output_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(raw
            .as_deref()
            .and_then(|s| serde_json::from_str::<Vec<ImageSegmentBox>>(s).ok()))
    }

    pub fn list_all_output_segments(&self) -> Result<HashMap<String, Vec<ImageSegmentBox>>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let mut stmt = conn
            .prepare("SELECT output_id, segments_json FROM output_segments")
            .map_err(db_err)?;
        let mut out = HashMap::new();
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(db_err)?;
        for row in rows.flatten() {
            if let Ok(segs) = serde_json::from_str::<Vec<ImageSegmentBox>>(&row.1) {
                out.insert(row.0, segs);
            }
        }
        Ok(out)
    }

    pub fn get_output(&self, id: &str) -> Result<Option<OutputRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.query_row(
            "SELECT * FROM outputs WHERE id = ?1",
            params![id],
            Self::row_to_output,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn set_output_favorite(&self, id: &str, favorite: bool) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE outputs SET favorite = ?1 WHERE id = ?2",
            params![if favorite { 1 } else { 0 }, id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn set_output_logo(
        &self,
        id: &str,
        state: Option<LogoState>,
        note: Option<&str>,
        has_original: bool,
        original_path: Option<&str>,
    ) -> Result<()> {
        let state_str = state.as_ref().map(Self::enum_str);
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE outputs SET logo_state = ?1, logo_note = ?2, has_original = ?3, original_path = ?4 WHERE id = ?5",
            params![
                state_str,
                note,
                if has_original { 1 } else { 0 },
                original_path,
                id
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn update_output_file_meta(&self, id: &str, bytes: u64, sha256: &str) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE outputs SET bytes = ?1, sha256 = ?2 WHERE id = ?3",
            params![bytes as i64, sha256, id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn list_outputs(
        &self,
        limit: usize,
        before_created_at: Option<i64>,
        kind: Option<FlowKind>,
        favorite_only: bool,
    ) -> Result<Vec<OutputRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let mut conds = vec!["deleted_at IS NULL".to_string()];
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(k) = kind {
            conds.push("kind = ?".to_string());
            vals.push(Self::enum_str(&k).into());
        }
        if favorite_only {
            conds.push("favorite = 1".to_string());
        }
        if let Some(before) = before_created_at {
            conds.push("created_at < ?".to_string());
            vals.push(before.into());
        }
        vals.push((limit as i64).into());
        let sql = format!(
            "SELECT * FROM outputs WHERE {} ORDER BY created_at DESC, id DESC LIMIT ?",
            conds.join(" AND ")
        );
        let mut stmt = conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(vals), Self::row_to_output)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    // ───────────────────────── Characters & Bindings ─────────────────────────

    fn row_to_character(row: &rusqlite::Row<'_>) -> rusqlite::Result<Character> {
        let voice_json: String = row.get("voice_json")?;
        let voice: VoiceChoice = serde_json::from_str(&voice_json).unwrap_or(VoiceChoice::Auto);
        Ok(Character {
            id: row.get("id")?,
            name: row.get("name")?,
            personality: row.get("personality")?,
            portrait_token: row.get("portrait_token")?,
            portrait_path: None,
            body_token: row.get("body_token")?,
            voice,
            content_hash: row.get("content_hash")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
        })
    }

    pub fn save_character(&self, c: &Character) -> Result<()> {
        let voice_json = serde_json::to_string(&c.voice).map_err(serde_err)?;
        let mut conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let tx = conn.transaction().map_err(db_err)?;
        let prev_hash: Option<String> = tx
            .query_row(
                "SELECT content_hash FROM characters WHERE id = ?1",
                params![c.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;

        tx.execute(
            "INSERT INTO characters (id, name, personality, portrait_token, body_token, voice_json, content_hash, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               personality = excluded.personality,
               portrait_token = excluded.portrait_token,
               body_token = excluded.body_token,
               voice_json = excluded.voice_json,
               content_hash = excluded.content_hash,
               updated_at = excluded.updated_at",
            params![
                c.id,
                c.name,
                c.personality,
                c.portrait_token,
                c.body_token,
                voice_json,
                c.content_hash,
                c.created_at,
                c.updated_at,
            ],
        )
        .map_err(db_err)?;

        if prev_hash.as_deref().is_some_and(|h| h != c.content_hash) {
            tx.execute(
                "UPDATE character_bindings SET state = 'stale' WHERE character_id = ?1 AND state = 'ready'",
                params![c.id],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn get_character(&self, id: &str) -> Result<Option<Character>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.query_row(
            "SELECT * FROM characters WHERE id = ?1 AND deleted_at IS NULL",
            params![id],
            Self::row_to_character,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn list_characters(&self, include_deleted: bool) -> Result<Vec<Character>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let sql = if include_deleted {
            "SELECT * FROM characters ORDER BY created_at ASC, rowid ASC"
        } else {
            "SELECT * FROM characters WHERE deleted_at IS NULL ORDER BY created_at ASC, rowid ASC"
        };
        let mut stmt = conn.prepare(sql).map_err(db_err)?;
        let rows = stmt
            .query_map([], Self::row_to_character)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn delete_character(&self, id: &str, at: i64) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE characters SET deleted_at = ?1 WHERE id = ?2 AND deleted_at IS NULL",
            params![at, id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn put_character_binding(
        &self,
        b: &CharacterBinding,
        project_id: &str,
        synced_at: i64,
    ) -> Result<()> {
        let state_str = Self::enum_str(&b.state);
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO character_bindings (
                character_id, profile_id, project_id, flow_character_id, flow_voice_id,
                content_hash, state, error, synced_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(character_id, profile_id, project_id) DO UPDATE SET
               flow_character_id = excluded.flow_character_id,
               flow_voice_id = excluded.flow_voice_id,
               content_hash = excluded.content_hash,
               state = excluded.state,
               error = excluded.error,
               synced_at = excluded.synced_at",
            params![
                b.character_id,
                b.profile_id,
                project_id,
                b.flow_character_id,
                b.flow_voice_id,
                b.content_hash,
                state_str,
                b.error,
                synced_at,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn list_character_bindings(
        &self,
        character_id: Option<&str>,
        profile_id: Option<&str>,
    ) -> Result<Vec<CharacterBinding>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let mut conds = Vec::new();
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(cid) = character_id {
            conds.push("character_id = ?");
            vals.push(cid.to_string().into());
        }
        if let Some(pid) = profile_id {
            conds.push("profile_id = ?");
            vals.push(pid.to_string().into());
        }
        let where_clause = if conds.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conds.join(" AND "))
        };
        let sql = format!("SELECT * FROM character_bindings {where_clause} ORDER BY synced_at ASC");
        let mut stmt = conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(vals), |row| {
                let state_str: String = row.get("state")?;
                let state = Self::parse_enum(&state_str).unwrap_or(BindingState::Failed);
                Ok(CharacterBinding {
                    character_id: row.get("character_id")?,
                    profile_id: row.get("profile_id")?,
                    state,
                    content_hash: row.get("content_hash")?,
                    flow_character_id: row.get("flow_character_id")?,
                    flow_voice_id: row.get("flow_voice_id")?,
                    error: row.get("error")?,
                })
            })
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    // ───────────────────────── Assets & Owners ─────────────────────────

    pub fn upsert_asset(&self, a: &AssetRecord) -> Result<()> {
        let kind_str = Self::enum_str(&a.kind);
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO assets (token, name, local_path, bytes, kind, mime, duration_ms, rights_confirmed_at, source, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(token) DO UPDATE SET
               name = excluded.name,
               rights_confirmed_at = COALESCE(assets.rights_confirmed_at, excluded.rights_confirmed_at),
               duration_ms = COALESCE(assets.duration_ms, excluded.duration_ms),
               mime = COALESCE(assets.mime, excluded.mime)",
            params![
                a.token,
                a.name,
                a.local_path,
                a.bytes as i64,
                kind_str,
                a.mime,
                a.duration_ms.map(|v| v as i64),
                a.rights_confirmed_at,
                a.source,
                a.created_at,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn get_asset(&self, token: &str) -> Result<Option<AssetRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.query_row(
            "SELECT * FROM assets WHERE token = ?1",
            params![token],
            |row| {
                let kind_str: String = row.get("kind")?;
                let kind = if kind_str == "video" {
                    FlowKind::Video
                } else {
                    FlowKind::Image
                };
                Ok(AssetRecord {
                    token: row.get("token")?,
                    name: row.get("name")?,
                    local_path: row.get("local_path")?,
                    bytes: row.get::<_, i64>("bytes")? as u64,
                    kind,
                    mime: row.get("mime")?,
                    duration_ms: row.get::<_, Option<i64>>("duration_ms")?.map(|v| v as u64),
                    rights_confirmed_at: row.get("rights_confirmed_at")?,
                    source: row.get("source")?,
                    created_at: row.get("created_at")?,
                })
            },
        )
        .optional()
        .map_err(db_err)
    }

    pub fn confirm_asset_rights(&self, token: &str, at: i64) -> Result<bool> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let changed = conn
            .execute(
                "UPDATE assets SET rights_confirmed_at = COALESCE(rights_confirmed_at, ?1) WHERE token = ?2",
                params![at, token],
            )
            .map_err(db_err)?;
        Ok(changed > 0)
    }

    pub fn add_asset_owner(&self, token: &str, owner: &str, at: i64) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT OR IGNORE INTO asset_owners (asset_token, owner, created_at) VALUES (?1, ?2, ?3)",
            params![token, owner, at],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn asset_owned_by(&self, token: &str, owner: &str) -> Result<bool> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let exists = conn
            .query_row(
                "SELECT 1 FROM asset_owners WHERE asset_token = ?1 AND owner = ?2",
                params![token, owner],
                |_| Ok(true),
            )
            .optional()
            .map_err(db_err)?
            .unwrap_or(false);
        Ok(exists)
    }

    // ───────────────────────── API Keys & Idempotency ─────────────────────────

    fn row_to_api_key(row: &rusqlite::Row<'_>) -> rusqlite::Result<ApiKeyRecord> {
        let scopes_json: String = row.get("scopes_json")?;
        let scopes: Vec<ApiScope> = serde_json::from_str(&scopes_json).unwrap_or_default();
        Ok(ApiKeyRecord {
            id: row.get("id")?,
            name: row.get("name")?,
            prefix: row.get("prefix")?,
            sha256: row.get("sha256")?,
            scopes,
            daily_cap: row.get("daily_cap")?,
            created_at: row.get("created_at")?,
            last_used_at: row.get("last_used_at")?,
            revoked_at: row.get("revoked_at")?,
            remote: row.get::<_, i64>("remote")? != 0,
        })
    }

    pub fn add_api_key(&self, k: &ApiKeyRecord) -> Result<()> {
        let scopes_json = serde_json::to_string(&k.scopes).map_err(serde_err)?;
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO api_keys (id, name, prefix, sha256, scopes_json, daily_cap, remote, created_at, last_used_at, revoked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                k.id,
                k.name,
                k.prefix,
                k.sha256,
                scopes_json,
                k.daily_cap,
                if k.remote { 1 } else { 0 },
                k.created_at,
                k.last_used_at,
                k.revoked_at,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn api_key_by_hash(&self, sha256: &str) -> Result<Option<ApiKeyRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.query_row(
            "SELECT * FROM api_keys WHERE sha256 = ?1",
            params![sha256],
            Self::row_to_api_key,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn list_api_keys(&self) -> Result<Vec<ApiKeyRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let mut stmt = conn
            .prepare("SELECT * FROM api_keys ORDER BY created_at ASC")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], Self::row_to_api_key)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn revoke_api_key(&self, id: &str, at: i64) -> Result<()> {
        let mut conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let tx = conn.transaction().map_err(db_err)?;
        tx.execute(
            "UPDATE api_keys SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL",
            params![at, id],
        )
        .map_err(db_err)?;
        tx.execute(
            "UPDATE oauth_grants SET revoked_at = ?1 WHERE key_id = ?2 AND revoked_at IS NULL",
            params![at, id],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn put_idempotency_key(&self, rec: &IdempotencyRecord) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO idempotency_keys (key_id, idem_key, request_hash, job_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![rec.key_id, rec.idem_key, rec.request_hash, rec.job_id, rec.created_at],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(err, _)
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                FlowDockError::conflict("Idempotency key already exists")
            }
            other => db_err(other),
        })?;
        Ok(())
    }

    pub fn get_idempotency_key(&self, key_id: &str, idem_key: &str) -> Result<Option<IdempotencyRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.query_row(
            "SELECT * FROM idempotency_keys WHERE key_id = ?1 AND idem_key = ?2",
            params![key_id, idem_key],
            |row| {
                Ok(IdempotencyRecord {
                    key_id: row.get("key_id")?,
                    idem_key: row.get("idem_key")?,
                    request_hash: row.get("request_hash")?,
                    job_id: row.get("job_id")?,
                    created_at: row.get("created_at")?,
                })
            },
        )
        .optional()
        .map_err(db_err)
    }

    /// Atomically reserves `(key_id, idem_key)` if unused, returning `Ok(None)` when newly inserted
    /// or `Ok(Some(existing))` if an entry already exists.
    pub fn reserve_idempotency_key(&self, rec: &IdempotencyRecord) -> Result<Option<IdempotencyRecord>> {
        let mut conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let tx = conn.transaction().map_err(db_err)?;
        let existing = tx
            .query_row(
                "SELECT * FROM idempotency_keys WHERE key_id = ?1 AND idem_key = ?2",
                params![rec.key_id, rec.idem_key],
                |row| {
                    Ok(IdempotencyRecord {
                        key_id: row.get("key_id")?,
                        idem_key: row.get("idem_key")?,
                        request_hash: row.get("request_hash")?,
                        job_id: row.get("job_id")?,
                        created_at: row.get("created_at")?,
                    })
                },
            )
            .optional()
            .map_err(db_err)?;
        if let Some(found) = existing {
            return Ok(Some(found));
        }
        tx.execute(
            "INSERT INTO idempotency_keys (key_id, idem_key, request_hash, job_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![rec.key_id, rec.idem_key, rec.request_hash, rec.job_id, rec.created_at],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(None)
    }

    pub fn delete_idempotency_key(&self, key_id: &str, idem_key: &str) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "DELETE FROM idempotency_keys WHERE key_id = ?1 AND idem_key = ?2",
            params![key_id, idem_key],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn owner_committed_today(&self, owner: &str, day_start_ms: i64) -> Result<i64> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let total: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(
                    COALESCE(
                        charged,
                        CASE
                            WHEN status = 'done' THEN COALESCE(price, estimate)
                            WHEN status IN ('queued', 'running') THEN estimate
                            ELSE 0
                        END
                    )
                ), 0) FROM jobs WHERE owner = ?1 AND created_at >= ?2",
                params![owner, day_start_ms],
                |row| row.get(0),
            )
            .map_err(db_err)?;
        Ok(total)
    }

    pub fn touch_api_key(&self, key_id: &str, now_ms: i64) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE api_keys SET last_used_at = ?1 WHERE id = ?2",
            params![now_ms, key_id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    // ───────────────────────── OAuth & Audit ─────────────────────────

    pub fn count_oauth_clients(&self) -> Result<usize> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM oauth_clients", [], |row| row.get(0))
            .map_err(db_err)?;
        Ok(count.max(0) as usize)
    }

    pub fn add_oauth_client(&self, c: &OAuthClientRecord) -> Result<()> {
        let uris_json = serde_json::to_string(&c.redirect_uris).map_err(serde_err)?;
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO oauth_clients (id, name, redirect_uris_json, created_at, granted_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![c.id, c.name, uris_json, c.created_at, c.granted_at],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn get_oauth_client(&self, id: &str) -> Result<Option<OAuthClientRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.query_row(
            "SELECT * FROM oauth_clients WHERE id = ?1",
            params![id],
            |row| {
                let uris_json: String = row.get("redirect_uris_json")?;
                let redirect_uris: Vec<String> = serde_json::from_str(&uris_json).unwrap_or_default();
                Ok(OAuthClientRecord {
                    id: row.get("id")?,
                    name: row.get("name")?,
                    redirect_uris,
                    created_at: row.get("created_at")?,
                    granted_at: row.get("granted_at")?,
                })
            },
        )
        .optional()
        .map_err(db_err)
    }

    fn row_to_oauth_grant(row: &rusqlite::Row<'_>) -> rusqlite::Result<OAuthGrantRecord> {
        let scopes_json: String = row.get("scopes_json")?;
        let scopes: Vec<ApiScope> = serde_json::from_str(&scopes_json).unwrap_or_default();
        Ok(OAuthGrantRecord {
            id: row.get("id")?,
            client_id: row.get("client_id")?,
            key_id: row.get("key_id")?,
            scopes,
            redirect_uri: row.get("redirect_uri")?,
            access_sha256: row.get("access_sha256")?,
            access_expires: row.get("access_expires")?,
            refresh_sha256: row.get("refresh_sha256")?,
            refresh_expires: row.get("refresh_expires")?,
            prev_refresh_sha256: row.get("prev_refresh_sha256")?,
            prev_refresh_until: row.get("prev_refresh_until")?,
            created_at: row.get("created_at")?,
            last_used_at: row.get("last_used_at")?,
            revoked_at: row.get("revoked_at")?,
        })
    }

    pub fn add_oauth_grant(&self, g: &OAuthGrantRecord) -> Result<()> {
        let scopes_json = serde_json::to_string(&g.scopes).map_err(serde_err)?;
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO oauth_grants (
                id, client_id, key_id, scopes_json, redirect_uri,
                access_sha256, access_expires, refresh_sha256, refresh_expires,
                prev_refresh_sha256, prev_refresh_until, created_at, last_used_at, revoked_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                g.id,
                g.client_id,
                g.key_id,
                scopes_json,
                g.redirect_uri,
                g.access_sha256,
                g.access_expires,
                g.refresh_sha256,
                g.refresh_expires,
                g.prev_refresh_sha256,
                g.prev_refresh_until,
                g.created_at,
                g.last_used_at,
                g.revoked_at,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn grant_by_access(&self, access_sha256: &str) -> Result<Option<OAuthGrantRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.query_row(
            "SELECT * FROM oauth_grants WHERE access_sha256 = ?1",
            params![access_sha256],
            Self::row_to_oauth_grant,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn grant_by_refresh(&self, refresh_sha256: &str) -> Result<Option<OAuthGrantRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.query_row(
            "SELECT * FROM oauth_grants WHERE refresh_sha256 = ?1 OR prev_refresh_sha256 = ?1",
            params![refresh_sha256],
            Self::row_to_oauth_grant,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn rotate_oauth_grant(
        &self,
        grant_id: &str,
        new_access_hash: &str,
        new_access_expires: i64,
        new_refresh_hash: &str,
        new_refresh_expires: i64,
        prev_refresh_hash: Option<&str>,
        now_ms: i64,
    ) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE oauth_grants
             SET access_sha256 = ?1,
                 access_expires = ?2,
                 refresh_sha256 = ?3,
                 refresh_expires = ?4,
                 prev_refresh_sha256 = ?5,
                 prev_refresh_until = CASE WHEN ?5 IS NULL THEN NULL ELSE ?6 + 60000 END,
                 last_used_at = ?6
             WHERE id = ?7",
            params![
                new_access_hash,
                new_access_expires,
                new_refresh_hash,
                new_refresh_expires,
                prev_refresh_hash,
                now_ms,
                grant_id,
            ],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn revoke_oauth_grant(&self, grant_id: &str, now_ms: i64) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE oauth_grants SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL",
            params![now_ms, grant_id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn touch_oauth_grant(&self, grant_id: &str, now_ms: i64) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "UPDATE oauth_grants SET last_used_at = ?1 WHERE id = ?2",
            params![now_ms, grant_id],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn list_oauth_grants(&self, now: i64) -> Result<Vec<OAuthGrantRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let mut stmt = conn
            .prepare(
                "SELECT * FROM oauth_grants WHERE revoked_at IS NULL AND refresh_expires > ?1 ORDER BY created_at DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![now], Self::row_to_oauth_grant)
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn add_audit(&self, a: &ApiAuditRecord) -> Result<()> {
        let mut conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let tx = conn.transaction().map_err(db_err)?;
        tx.execute(
            "INSERT INTO api_audit (ts, key_id, transport, method, route, status, ms, remote, ip)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                a.ts,
                a.key_id,
                a.transport,
                a.method,
                a.route,
                a.status as i64,
                a.ms as i64,
                if a.remote { 1 } else { 0 },
                a.ip,
            ],
        )
        .map_err(db_err)?;
        tx.execute(
            "DELETE FROM api_audit WHERE ts < ?1",
            params![a.ts - API_AUDIT_KEEP_MS],
        )
        .map_err(db_err)?;
        tx.execute(
            "DELETE FROM api_audit WHERE id <= (SELECT id FROM api_audit ORDER BY id DESC LIMIT 1 OFFSET ?1)",
            params![API_AUDIT_MAX_ROWS],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn list_audit(&self, limit: usize, now: i64) -> Result<Vec<ApiAuditRecord>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let mut stmt = conn
            .prepare("SELECT * FROM api_audit WHERE ts >= ?1 ORDER BY id DESC LIMIT ?2")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![now - API_AUDIT_KEEP_MS, limit as i64], |row| {
                Ok(ApiAuditRecord {
                    ts: row.get("ts")?,
                    key_id: row.get("key_id")?,
                    transport: row.get("transport")?,
                    method: row.get("method")?,
                    route: row.get("route")?,
                    status: row.get::<_, i64>("status")? as u16,
                    ms: row.get::<_, i64>("ms")? as u64,
                    remote: row.get::<_, i64>("remote")? != 0,
                    ip: row.get("ip")?,
                })
            })
            .map_err(db_err)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    // ───────────────────────── Settings & kv_meta & Secrets ─────────────────────────

    pub fn get_settings(&self) -> Result<Settings> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'app'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?;
        Ok(raw
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_default())
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        let json = serde_json::to_string(s).map_err(serde_err)?;
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('app', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.query_row(
            "SELECT value FROM kv_meta WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
        .map_err(db_err)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO kv_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn put_secret(&self, name: &str, plain: &str, at: i64) -> Result<()> {
        let blob = self.vault.encrypt(plain)?;
        let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
        conn.execute(
            "INSERT INTO secrets (name, blob, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET blob = excluded.blob, updated_at = excluded.updated_at",
            params![name, blob, at],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn get_secret(&self, name: &str) -> Result<Option<String>> {
        let blob: Option<Vec<u8>> = {
            let conn = self.conn.lock().map_err(|_| FlowDockError::internal("Store lock poisoned"))?;
            conn.query_row(
                "SELECT blob FROM secrets WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?
        };
        match blob {
            Some(b) => Ok(Some(self.vault.decrypt(&b)?)),
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{MemoryVault, UnavailableVault};
    use flowdock_domain::{ErrorCode, FlowOutputRef, JobMode, ProxyScheme, parse_proxy_line};

    fn sample_spec() -> JobSpec {
        JobSpec {
            mode: JobMode::Image,
            prompt: "a serene mountain".into(),
            model: "nano-banana-2.1".into(),
            aspect: "16:9".into(),
            count: 1,
            resolution: None,
            duration_sec: None,
            start_image: None,
            end_image: None,
            ref_images: None,
            characters: None,
            source: None,
            upscale_to: None,
            edit_video: None,
            thinking_level: None,
            image_upscale_to: None,
            transparent_bg: None,
            segment_edit: None,
        }
    }

    #[test]
    fn profile_proxy_secret_encrypts_and_fails_closed_when_vault_unavailable() {
        let mem = Arc::new(MemoryVault::new());
        let store = Store::open_in_memory(mem).unwrap();
        let proxy = parse_proxy_line("socks5://alice:s3cr3t@1.2.3.4:1080").unwrap();
        let created = store
            .insert_profile(
                &NewProfile {
                    id: "p1".into(),
                    name: "Alpha".into(),
                    avatar: 0,
                    note: "test".into(),
                    proxy: Some(proxy),
                    network: None,
                },
                1000,
            )
            .unwrap();
        assert!(created.proxy.as_ref().unwrap().has_password);

        let decrypted = store.profile_proxy_secret("p1").unwrap().unwrap();
        assert_eq!(decrypted.password.as_deref(), Some("s3cr3t"));
        assert_eq!(decrypted.scheme, ProxyScheme::Socks5);

        // Unavailable vault must fail closed before writing anything.
        let bad_store = Store::open_in_memory(Arc::new(UnavailableVault::default())).unwrap();
        let err = bad_store
            .insert_profile(
                &NewProfile {
                    id: "p2".into(),
                    name: "Beta".into(),
                    avatar: 1,
                    note: "".into(),
                    proxy: Some(parse_proxy_line("http://u:pw@1.2.3.4:8080").unwrap()),
                    network: None,
                },
                1000,
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Vault);
        assert!(bad_store.get_profile("p2").unwrap().is_none());
    }

    #[test]
    fn crash_recovery_preserves_flow_refs_and_submitted_state() {
        let store = Store::open_in_memory(Arc::new(MemoryVault::new())).unwrap();
        store
            .insert_profile(
                &NewProfile {
                    id: "p1".into(),
                    name: "Main".into(),
                    avatar: 0,
                    note: "".into(),
                    proxy: None,
                    network: None,
                },
                100,
            )
            .unwrap();

        let jobs = vec![
            NewJob {
                id: "j_submitted".into(),
                batch_id: "b1".into(),
                profile_id: Some("p1".into()),
                pool: vec!["p1".into()],
                pinned: false,
                spec: sample_spec(),
                estimate: 0,
                owner: "ui".into(),
                turn_id: None,
                idempotency_key: None,
                request_hash: None,
                parent_output_id: None,
                origin: Some(JobOrigin::Studio),
                owner_label: None,
                character_ids: None,
            },
            NewJob {
                id: "j_pre_submit".into(),
                batch_id: "b1".into(),
                profile_id: Some("p1".into()),
                pool: vec!["p1".into()],
                pinned: false,
                spec: sample_spec(),
                estimate: 0,
                owner: "ui".into(),
                turn_id: None,
                idempotency_key: None,
                request_hash: None,
                parent_output_id: None,
                origin: Some(JobOrigin::Studio),
                owner_label: None,
                character_ids: None,
            },
        ];
        store.insert_jobs(&jobs, 1000).unwrap();

        let refs = FlowRefs {
            project_id: "proj-1".into(),
            outputs: vec![FlowOutputRef {
                media_id: "media-99".into(),
                item_id: Some("item-99".into()),
            }],
            scene_id: None,
        };
        store
            .update_job(
                "j_submitted",
                &JobPatch {
                    status: Some(JobStatus::Running),
                    stage: Some(Some(JobStage::Generating)),
                    submitted_at: Some(Some(1050)),
                    flow_refs: Some(Some(refs.clone())),
                    submit_uncertain: Some(false),
                    updated_at: 1050,
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .update_job(
                "j_pre_submit",
                &JobPatch {
                    status: Some(JobStatus::Running),
                    stage: Some(Some(JobStage::Prompt)),
                    updated_at: 1050,
                    ..Default::default()
                },
            )
            .unwrap();

        let recovered = store.recover_crashed_jobs(2000).unwrap();
        assert_eq!(recovered.len(), 2);

        let r_sub = store.get_job("j_submitted").unwrap().unwrap();
        assert_eq!(r_sub.job.status, JobStatus::Queued);
        assert_eq!(r_sub.job.submitted_at, Some(1050));
        assert_eq!(r_sub.flow_refs, Some(refs));
        assert!(r_sub.job.resumable);
        assert_eq!(r_sub.job.profile_id.as_deref(), Some("p1"));

        let r_pre = store.get_job("j_pre_submit").unwrap().unwrap();
        assert_eq!(r_pre.job.status, JobStatus::Queued);
        assert_eq!(r_pre.job.submitted_at, None);
        assert!(!r_pre.job.resumable);
        assert_eq!(r_pre.job.profile_id, None);
    }

    #[test]
    fn jobs_pagination_outputs_characters_assets_api_keys_and_meta() {
        let store = Store::open_in_memory(Arc::new(MemoryVault::new())).unwrap();
        let new_jobs: Vec<NewJob> = (0..5)
            .map(|i| NewJob {
                id: format!("j{i}"),
                batch_id: "b1".into(),
                profile_id: None,
                pool: vec![],
                pinned: false,
                spec: sample_spec(),
                estimate: 0,
                owner: "key-1".into(),
                turn_id: None,
                idempotency_key: None,
                request_hash: None,
                parent_output_id: None,
                origin: Some(JobOrigin::Api),
                owner_label: None,
                character_ids: None,
            })
            .collect();
        for (i, j) in new_jobs.iter().enumerate() {
            store.insert_jobs(std::slice::from_ref(j), 1000 + i as i64 * 10).unwrap();
        }

        let page1 = store.load_jobs(2, None).unwrap();
        assert_eq!(page1.jobs.len(), 2);
        assert_eq!(page1.jobs[0].id, "j4");
        assert_eq!(page1.jobs[1].id, "j3");
        assert_eq!(page1.count_more, 3);

        let page2 = store.load_jobs(2, Some(page1.jobs[1].created_at)).unwrap();
        assert_eq!(page2.jobs.len(), 2);
        assert_eq!(page2.jobs[0].id, "j2");
        assert_eq!(page2.count_more, 1);

        // Outputs
        store
            .insert_output(&OutputRecord {
                id: "out1".into(),
                job_id: "j4".into(),
                index: 0,
                kind: FlowKind::Video,
                name: "clip.mp4".into(),
                local_path: "/tmp/clip.mp4".into(),
                bytes: 1024,
                sha256: "abc".into(),
                mime: "video/mp4".into(),
                media_id: "m1".into(),
                created_at: 2000,
                project_id: Some("proj1".into()),
                width: Some(1280),
                height: Some(720),
                duration_ms: Some(4000),
                variant: OutputVariant::Original,
                favorite: false,
                deleted_at: None,
                logo_state: Some(LogoState::Removed),
                logo_note: Some("cleaned".into()),
                has_original: true,
                original_path: Some("/tmp/orig.mp4".into()),
                in_flow: true,
                follow_ups: None,
                has_alpha: false,
            })
            .unwrap();
        store.set_output_favorite("out1", true).unwrap();
        let outs = store.list_outputs(10, None, Some(FlowKind::Video), true).unwrap();
        assert_eq!(outs.len(), 1);
        assert!(outs[0].has_original);
        assert_eq!(outs[0].logo_state, Some(LogoState::Removed));

        // Characters & Bindings
        store
            .insert_profile(
                &NewProfile {
                    id: "p1".into(),
                    name: "P1".into(),
                    avatar: 0,
                    note: "".into(),
                    proxy: None,
                    network: None,
                },
                1000,
            )
            .unwrap();
        let ch = Character {
            id: "c1".into(),
            name: "Alice".into(),
            personality: "Kind".into(),
            portrait_token: "tok1".into(),
            portrait_path: None,
            body_token: None,
            voice: VoiceChoice::Auto,
            content_hash: "h1".into(),
            created_at: 1000,
            updated_at: 1000,
        };
        store.save_character(&ch).unwrap();
        store
            .put_character_binding(
                &CharacterBinding {
                    character_id: "c1".into(),
                    profile_id: "p1".into(),
                    state: BindingState::Ready,
                    content_hash: "h1".into(),
                    flow_character_id: Some("fc1".into()),
                    flow_voice_id: None,
                    error: None,
                },
                "proj1",
                1100,
            )
            .unwrap();
        let mut ch2 = ch.clone();
        ch2.content_hash = "h2".into();
        ch2.updated_at = 1200;
        store.save_character(&ch2).unwrap();
        let bindings = store.list_character_bindings(Some("c1"), None).unwrap();
        assert_eq!(bindings[0].state, BindingState::Stale);

        // Assets & Owners
        store
            .upsert_asset(&AssetRecord {
                token: "tok1".into(),
                name: "face.png".into(),
                local_path: "/tmp/face.png".into(),
                bytes: 512,
                kind: FlowKind::Image,
                mime: Some("image/png".into()),
                duration_ms: None,
                rights_confirmed_at: None,
                source: "api".into(),
                created_at: 1000,
            })
            .unwrap();
        store.add_asset_owner("tok1", "key-1", 1000).unwrap();
        assert!(store.asset_owned_by("tok1", "key-1").unwrap());
        assert!(store.confirm_asset_rights("tok1", 1050).unwrap());

        // API Keys & Idempotency
        let hash = sha256_hex("fsk_secret_123");
        store
            .add_api_key(&ApiKeyRecord {
                id: "key-1".into(),
                name: "Test".into(),
                prefix: "fsk_secr".into(),
                sha256: hash.clone(),
                scopes: vec![ApiScope::Read, ApiScope::Generate],
                daily_cap: 100,
                created_at: 1000,
                last_used_at: None,
                revoked_at: None,
                remote: false,
            })
            .unwrap();
        assert!(store.api_key_by_hash(&hash).unwrap().is_some());
        store
            .put_idempotency_key(&IdempotencyRecord {
                key_id: "key-1".into(),
                idem_key: "req-1".into(),
                request_hash: "rh1".into(),
                job_id: "j4".into(),
                created_at: 1000,
            })
            .unwrap();
        assert_eq!(
            store.get_idempotency_key("key-1", "req-1").unwrap().unwrap().job_id,
            "j4"
        );
        let dup = store
            .put_idempotency_key(&IdempotencyRecord {
                key_id: "key-1".into(),
                idem_key: "req-1".into(),
                request_hash: "rh1".into(),
                job_id: "j4".into(),
                created_at: 1001,
            })
            .unwrap_err();
        assert_eq!(dup.code, ErrorCode::Conflict);

        // Settings & kv_meta
        let mut settings = store.get_settings().unwrap();
        settings.max_running = 8;
        store.save_settings(&settings).unwrap();
        assert_eq!(store.get_settings().unwrap().max_running, 8);

        store.set_meta("last_check", "ok").unwrap();
        assert_eq!(store.get_meta("last_check").unwrap().as_deref(), Some("ok"));
    }

    #[test]
    fn persists_has_alpha_and_output_segments() {
        let store = Store::open_in_memory(Arc::new(MemoryVault::new())).unwrap();
        store
            .insert_jobs(
                &[NewJob {
                    id: "j-seg".into(),
                    batch_id: "b-seg".into(),
                    profile_id: None,
                    pool: vec![],
                    pinned: false,
                    spec: sample_spec(),
                    estimate: 0,
                    owner: "ui".into(),
                    turn_id: None,
                    idempotency_key: None,
                    request_hash: None,
                    parent_output_id: None,
                    origin: Some(JobOrigin::Studio),
                    owner_label: None,
                    character_ids: None,
                }],
                1000,
            )
            .unwrap();
        store
            .insert_output(&OutputRecord {
                id: "out-alpha".into(),
                job_id: "j-seg".into(),
                index: 0,
                kind: FlowKind::Image,
                name: "subject-alpha.png".into(),
                local_path: "/tmp/subject-alpha.png".into(),
                bytes: 2048,
                sha256: "deadbeef".into(),
                mime: "image/png".into(),
                media_id: "m-alpha".into(),
                created_at: 2000,
                project_id: Some("p-alpha".into()),
                width: Some(1024),
                height: Some(1024),
                duration_ms: None,
                variant: OutputVariant::Transparent,
                favorite: false,
                deleted_at: None,
                logo_state: None,
                logo_note: None,
                has_original: false,
                original_path: None,
                in_flow: true,
                follow_ups: None,
                has_alpha: true,
            })
            .unwrap();
        let segs = vec![
            flowdock_domain::ImageSegmentBox {
                id: "seg-0".into(),
                label: "Cabin".into(),
                x_pm: 320,
                y_pm: 450,
                w_pm: 260,
                h_pm: 310,
            },
            flowdock_domain::ImageSegmentBox {
                id: "seg-1".into(),
                label: "Sky".into(),
                x_pm: 0,
                y_pm: 0,
                w_pm: 1000,
                h_pm: 420,
            },
        ];
        store.set_output_segments("out-alpha", &segs, 2100).unwrap();
        let got = store.get_output_segments("out-alpha").unwrap().unwrap();
        assert_eq!(got, segs);
        let all = store.list_all_output_segments().unwrap();
        assert_eq!(all.get("out-alpha"), Some(&segs));

        let outs = store.list_outputs(10, None, Some(FlowKind::Image), false).unwrap();
        let found = outs.iter().find(|o| o.id == "out-alpha").unwrap();
        assert!(found.has_alpha);
        assert_eq!(found.variant, OutputVariant::Transparent);
    }
}
