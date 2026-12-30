use crate::problem::ApiProblem;
use async_trait::async_trait;
use flowdock_domain::{ApiScope, JobMode, VoiceChoice};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    Rest,
    Mcp,
}

#[derive(Debug, Clone)]
pub struct Caller {
    pub key_id: String,
    pub owner: String,
    pub name: String,
    pub scopes: Vec<ApiScope>,
    pub daily_cap: i64,
    pub transport: TransportKind,
    pub remote: bool,
    pub grant_id: Option<String>,
}

impl Caller {
    pub fn has_scope(&self, scope: ApiScope) -> bool {
        self.scopes.contains(&scope)
    }

    pub fn require_scope(&self, scope: ApiScope) -> Result<(), ApiProblem> {
        if self.has_scope(scope) {
            Ok(())
        } else {
            Err(ApiProblem::forbidden(
                "forbidden",
                "API key lacks required scope",
                format!("This operation requires the '{scope:?}' scope."),
            ))
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthClientRecord {
    pub id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthGrantRecord {
    pub id: String,
    pub client_id: String,
    pub key_id: String,
    pub redirect_uri: String,
    pub scopes: Vec<ApiScope>,
    pub access_hash: String,
    pub access_expires: i64,
    pub refresh_hash: String,
    pub prev_refresh_hash: Option<String>,
    pub refresh_expires: i64,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct CreatedResult<T> {
    pub value: T,
    pub created: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitResultKind {
    Final,
    Changed,
    Timeout,
}

impl WaitResultKind {
    pub fn as_str(self) -> &'static str {
        match self {
            WaitResultKind::Final => "final",
            WaitResultKind::Changed => "changed",
            WaitResultKind::Timeout => "timeout",
        }
    }
}

#[derive(Debug, Clone)]
pub struct WaitJobResult {
    pub job: Value,
    pub result: WaitResultKind,
}

#[derive(Debug, Clone)]
pub struct OutputFileInfo {
    pub path: PathBuf,
    pub mime: String,
    pub bytes: u64,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowUpAction {
    Extend,
    Edit,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterCreateInput {
    pub name: String,
    pub personality: String,
    pub portrait: Option<String>,
    pub body: Option<String>,
    pub voice: VoiceChoice,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterUpdateInput {
    pub name: Option<String>,
    pub personality: Option<String>,
    pub portrait: Option<String>,
    pub body: Option<String>,
    pub voice: Option<VoiceChoice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobCreateInput {
    pub mode: JobMode,
    pub prompt: String,
    pub model: String,
    pub aspect: String,
    #[serde(default = "default_count")]
    pub count: u8,
    pub resolution: Option<String>,
    pub duration_sec: Option<u8>,
    pub start_image: Option<String>,
    pub end_image: Option<String>,
    pub ref_images: Option<Vec<String>>,
    pub characters: Option<Vec<String>>,
    pub edit_video: Option<String>,
}

fn default_count() -> u8 {
    1
}

#[derive(Debug, Clone)]
pub struct AuditEntry {
    pub ts: i64,
    pub key_id: Option<String>,
    pub transport: &'static str,
    pub method: String,
    pub route: String,
    pub status: u16,
    pub ms: u64,
    pub remote: bool,
}

#[async_trait]
pub trait ApiOps: Send + Sync + 'static {
    async fn status(&self) -> Result<Value, ApiProblem>;
    async fn models(&self) -> Result<Value, ApiProblem>;
    async fn voices(&self) -> Result<Value, ApiProblem>;
    async fn characters(&self) -> Result<Value, ApiProblem>;
    async fn create_character(
        &self,
        caller: &Caller,
        input: CharacterCreateInput,
    ) -> Result<Value, ApiProblem>;
    async fn update_character(
        &self,
        caller: &Caller,
        id: &str,
        input: CharacterUpdateInput,
    ) -> Result<Value, ApiProblem>;
    async fn upload_image(
        &self,
        caller: &Caller,
        name: &str,
        data: Vec<u8>,
    ) -> Result<Value, ApiProblem>;
    async fn upload_video(
        &self,
        caller: &Caller,
        name: &str,
        staged_path: &Path,
    ) -> Result<Value, ApiProblem>;
    async fn create_job(
        &self,
        caller: &Caller,
        input: JobCreateInput,
        idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem>;
    async fn get_job(&self, caller: &Caller, id: &str) -> Result<Value, ApiProblem>;
    async fn wait_job(
        &self,
        caller: &Caller,
        id: &str,
        timeout_sec: u64,
    ) -> Result<WaitJobResult, ApiProblem>;
    async fn list_jobs(
        &self,
        caller: &Caller,
        limit: Option<usize>,
        cursor: Option<&str>,
    ) -> Result<Value, ApiProblem>;
    async fn cancel_job(&self, caller: &Caller, id: &str) -> Result<Value, ApiProblem>;
    async fn follow_up(
        &self,
        caller: &Caller,
        output_id: &str,
        action: FollowUpAction,
        prompt: &str,
        idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem>;
    async fn upscale(
        &self,
        caller: &Caller,
        output_id: &str,
        idempotency_key: &str,
    ) -> Result<CreatedResult<Value>, ApiProblem>;
    async fn output_file(
        &self,
        caller: &Caller,
        output_id: &str,
    ) -> Result<OutputFileInfo, ApiProblem>;
    fn agent_guide(&self, remote_url: Option<&str>) -> String;

    // Key & OAuth grant lookup hooks
    async fn lookup_key_by_hash(&self, sha256_hex: &str) -> Result<Option<ApiKeyRecord>, ApiProblem>;
    async fn lookup_key_by_id(&self, key_id: &str) -> Result<Option<ApiKeyRecord>, ApiProblem>;
    async fn touch_key(&self, _key_id: &str, _now_ms: i64) {}

    async fn lookup_oauth_client(
        &self,
        client_id: &str,
    ) -> Result<Option<OAuthClientRecord>, ApiProblem>;
    async fn register_oauth_client(&self, client: OAuthClientRecord) -> Result<(), ApiProblem>;
    async fn lookup_oauth_grant_by_access_hash(
        &self,
        access_sha256: &str,
    ) -> Result<Option<OAuthGrantRecord>, ApiProblem>;
    async fn lookup_oauth_grant_by_refresh_hash(
        &self,
        refresh_sha256: &str,
    ) -> Result<Option<OAuthGrantRecord>, ApiProblem>;
    async fn create_oauth_grant(&self, grant: OAuthGrantRecord) -> Result<(), ApiProblem>;
    async fn rotate_oauth_grant(
        &self,
        grant_id: &str,
        new_access_hash: &str,
        new_access_expires: i64,
        new_refresh_hash: &str,
        new_refresh_expires: i64,
        prev_refresh_hash: Option<&str>,
        now_ms: i64,
    ) -> Result<(), ApiProblem>;
    async fn revoke_oauth_grant(&self, grant_id: &str, now_ms: i64) -> Result<(), ApiProblem>;
    async fn touch_oauth_grant(&self, _grant_id: &str, _now_ms: i64) {}

    // Directories & audit
    fn private_dirs(&self) -> Vec<PathBuf>;
    fn upload_dir(&self) -> PathBuf;
    async fn record_audit(&self, _entry: AuditEntry) {}
}
