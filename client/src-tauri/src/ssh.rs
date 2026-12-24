//! 桌面端 Tauri SSH 命令桥接与持久化主机库（基于共享 `airhand-ssh` 纯 Rust 核心，支持随账号 / WebDAV 跨端同步）。

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use airhand_ssh::{SftpReq, SftpResp, SshConnectConfig, SshManager};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use tauri::Emitter;
use tokio::sync::mpsc;
use tracing::warn;

pub const MAX_SSH_HOSTS: usize = 100;

fn default_ssh_port() -> u16 {
    22
}

fn default_ssh_user() -> String {
    "root".to_string()
}

fn default_auth_type() -> String {
    "password".to_string()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoredSshJump {
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    #[serde(default = "default_ssh_user")]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub private_key: String,
    #[serde(default)]
    pub passphrase: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoredSshHost {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    #[serde(default = "default_ssh_user")]
    pub username: String,
    #[serde(default = "default_auth_type")]
    pub auth_type: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub private_key: String,
    #[serde(default)]
    pub passphrase: String,
    #[serde(default)]
    pub jump: Option<StoredSshJump>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub last_used: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl StoredSshHost {
    pub fn effective_ts(&self) -> i64 {
        self.updated_at.max(self.last_used)
    }

    pub fn endpoint_key(&self) -> String {
        format!(
            "{}@{}:{}",
            self.username.trim().to_ascii_lowercase(),
            self.host.trim().to_ascii_lowercase(),
            self.port
        )
    }

    pub(crate) fn credentials(&self) -> SshCredentials {
        SshCredentials {
            password: self.password.clone(),
            private_key: self.private_key.clone(),
            passphrase: self.passphrase.clone(),
            jump: self.jump.clone(),
        }
    }

    pub(crate) fn apply_credentials(&mut self, credentials: SshCredentials) {
        self.password = credentials.password;
        self.private_key = credentials.private_key;
        self.passphrase = credentials.passphrase;
        if let (Some(metadata), Some(secrets)) = (&mut self.jump, credentials.jump)
            && same_jump_endpoint(metadata, &secrets)
        {
            metadata.password = secrets.password;
            metadata.private_key = secrets.private_key;
            metadata.passphrase = secrets.passphrase;
        }
    }

    pub(crate) fn clear_credentials(&mut self) {
        self.password.clear();
        self.private_key.clear();
        self.passphrase.clear();
        if let Some(jump) = &mut self.jump {
            jump.password.clear();
            jump.private_key.clear();
            jump.passphrase.clear();
        }
    }

    pub(crate) fn has_credentials(&self) -> bool {
        !self.password.is_empty()
            || !self.private_key.is_empty()
            || !self.passphrase.is_empty()
            || self.jump.as_ref().is_some_and(|jump| {
                !jump.password.is_empty()
                    || !jump.private_key.is_empty()
                    || !jump.passphrase.is_empty()
            })
    }

    fn credential_key(&self) -> String {
        use sha2::{Digest, Sha256};
        let endpoint = self.endpoint_key();
        let digest = Sha256::digest(endpoint.as_bytes());
        let endpoint_hash = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        format!("{}-{endpoint_hash}", self.id)
    }
}

fn same_jump_endpoint(left: &StoredSshJump, right: &StoredSshJump) -> bool {
    left.host.trim().eq_ignore_ascii_case(right.host.trim())
        && left.port == right.port
        && left
            .username
            .trim()
            .eq_ignore_ascii_case(right.username.trim())
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SshCredentials {
    #[serde(default)]
    password: String,
    #[serde(default)]
    private_key: String,
    #[serde(default)]
    passphrase: String,
    #[serde(default)]
    jump: Option<StoredSshJump>,
}

impl SshCredentials {
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "linux"))]
    fn is_empty(&self) -> bool {
        self.password.is_empty()
            && self.private_key.is_empty()
            && self.passphrase.is_empty()
            && self.jump.as_ref().is_none_or(|jump| {
                jump.password.is_empty()
                    && jump.private_key.is_empty()
                    && jump.passphrase.is_empty()
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SshHostsFile {
    #[serde(default)]
    pub hosts: Vec<StoredSshHost>,
    #[serde(default)]
    pub deleted: BTreeMap<String, i64>,
}

static HOSTS_IO_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static SESSION_SCOPES: LazyLock<Mutex<HashMap<u64, Option<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn active_account_scope() -> Option<String> {
    if !crate::config::auth_required() {
        return None;
    }
    crate::account::load_session().map(|session| session.user_id)
}

fn require_account_scope(expected_user_id: Option<&str>) -> Result<Option<String>, String> {
    if !crate::config::auth_required() {
        return if expected_user_id.is_none() {
            Ok(None)
        } else {
            Err("AUTH:account_changed".into())
        };
    }
    if !crate::account::is_authenticated_local() {
        return Err("AUTH:unauthorized".into());
    }
    let current = active_account_scope().ok_or_else(|| "AUTH:unauthorized".to_string())?;
    if expected_user_id != Some(current.as_str()) {
        return Err("AUTH:account_changed".into());
    }
    Ok(Some(current))
}

fn require_ssh_session_scope(sid: u64, expected_user_id: Option<&str>) -> Result<(), String> {
    let expected = require_account_scope(expected_user_id)?;
    let owner = SESSION_SCOPES
        .lock()
        .map_err(|_| "SSH session state unavailable".to_string())?
        .get(&sid)
        .cloned()
        .ok_or_else(|| "SSH session is closed".to_string())?;
    if owner != expected {
        return Err("AUTH:account_changed".into());
    }
    Ok(())
}

fn account_hash(user_id: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(user_id.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn claim_legacy_ssh_owner_at(marker_path: &std::path::Path, user_id: &str) -> anyhow::Result<bool> {
    let owner = account_hash(user_id);
    if let Ok(existing) = std::fs::read_to_string(marker_path) {
        return Ok(existing.trim() == owner);
    }

    let parent = marker_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("legacy SSH migration marker path is invalid"))?;
    std::fs::create_dir_all(parent)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    match options.open(marker_path) {
        Ok(mut marker) => {
            if let Err(error) = marker
                .write_all(owner.as_bytes())
                .and_then(|_| marker.sync_all())
            {
                let _ = std::fs::remove_file(marker_path);
                return Err(error.into());
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Ok(std::fs::read_to_string(marker_path)?.trim() == owner)
        }
        Err(error) => Err(error.into()),
    }
}

fn hosts_path_for_scope(scope: Option<&str>) -> Option<PathBuf> {
    let dir = dirs::config_dir()?.join("airhand");
    match scope {
        Some(user_id) => Some(
            dir.join("accounts")
                .join(format!("ssh-hosts-{}.json", account_hash(user_id))),
        ),
        None if !crate::config::auth_required() => Some(dir.join("ssh_hosts.json")),
        None => None,
    }
}

fn credential_key_for(host: &StoredSshHost, scope: Option<&str>) -> String {
    let key = host.credential_key();
    match scope {
        Some(user_id) => format!("account-{}-{key}", account_hash(user_id)),
        None => key,
    }
}

pub(crate) fn public_hosts(hosts: &[StoredSshHost]) -> Vec<StoredSshHost> {
    hosts
        .iter()
        .cloned()
        .map(|mut host| {
            host.clear_credentials();
            host
        })
        .collect()
}

fn migrate_legacy_credentials<F>(hosts: &[StoredSshHost], mut save: F) -> bool
where
    F: FnMut(&StoredSshHost) -> anyhow::Result<()>,
{
    let mut legacy_count = 0usize;
    let mut failed_count = 0usize;
    for host in hosts.iter().filter(|host| host.has_credentials()) {
        legacy_count += 1;
        if save(host).is_err() {
            failed_count += 1;
        }
    }
    if failed_count > 0 {
        warn!(
            legacy_count,
            failed_count, "SSH credential migration incomplete; keeping legacy host metadata"
        );
        return false;
    }
    legacy_count > 0
}

fn save_hosts_store_locked_for_scope(
    store: &SshHostsFile,
    scope: Option<&str>,
) -> anyhow::Result<()> {
    let Some(path) = hosts_path_for_scope(scope) else {
        anyhow::bail!("AUTH:unauthorized");
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let normalized = normalize_ssh_hosts(store.hosts.clone());
    for host in normalized.iter().filter(|host| host.has_credentials()) {
        credential_store::save(&credential_key_for(host, scope), &host.credentials())?;
    }

    let clean = SshHostsFile {
        hosts: public_hosts(&normalized),
        deleted: store.deleted.clone(),
    };
    let json = serde_json::to_string_pretty(&clean)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    if std::fs::rename(&tmp, &path).is_err() {
        std::fs::remove_file(&path)?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(())
}

pub fn normalize_ssh_hosts(mut hosts: Vec<StoredSshHost>) -> Vec<StoredSshHost> {
    hosts.retain(|h| !h.id.trim().is_empty() && !h.host.trim().is_empty());
    for h in &mut hosts {
        h.host = h.host.trim().to_string();
        h.username = if h.username.trim().is_empty() {
            "root".to_string()
        } else {
            h.username.trim().to_string()
        };
        if h.port == 0 {
            h.port = 22;
        }
        if h.name.trim().is_empty() {
            h.name = format!("{}@{}", h.username, h.host);
        }
        h.group = h
            .group
            .as_deref()
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(|g| g.chars().take(64).collect());
    }
    hosts.sort_by(|a, b| b.effective_ts().cmp(&a.effective_ts()));
    let mut seen_ids = std::collections::HashSet::new();
    hosts.retain(|h| seen_ids.insert(h.id.clone()));
    hosts.truncate(MAX_SSH_HOSTS);
    hosts
}

fn load_hosts_store_unlocked_for_scope(scope: Option<&str>) -> SshHostsFile {
    let Some(path) = hosts_path_for_scope(scope.as_deref()) else {
        return SshHostsFile::default();
    };
    let scoped_exists = path.exists();
    let legacy_path = if scope.is_some() && !scoped_exists {
        hosts_path_for_scope(None)
    } else {
        None
    };
    let mut migrated_legacy = false;
    let mut store = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<SshHostsFile>(&s).ok());
    if store.is_none()
        && let (Some(user_id), Some(legacy_path)) = (scope.as_deref(), legacy_path)
    {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
            let owner_path = parent.join("legacy-ssh-owner");
            if claim_legacy_ssh_owner_at(&owner_path, user_id).unwrap_or(false) {
                store = std::fs::read_to_string(legacy_path)
                    .ok()
                    .and_then(|text| serde_json::from_str::<SshHostsFile>(&text).ok());
                migrated_legacy = store.is_some();
            }
        }
    }
    let mut store = store.unwrap_or_default();
    store.hosts = normalize_ssh_hosts(store.hosts);
    let migrated_legacy_credentials = migrate_legacy_credentials(&store.hosts, |host| {
        credential_store::save(
            &credential_key_for(host, scope.as_deref()),
            &host.credentials(),
        )
    });
    for host in &mut store.hosts {
        let scoped_key = credential_key_for(host, scope.as_deref());
        let credentials = credential_store::read(&scoped_key)
            .ok()
            .flatten()
            .or_else(|| {
                migrated_legacy
                    .then(|| {
                        credential_store::read(&host.credential_key())
                            .ok()
                            .flatten()
                    })
                    .flatten()
            });
        if let Some(credentials) = credentials {
            host.apply_credentials(credentials);
        }
    }
    if migrated_legacy || migrated_legacy_credentials {
        let _ = save_hosts_store_locked_for_scope(&store, scope.as_deref());
    }
    store
}

pub(crate) fn load_hosts_store_for_scope(scope: Option<&str>) -> SshHostsFile {
    let _g = HOSTS_IO_LOCK.lock().ok();
    load_hosts_store_unlocked_for_scope(scope)
}

pub(crate) fn update_hosts_for_sync(
    scope: Option<&str>,
    merge: impl FnOnce(&SshHostsFile) -> SshHostsFile,
) -> anyhow::Result<()> {
    let _guard = HOSTS_IO_LOCK.lock().map_err(|_| anyhow::anyhow!("SSH host store unavailable"))?;
    let local = load_hosts_store_unlocked_for_scope(scope);
    save_hosts_store_locked_for_scope(&merge(&local), scope)
}

mod credential_store {
    use super::SshCredentials;
    use anyhow::{Context, Result, anyhow};

    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "linux"))]
    const SERVICE: &str = "app.airhand.client.ssh";

    #[cfg(windows)]
    fn credential_path(key: &str) -> Result<std::path::PathBuf> {
        use sha2::{Digest, Sha256};
        let Some(root) = dirs::config_dir() else {
            return Err(anyhow!("user credential directory is unavailable"));
        };
        let digest = Sha256::digest(key.as_bytes());
        let file_name = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        Ok(root
            .join("airhand")
            .join("ssh_credentials")
            .join(format!("{file_name}.bin")))
    }

    #[cfg(windows)]
    pub fn read(key: &str) -> Result<Option<SshCredentials>> {
        let path = credential_path(key)?;
        let Ok(encrypted) = std::fs::read_to_string(path) else {
            return Ok(None);
        };
        let bytes = crate::config::secret::open_bytes(
            &encrypted,
            crate::config::secret::Kind::SshCredentials,
        )?;
        Ok(Some(serde_json::from_slice(&bytes)?))
    }

    #[cfg(windows)]
    pub fn save(key: &str, credentials: &SshCredentials) -> Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
        };
        use windows::core::PCWSTR;

        let path = credential_path(key)?;
        let parent = path
            .parent()
            .ok_or_else(|| anyhow!("credential path has no parent directory"))?;
        std::fs::create_dir_all(parent)?;
        let plaintext = serde_json::to_vec(credentials)?;
        let encrypted = crate::config::secret::seal_bytes(
            &plaintext,
            crate::config::secret::Kind::SshCredentials,
        )?;
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, encrypted)?;
        let from: Vec<u16> = temporary.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .context("secure SSH credential replacement failed")?;
        Ok(())
    }

    #[cfg(windows)]
    pub fn delete(key: &str) -> Result<()> {
        let path = credential_path(key)?;
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub fn read(key: &str) -> Result<Option<SshCredentials>> {
        use security_framework::passwords::get_generic_password;
        const ITEM_NOT_FOUND: i32 = -25300;
        match get_generic_password(SERVICE, key) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub fn save(key: &str, credentials: &SshCredentials) -> Result<()> {
        use security_framework::passwords::{delete_generic_password, set_generic_password};
        if credentials.is_empty() {
            return delete(key);
        }
        set_generic_password(SERVICE, key, &serde_json::to_vec(credentials)?)?;
        Ok(())
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub fn delete(key: &str) -> Result<()> {
        use security_framework::passwords::delete_generic_password;
        const ITEM_NOT_FOUND: i32 = -25300;
        match delete_generic_password(SERVICE, key) {
            Ok(()) => Ok(()),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(target_os = "linux")]
    fn entry(key: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, key).map_err(Into::into)
    }

    #[cfg(target_os = "linux")]
    pub fn read(key: &str) -> Result<Option<SshCredentials>> {
        let entry = entry(key)?;
        match entry.get_password() {
            Ok(value) => Ok(Some(serde_json::from_str(&value)?)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(target_os = "linux")]
    pub fn save(key: &str, credentials: &SshCredentials) -> Result<()> {
        if credentials.is_empty() {
            return delete(key);
        }
        entry(key)?.set_password(&serde_json::to_string(credentials)?)?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub fn delete(key: &str) -> Result<()> {
        match entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(target_os = "android")]
    pub fn read(_key: &str) -> Result<Option<SshCredentials>> {
        Err(anyhow!(
            "Android SSH credentials are managed by the native application"
        ))
    }

    #[cfg(target_os = "android")]
    pub fn save(_key: &str, _credentials: &SshCredentials) -> Result<()> {
        Err(anyhow!(
            "Android SSH credentials are managed by the native application"
        ))
    }

    #[cfg(target_os = "android")]
    pub fn delete(_key: &str) -> Result<()> {
        Ok(())
    }
}

#[tauri::command]
pub fn ssh_list_hosts(expected_user_id: Option<String>) -> Result<Vec<StoredSshHost>, String> {
    let scope = require_account_scope(expected_user_id.as_deref())?;
    let _guard = HOSTS_IO_LOCK
        .lock()
        .map_err(|_| "SSH host store unavailable".to_string())?;
    Ok(load_hosts_store_unlocked_for_scope(scope.as_deref()).hosts)
}

#[tauri::command]
pub fn ssh_save_host(
    mut host: StoredSshHost,
    expected_user_id: Option<String>,
) -> Result<Vec<StoredSshHost>, String> {
    let scope = require_account_scope(expected_user_id.as_deref())?;
    let _guard = HOSTS_IO_LOCK
        .lock()
        .map_err(|_| "SSH host store unavailable".to_string())?;
    let mut store = load_hosts_store_unlocked_for_scope(scope.as_deref());
    let previous = store
        .hosts
        .iter()
        .find(|existing| existing.id == host.id)
        .cloned();
    let now = now_ms();
    if host.id.trim().is_empty() {
        host.id = format!("ssh-{now}");
    }
    host.updated_at = now.max(host.updated_at);
    if host.last_used <= 0 {
        host.last_used = now;
    }
    let credential_key = credential_key_for(&host, scope.as_deref());
    let old_credential_key = previous
        .as_ref()
        .map(|old| credential_key_for(old, scope.as_deref()))
        .filter(|old_key| old_key != &credential_key);
    if host.has_credentials() {
        credential_store::save(&credential_key, &host.credentials())
            .map_err(|error| format!("secure credential store unavailable: {error:#}"))?;
    } else if host.auth_type == "none" {
        credential_store::delete(&credential_key)
            .map_err(|error| format!("secure credential store unavailable: {error:#}"))?;
    }
    if let Some(old_key) = old_credential_key {
        credential_store::delete(&old_key).map_err(|error| {
            format!("previous secure credential could not be removed: {error:#}")
        })?;
    }
    store.deleted.remove(&host.id);
    if let Some(existing) = store.hosts.iter_mut().find(|h| h.id == host.id) {
        *existing = host;
    } else {
        store.hosts.insert(0, host);
    }
    store.hosts = normalize_ssh_hosts(store.hosts);
    save_hosts_store_locked_for_scope(&store, scope.as_deref()).map_err(|e| format!("{e:#}"))?;
    Ok(store.hosts)
}

#[tauri::command]
pub fn ssh_delete_host(
    id: String,
    expected_user_id: Option<String>,
) -> Result<Vec<StoredSshHost>, String> {
    let scope = require_account_scope(expected_user_id.as_deref())?;
    let _guard = HOSTS_IO_LOCK
        .lock()
        .map_err(|_| "SSH host store unavailable".to_string())?;
    let mut store = load_hosts_store_unlocked_for_scope(scope.as_deref());
    let now = now_ms();
    if let Some(host) = store.hosts.iter().find(|host| host.id == id) {
        credential_store::delete(&credential_key_for(host, scope.as_deref()))
            .map_err(|error| format!("secure credential could not be removed: {error:#}"))?;
    }
    store.hosts.retain(|h| h.id != id);
    if !id.trim().is_empty() {
        store.deleted.insert(id, now);
    }
    save_hosts_store_locked_for_scope(&store, scope.as_deref()).map_err(|e| format!("{e:#}"))?;
    Ok(store.hosts)
}

#[tauri::command]
pub fn ssh_import_hosts(
    hosts: Vec<StoredSshHost>,
    expected_user_id: Option<String>,
) -> Result<Vec<StoredSshHost>, String> {
    let scope = require_account_scope(expected_user_id.as_deref())?;
    let _guard = HOSTS_IO_LOCK
        .lock()
        .map_err(|_| "SSH host store unavailable".to_string())?;
    let mut store = load_hosts_store_unlocked_for_scope(scope.as_deref());
    let now = now_ms();
    for mut h in hosts {
        if h.id.trim().is_empty() || h.host.trim().is_empty() {
            continue;
        }
        if h.updated_at <= 0 {
            h.updated_at = h.last_used.max(now);
        }
        if let Some(existing) = store
            .hosts
            .iter()
            .find(|existing| existing.id == h.id && existing.endpoint_key() == h.endpoint_key())
        {
            if !h.has_credentials() {
                h.apply_credentials(existing.credentials());
            }
        }
        if let Some(&del_ts) = store.deleted.get(&h.id)
            && del_ts > h.effective_ts()
        {
            continue;
        }
        if let Some(existing) = store.hosts.iter_mut().find(|e| e.id == h.id) {
            if h.effective_ts() > existing.effective_ts() {
                *existing = h;
            }
        } else {
            store.hosts.push(h);
        }
    }
    store.hosts = normalize_ssh_hosts(store.hosts);
    save_hosts_store_locked_for_scope(&store, scope.as_deref()).map_err(|e| format!("{e:#}"))?;
    Ok(store.hosts)
}

pub(crate) fn manager() -> &'static Arc<SshManager> {
    static MGR: LazyLock<Arc<SshManager>> = LazyLock::new(|| Arc::new(SshManager::new()));
    &MGR
}

#[tauri::command]
pub async fn ssh_connect(
    app: tauri::AppHandle,
    config: SshConnectConfig,
    expected_user_id: Option<String>,
) -> Result<u64, String> {
    let scope = require_account_scope(expected_user_id.as_deref())?;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let sid = manager().connect(config, tx).await;
    if require_account_scope(expected_user_id.as_deref())? != scope {
        manager().close(sid).await;
        return Err("AUTH:account_changed".into());
    }
    SESSION_SCOPES
        .lock()
        .map_err(|_| "SSH session state unavailable".to_string())?
        .insert(sid, scope);
    tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            let finished_sid = match &ev {
                airhand_ssh::SshEvent::Exited { sid, .. }
                | airhand_ssh::SshEvent::Error { sid, .. } => Some(*sid),
                _ => None,
            };
            if let Some(sid) = finished_sid {
                if let Ok(mut scopes) = SESSION_SCOPES.lock() {
                    scopes.remove(&sid);
                }
            }
            let _ = app.emit("ssh-event", &ev);
        }
    });
    Ok(sid)
}

#[tauri::command]
pub async fn ssh_input(
    sid: u64,
    data: String,
    expected_user_id: Option<String>,
) -> Result<bool, String> {
    require_ssh_session_scope(sid, expected_user_id.as_deref())?;
    let bytes = B64
        .decode(data.as_bytes())
        .map_err(|e| format!("invalid base64: {e}"))?;
    Ok(manager().send_input(sid, bytes).await)
}

#[tauri::command]
pub async fn ssh_resize(
    sid: u64,
    cols: u32,
    rows: u32,
    expected_user_id: Option<String>,
) -> Result<bool, String> {
    require_ssh_session_scope(sid, expected_user_id.as_deref())?;
    Ok(manager().resize(sid, cols, rows).await)
}

#[tauri::command]
pub async fn ssh_close(sid: u64) -> Result<(), String> {
    if let Ok(mut scopes) = SESSION_SCOPES.lock() {
        scopes.remove(&sid);
    }
    manager().close(sid).await;
    Ok(())
}

#[tauri::command]
pub async fn ssh_sftp(
    sid: u64,
    req: SftpReq,
    expected_user_id: Option<String>,
) -> Result<SftpResp, String> {
    require_ssh_session_scope(sid, expected_user_id.as_deref())?;
    Ok(manager().sftp_call(sid, req).await)
}

#[tauri::command]
pub async fn ssh_power(
    sid: u64,
    action: airhand_ssh::SshPowerAction,
    expected_user_id: Option<String>,
) -> Result<(), String> {
    require_ssh_session_scope(sid, expected_user_id.as_deref())?;
    manager()
        .power(sid, action)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn ssh_exec_quick(
    sid: u64,
    cmd: String,
    expected_user_id: Option<String>,
) -> Result<String, String> {
    require_ssh_session_scope(sid, expected_user_id.as_deref())?;
    manager()
        .exec_quick(sid, &cmd)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn ssh_classify_network(host: String) -> String {
    airhand_ssh::classify_network(&host).to_string()
}

#[tauri::command]
pub async fn ssh_discover_tailscale(
    expected_user_id: Option<String>,
) -> Result<Vec<airhand_ssh::DiscoveredSshHost>, String> {
    let scope = require_account_scope(expected_user_id.as_deref())?;
    #[cfg(target_os = "ios")]
    {
        let hosts = load_hosts_store_for_scope(scope.as_deref()).hosts;
        let synced_ts = crate::webdav::cached_tailscale_peers();
        let mut hints = crate::webdav::cached_peer_direct_addrs();
        hints.extend(hosts.iter().map(|entry| entry.host.clone()));
        hints.extend(synced_ts.iter().map(|peer| peer.host.clone()));
        let (peers, _) = airhand_link::lan_discovery::discover_tailscale_peer_ips(&hints).await;
        // (host, port) -> (dns_name, hostname, os, tailscale_ssh_hint)
        let mut meta: std::collections::BTreeMap<(String, u16), (String, String, String, bool)> =
            std::collections::BTreeMap::new();
        for p in synced_ts {
            let h = p.host.trim().to_string();
            if h.is_empty() {
                continue;
            }
            let port = if p.port == 0 { 22 } else { p.port };
            meta.insert(
                (h, port),
                (p.dns_name, p.hostname, p.os, p.tailscale_ssh),
            );
        }
        for h in hosts {
            if airhand_ssh::classify_network(&h.host) == "tailscale" {
                let port = if h.port == 0 { 22 } else { h.port };
                let entry = meta.entry((h.host, port)).or_insert_with(|| {
                    (String::new(), h.name.clone(), "linux".to_string(), false)
                });
                if entry.1.trim().is_empty() {
                    entry.1 = h.name;
                }
            }
        }
        for ip in peers {
            meta.entry((ip.to_string(), 22)).or_insert_with(|| {
                (String::new(), String::new(), "linux".to_string(), false)
            });
        }
        let targets: Vec<(String, String, String, u16)> = meta
            .iter()
            .map(|((host, port), (dns, hostname, os, _))| {
                let dns_or_name = if !dns.trim().is_empty() {
                    dns.clone()
                } else {
                    hostname.clone()
                };
                (host.clone(), dns_or_name, os.clone(), *port)
            })
            .collect();
        let mut probed = airhand_ssh::probe_ssh_targets(targets).await;
        for item in &mut probed {
            if let Some((dns, hostname, os, ts_hint)) = meta.get(&(item.host.clone(), item.port)) {
                if !hostname.trim().is_empty() {
                    item.hostname.clone_from(hostname);
                }
                if !dns.trim().is_empty() {
                    item.dns_name.clone_from(dns);
                }
                if !os.trim().is_empty() {
                    item.os.clone_from(os);
                }
                if *ts_hint {
                    item.tailscale_ssh = true;
                }
            }
        }
        Ok(probed.into_iter().filter(|peer| peer.ssh_open).collect())
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = scope;
        airhand_ssh::discover_tailscale_ssh()
            .await
            .map_err(|e| format!("{e:#}"))
    }
}

#[tauri::command]
pub async fn ssh_probe_targets(
    targets: Vec<(String, String, String, u16)>,
) -> Result<Vec<airhand_ssh::DiscoveredSshHost>, String> {
    Ok(airhand_ssh::probe_ssh_targets(targets).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_host(id: &str) -> StoredSshHost {
        StoredSshHost {
            id: id.into(),
            name: format!("Host {id}"),
            host: format!("{id}.example"),
            port: 22,
            username: "root".into(),
            auth_type: "key".into(),
            password: format!("password-{id}"),
            private_key: format!("private-key-{id}"),
            passphrase: format!("passphrase-{id}"),
            jump: None,
            group: None,
            last_used: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn partial_legacy_credential_migration_does_not_allow_cleanup() {
        let hosts = vec![legacy_host("one"), legacy_host("two")];
        let mut attempts = 0;
        let completed = migrate_legacy_credentials(&hosts, |_host| {
            attempts += 1;
            if attempts == 2 {
                Err(anyhow::anyhow!("test credential store failure"))
            } else {
                Ok(())
            }
        });

        assert_eq!(attempts, 2);
        assert!(!completed);
    }

    #[test]
    fn complete_legacy_credential_migration_allows_cleanup() {
        let hosts = vec![legacy_host("one"), legacy_host("two")];
        let completed = migrate_legacy_credentials(&hosts, |_host| Ok(()));
        assert!(completed);
    }

    #[test]
    fn legacy_ssh_hosts_are_claimed_once_and_owner_can_retry() {
        let directory = tempfile::tempdir().unwrap();
        let marker_path = directory.path().join("accounts").join("legacy-ssh-owner");

        assert!(claim_legacy_ssh_owner_at(&marker_path, "first-account").unwrap());
        assert!(claim_legacy_ssh_owner_at(&marker_path, "first-account").unwrap());
        assert!(!claim_legacy_ssh_owner_at(&marker_path, "second-account").unwrap());
        assert_eq!(
            std::fs::read_to_string(marker_path).unwrap(),
            account_hash("first-account")
        );
    }

    #[test]
    fn concurrent_accounts_cannot_both_claim_legacy_ssh_hosts() {
        let directory = tempfile::tempdir().unwrap();
        let marker_path = directory.path().join("accounts").join("legacy-ssh-owner");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let first_path = marker_path.clone();
        let first_barrier = barrier.clone();
        let first = std::thread::spawn(move || {
            first_barrier.wait();
            claim_legacy_ssh_owner_at(&first_path, "first-account").unwrap()
        });
        let second_path = marker_path.clone();
        let second_barrier = barrier.clone();
        let second = std::thread::spawn(move || {
            second_barrier.wait();
            claim_legacy_ssh_owner_at(&second_path, "second-account").unwrap()
        });
        let first_claimed = first.join().unwrap();
        let second_claimed = second.join().unwrap();

        assert_ne!(first_claimed, second_claimed);
        let winner = if first_claimed {
            ("first-account", "second-account")
        } else {
            ("second-account", "first-account")
        };
        assert_eq!(
            std::fs::read_to_string(&marker_path).unwrap(),
            account_hash(winner.0)
        );
        assert!(claim_legacy_ssh_owner_at(&marker_path, winner.0).unwrap());
        assert!(!claim_legacy_ssh_owner_at(&marker_path, winner.1).unwrap());
    }

    #[test]
    fn public_host_metadata_drops_primary_and_jump_credentials() {
        let host = StoredSshHost {
            id: "host-1".into(),
            name: "Example".into(),
            host: "server.example".into(),
            port: 22,
            username: "root".into(),
            auth_type: "key".into(),
            password: "primary-password-marker".into(),
            private_key: "primary-private-key-marker".into(),
            passphrase: "primary-passphrase-marker".into(),
            jump: Some(StoredSshJump {
                host: "jump.example".into(),
                port: 22,
                username: "jump-user".into(),
                password: "jump-password-marker".into(),
                private_key: "jump-private-key-marker".into(),
                passphrase: "jump-passphrase-marker".into(),
            }),
            group: None,
            last_used: 1,
            updated_at: 1,
        };

        let serialized = serde_json::to_string(&public_hosts(&[host])).unwrap();
        for marker in [
            "primary-password-marker",
            "primary-private-key-marker",
            "primary-passphrase-marker",
            "jump-password-marker",
            "jump-private-key-marker",
            "jump-passphrase-marker",
        ] {
            assert!(!serialized.contains(marker));
        }
        assert!(serialized.contains("server.example"));
        assert!(serialized.contains("jump.example"));
    }
}
