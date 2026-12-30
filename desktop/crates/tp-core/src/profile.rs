use crate::error::CoreError;
use crate::types::{Project, ServerMeta};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;

pub const DEFAULT_KEYRING_SERVICE: &str = "toothpaste.desktop.profile-token";
pub const DEFAULT_UI_SCALE_PERCENT: u16 = 100;
pub const MIN_UI_SCALE_PERCENT: u16 = 90;
pub const MAX_UI_SCALE_PERCENT: u16 = 140;
pub const UI_SCALE_STEP_PERCENT: u16 = 10;
pub const DEFAULT_THEME_ID: &str = "auto";

pub fn normalize_theme_id(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case(DEFAULT_THEME_ID) {
        None
    } else {
        Some(trimmed.to_string())
    }
}
pub const DEFAULT_MINIMIZE_TO_TRAY: bool = true;
pub const DEFAULT_ALWAYS_SHOW_TRAY_ICON: bool = true;
pub const DEFAULT_NATIVE_NOTIFICATIONS_ENABLED: bool = true;

/// Clamp and snap a UI zoom percentage to supported 10% steps (`90..=140`).
pub fn normalize_ui_scale_percent(percent: u16) -> u16 {
    let clamped = percent.clamp(MIN_UI_SCALE_PERCENT, MAX_UI_SCALE_PERCENT);
    ((clamped + UI_SCALE_STEP_PERCENT / 2) / UI_SCALE_STEP_PERCENT) * UI_SCALE_STEP_PERCENT
}

pub fn step_ui_scale_up(current: u16) -> u16 {
    normalize_ui_scale_percent(
        normalize_ui_scale_percent(current).saturating_add(UI_SCALE_STEP_PERCENT),
    )
}

pub fn step_ui_scale_down(current: u16) -> u16 {
    normalize_ui_scale_percent(
        normalize_ui_scale_percent(current).saturating_sub(UI_SCALE_STEP_PERCENT),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProfileColor {
    #[default]
    Primary,
    Info,
    Success,
    Warning,
    Secondary,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerProfile {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub color: ProfileColor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<ServerMeta>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub meta_legacy: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl ServerProfile {
    pub fn display_name(&self) -> &str {
        let name = self.name.trim();
        if !name.is_empty() {
            return name;
        }
        if let Some(meta) = &self.meta {
            let meta_name = meta.name.trim();
            if !meta_name.is_empty() {
                return meta_name;
            }
        }
        &self.url
    }

    pub fn host_label(&self) -> String {
        format_profile_host(&self.url)
    }

    pub fn is_loopback(&self) -> bool {
        is_loopback_url(&self.url)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiClientConfig {
    pub base_url: String,
    pub token: Option<String>,
}

impl ApiClientConfig {
    pub fn new(base_url: impl Into<String>, token: Option<String>) -> Self {
        Self {
            base_url: base_url.into(),
            token: token.and_then(|t| {
                let trimmed = t.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }),
        }
    }
}

/// Validate and normalize a server URL (`http://` or `https://` origin + optional non-trailing-slash path).
pub fn normalize_profile_url(raw: &str) -> Result<String, CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidUrl("서버 주소를 입력하세요.".to_string()));
    }
    let parsed = Url::parse(trimmed).map_err(|_| {
        CoreError::InvalidUrl(
            "올바른 URL 형식이 아니에요 (예: https://tp.example.com 또는 http://127.0.0.1:43032)."
                .to_string(),
        )
    })?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(CoreError::InvalidUrl(
            "http:// 또는 https:// 주소만 사용할 수 있어요.".to_string(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(CoreError::InvalidUrl(
            "URL에 사용자 이름이나 비밀번호를 넣지 마세요.".to_string(),
        ));
    }
    if parsed.host_str().is_none() {
        return Err(CoreError::InvalidUrl(
            "서버 호스트가 비어 있어요.".to_string(),
        ));
    }

    let mut clean = parsed;
    clean.set_query(None);
    clean.set_fragment(None);
    let path = clean.path().trim_end_matches('/').to_string();
    let origin = clean.origin().ascii_serialization();
    if path.is_empty() {
        Ok(origin)
    } else {
        Ok(format!("{origin}{path}"))
    }
}

pub fn format_profile_host(url: &str) -> String {
    if let Ok(parsed) = Url::parse(url)
        && let Some(host) = parsed.host_str()
    {
        return match parsed.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        };
    }
    url.to_string()
}

pub fn is_loopback_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let unbracketed = host.trim_start_matches('[').trim_end_matches(']');
    if unbracketed.eq_ignore_ascii_case("localhost") {
        return true;
    }
    unbracketed
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

pub trait ConfigBackend: Send + Sync {
    fn load(&self) -> Result<Option<String>, CoreError>;
    fn save(&self, content: &str) -> Result<(), CoreError>;
}

#[derive(Debug, Clone)]
pub struct FileConfigBackend {
    path: PathBuf,
}

impl FileConfigBackend {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn default_path() -> Result<PathBuf, CoreError> {
        let base = dirs::config_dir().ok_or_else(|| {
            CoreError::Storage("OS 설정 디렉터리를 확인할 수 없어요.".to_string())
        })?;
        Ok(base.join("toothpaste").join("profiles.json"))
    }

    pub fn open_default() -> Result<Self, CoreError> {
        Ok(Self::new(Self::default_path()?))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl ConfigBackend for FileConfigBackend {
    fn load(&self) -> Result<Option<String>, CoreError> {
        match fs::read_to_string(&self.path) {
            Ok(data) => Ok(Some(data)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(CoreError::Io(err)),
        }
    }

    fn save(&self, content: &str) -> Result<(), CoreError> {
        let Some(parent) = self.path.parent() else {
            return Err(CoreError::Storage(
                "설정 파일 부모 경로가 없어요.".to_string(),
            ));
        };
        fs::create_dir_all(parent)?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_name = format!(
            ".{}.tmp-{}-{}",
            self.path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("profiles.json"),
            std::process::id(),
            nanos
        );
        let tmp_path = parent.join(tmp_name);
        {
            use std::io::Write;
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts.open(&tmp_path)?;
            file.write_all(content.as_bytes())?;
        }
        fs::rename(&tmp_path, &self.path)?;
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryConfigBackend {
    raw: RwLock<Option<String>>,
}

impl MemoryConfigBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> Option<String> {
        self.raw.read().ok().and_then(|g| g.clone())
    }
}

impl ConfigBackend for MemoryConfigBackend {
    fn load(&self) -> Result<Option<String>, CoreError> {
        let guard = self
            .raw
            .read()
            .map_err(|_| CoreError::Storage("memory config lock poisoned".to_string()))?;
        Ok(guard.clone())
    }

    fn save(&self, content: &str) -> Result<(), CoreError> {
        let mut guard = self
            .raw
            .write()
            .map_err(|_| CoreError::Storage("memory config lock poisoned".to_string()))?;
        *guard = Some(content.to_string());
        Ok(())
    }
}

pub trait TokenStore: Send + Sync {
    fn get(&self, profile_id: &str) -> Result<Option<String>, CoreError>;
    fn set(&self, profile_id: &str, token: &str) -> Result<(), CoreError>;
    fn delete(&self, profile_id: &str) -> Result<(), CoreError>;
}

#[derive(Debug, Clone)]
pub struct KeyringTokenStore {
    service: String,
}

impl Default for KeyringTokenStore {
    fn default() -> Self {
        Self::new(DEFAULT_KEYRING_SERVICE)
    }
}

impl KeyringTokenStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, profile_id: &str) -> Result<keyring::Entry, CoreError> {
        keyring::Entry::new(&self.service, profile_id)
            .map_err(|e| CoreError::Keyring(e.to_string()))
    }
}

impl TokenStore for KeyringTokenStore {
    fn get(&self, profile_id: &str) -> Result<Option<String>, CoreError> {
        let entry = self.entry(profile_id)?;
        match entry.get_password() {
            Ok(secret) => Ok(if secret.is_empty() {
                None
            } else {
                Some(secret)
            }),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(CoreError::Keyring(err.to_string())),
        }
    }

    fn set(&self, profile_id: &str, token: &str) -> Result<(), CoreError> {
        if token.trim().is_empty() {
            return self.delete(profile_id);
        }
        let entry = self.entry(profile_id)?;
        entry
            .set_password(token)
            .map_err(|e| CoreError::Keyring(e.to_string()))
    }

    fn delete(&self, profile_id: &str) -> Result<(), CoreError> {
        let entry = self.entry(profile_id)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(CoreError::Keyring(err.to_string())),
        }
    }
}

#[derive(Debug, Default)]
pub struct MemoryTokenStore {
    tokens: RwLock<HashMap<String, String>>,
}

impl MemoryTokenStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl TokenStore for MemoryTokenStore {
    fn get(&self, profile_id: &str) -> Result<Option<String>, CoreError> {
        let guard = self
            .tokens
            .read()
            .map_err(|_| CoreError::Keyring("memory token lock poisoned".to_string()))?;
        Ok(guard.get(profile_id).cloned())
    }

    fn set(&self, profile_id: &str, token: &str) -> Result<(), CoreError> {
        if token.trim().is_empty() {
            return self.delete(profile_id);
        }
        let mut guard = self
            .tokens
            .write()
            .map_err(|_| CoreError::Keyring("memory token lock poisoned".to_string()))?;
        guard.insert(profile_id.to_string(), token.to_string());
        Ok(())
    }

    fn delete(&self, profile_id: &str) -> Result<(), CoreError> {
        let mut guard = self
            .tokens
            .write()
            .map_err(|_| CoreError::Keyring("memory token lock poisoned".to_string()))?;
        guard.remove(profile_id);
        Ok(())
    }
}

/// JSON file token backend (with 0600 permissions on Unix) for headless tests and environments without Secret Service.
#[derive(Debug)]
pub struct FileTokenStore {
    backend: FileConfigBackend,
    lock: RwLock<()>,
}

impl FileTokenStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            backend: FileConfigBackend::new(path),
            lock: RwLock::new(()),
        }
    }

    fn read_map(&self) -> Result<HashMap<String, String>, CoreError> {
        let Some(raw) = self.backend.load()? else {
            return Ok(HashMap::new());
        };
        if raw.trim().is_empty() {
            return Ok(HashMap::new());
        }
        Ok(serde_json::from_str(&raw)?)
    }

    fn write_map(&self, map: &HashMap<String, String>) -> Result<(), CoreError> {
        let encoded = serde_json::to_string_pretty(map)?;
        self.backend.save(&encoded)
    }
}

impl TokenStore for FileTokenStore {
    fn get(&self, profile_id: &str) -> Result<Option<String>, CoreError> {
        let _guard = self
            .lock
            .read()
            .map_err(|_| CoreError::Keyring("file token lock poisoned".to_string()))?;
        Ok(self.read_map()?.get(profile_id).cloned())
    }

    fn set(&self, profile_id: &str, token: &str) -> Result<(), CoreError> {
        if token.trim().is_empty() {
            return self.delete(profile_id);
        }
        let _guard = self
            .lock
            .write()
            .map_err(|_| CoreError::Keyring("file token lock poisoned".to_string()))?;
        let mut map = self.read_map()?;
        map.insert(profile_id.to_string(), token.to_string());
        self.write_map(&map)
    }

    fn delete(&self, profile_id: &str) -> Result<(), CoreError> {
        let _guard = self
            .lock
            .write()
            .map_err(|_| CoreError::Keyring("file token lock poisoned".to_string()))?;
        let mut map = self.read_map()?;
        if map.remove(profile_id).is_some() {
            self.write_map(&map)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct StoredProfilesDocument {
    version: u32,
    active_id: Option<String>,
    profiles: Vec<ServerProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ui_scale_percent: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    theme_id: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    starred_projects: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    minimize_to_tray: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    always_show_tray_icon: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_notifications_enabled: Option<bool>,
}

#[derive(Debug, Clone, Default)]
struct ProfileStoreState {
    profiles: Vec<ServerProfile>,
    active_id: Option<String>,
    ui_scale_percent: Option<u16>,
    theme_id: Option<String>,
    starred_projects: BTreeMap<String, Vec<String>>,
    minimize_to_tray: Option<bool>,
    always_show_tray_icon: Option<bool>,
    native_notifications_enabled: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct UpsertProfileInput {
    pub id: Option<String>,
    pub name: String,
    pub url: String,
    pub color: ProfileColor,
    pub token: Option<String>,
    pub login: Option<String>,
    pub meta: Option<ServerMeta>,
    pub meta_legacy: Option<bool>,
}

pub struct ProfileStore {
    config: Arc<dyn ConfigBackend>,
    tokens: Arc<dyn TokenStore>,
    state: RwLock<ProfileStoreState>,
}

impl ProfileStore {
    pub fn open(
        config: Arc<dyn ConfigBackend>,
        tokens: Arc<dyn TokenStore>,
    ) -> Result<Self, CoreError> {
        let initial = load_state_from_backend(&*config)?;
        Ok(Self {
            config,
            tokens,
            state: RwLock::new(initial),
        })
    }

    pub fn open_native() -> Result<Self, CoreError> {
        let config = Arc::new(FileConfigBackend::open_default()?);
        let tokens = Arc::new(KeyringTokenStore::default());
        Self::open(config, tokens)
    }

    pub fn in_memory() -> Self {
        Self {
            config: Arc::new(MemoryConfigBackend::new()),
            tokens: Arc::new(MemoryTokenStore::new()),
            state: RwLock::new(ProfileStoreState::default()),
        }
    }

    pub fn reload(&self) -> Result<(), CoreError> {
        let loaded = load_state_from_backend(&*self.config)?;
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        *guard = loaded;
        Ok(())
    }

    pub fn profiles(&self) -> Vec<ServerProfile> {
        self.state
            .read()
            .map(|g| g.profiles.clone())
            .unwrap_or_default()
    }

    pub fn get(&self, id: &str) -> Option<ServerProfile> {
        self.state
            .read()
            .ok()
            .and_then(|g| g.profiles.iter().find(|p| p.id == id).cloned())
    }

    pub fn active_profile_id(&self) -> Option<String> {
        self.state.read().ok().and_then(|g| g.active_id.clone())
    }

    pub fn active_profile(&self) -> Option<ServerProfile> {
        let guard = self.state.read().ok()?;
        let active = guard.active_id.as_deref();
        active
            .and_then(|id| guard.profiles.iter().find(|p| p.id == id))
            .or_else(|| guard.profiles.first())
            .cloned()
    }

    pub fn set_active(&self, id: &str) -> Result<ServerProfile, CoreError> {
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        let target = guard
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| CoreError::ProfileNotFound(id.to_string()))?;
        if guard.active_id.as_deref() != Some(target.id.as_str()) {
            guard.active_id = Some(target.id.clone());
            persist_state(&*self.config, &guard)?;
        }
        Ok(target)
    }

    pub fn upsert(&self, input: UpsertProfileInput) -> Result<ServerProfile, CoreError> {
        let url = normalize_profile_url(&input.url)?;
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;

        let requested_id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let existing_idx = requested_id
            .as_deref()
            .and_then(|id| guard.profiles.iter().position(|p| p.id == id));
        let existing = existing_idx.map(|i| guard.profiles[i].clone());
        let id = existing
            .as_ref()
            .map(|p| p.id.clone())
            .or(requested_id)
            .unwrap_or_else(|| generate_profile_id(&guard.profiles));

        let url_changed = existing.as_ref().is_some_and(|p| p.url != url);
        let next_login = match input.login {
            Some(login) => {
                let trimmed = login.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                }
            }
            None if url_changed => None,
            None => existing.as_ref().and_then(|p| p.login.clone()),
        };
        let next_meta = match input.meta {
            Some(meta) => Some(meta),
            None if url_changed => None,
            None => existing.as_ref().and_then(|p| p.meta.clone()),
        };
        let next_meta_legacy = if next_meta.is_some() {
            false
        } else if let Some(legacy) = input.meta_legacy {
            legacy
        } else if url_changed {
            false
        } else {
            existing.as_ref().is_some_and(|p| p.meta_legacy)
        };

        let trimmed_name = input.name.trim();
        let name = if !trimmed_name.is_empty() {
            trimmed_name.to_string()
        } else if let Some(meta_name) = next_meta
            .as_ref()
            .map(|m| m.name.trim())
            .filter(|s| !s.is_empty())
        {
            meta_name.to_string()
        } else {
            format_profile_host(&url)
        };

        let next = ServerProfile {
            id: id.clone(),
            name,
            url,
            color: input.color,
            login: next_login,
            meta: next_meta,
            meta_legacy: next_meta_legacy,
        };

        if let Some(token) = input.token {
            self.tokens.set(&id, &token)?;
        } else if url_changed {
            self.tokens.delete(&id)?;
        }

        if let Some(idx) = existing_idx {
            guard.profiles[idx] = next.clone();
        } else {
            guard.profiles.push(next.clone());
        }
        if guard.active_id.is_none() {
            guard.active_id = Some(id);
        }
        persist_state(&*self.config, &guard)?;
        Ok(next)
    }

    pub fn update_auth(
        &self,
        id: &str,
        token: Option<&str>,
        login: Option<&str>,
    ) -> Result<ServerProfile, CoreError> {
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        let idx = guard
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| CoreError::ProfileNotFound(id.to_string()))?;

        match token {
            Some(tok) if !tok.trim().is_empty() => self.tokens.set(id, tok.trim())?,
            _ => self.tokens.delete(id)?,
        }

        let clean_login = login
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if guard.profiles[idx].login != clean_login {
            guard.profiles[idx].login = clean_login;
            persist_state(&*self.config, &guard)?;
        }
        Ok(guard.profiles[idx].clone())
    }

    pub fn update_meta(
        &self,
        id: &str,
        meta: Option<ServerMeta>,
        legacy: bool,
    ) -> Result<ServerProfile, CoreError> {
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        let idx = guard
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| CoreError::ProfileNotFound(id.to_string()))?;

        let next_legacy = meta.is_none() && legacy;
        if guard.profiles[idx].meta != meta || guard.profiles[idx].meta_legacy != next_legacy {
            guard.profiles[idx].meta = meta;
            guard.profiles[idx].meta_legacy = next_legacy;
            persist_state(&*self.config, &guard)?;
        }
        Ok(guard.profiles[idx].clone())
    }

    pub fn delete(&self, id: &str) -> Result<bool, CoreError> {
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        let before = guard.profiles.len();
        guard.profiles.retain(|p| p.id != id);
        if guard.profiles.len() == before {
            return Ok(false);
        }
        let _ = self.tokens.delete(id);
        guard.starred_projects.remove(id);
        if guard.active_id.as_deref() == Some(id) {
            guard.active_id = guard.profiles.first().map(|p| p.id.clone());
        }
        persist_state(&*self.config, &guard)?;
        Ok(true)
    }

    pub fn token(&self, id: &str) -> Result<Option<String>, CoreError> {
        self.tokens.get(id)
    }

    pub fn client_config(&self, id: &str) -> Result<ApiClientConfig, CoreError> {
        let profile = self
            .get(id)
            .ok_or_else(|| CoreError::ProfileNotFound(id.to_string()))?;
        let token = self.tokens.get(&profile.id)?;
        Ok(ApiClientConfig::new(profile.url, token))
    }

    pub fn active_client_config(&self) -> Result<Option<ApiClientConfig>, CoreError> {
        let Some(profile) = self.active_profile() else {
            return Ok(None);
        };
        let token = self.tokens.get(&profile.id)?;
        Ok(Some(ApiClientConfig::new(profile.url, token)))
    }

    pub fn ui_scale_percent(&self) -> u16 {
        self.state
            .read()
            .ok()
            .and_then(|g| g.ui_scale_percent)
            .map(normalize_ui_scale_percent)
            .unwrap_or(DEFAULT_UI_SCALE_PERCENT)
    }

    pub fn set_ui_scale_percent(&self, percent: u16) -> Result<u16, CoreError> {
        let normalized = normalize_ui_scale_percent(percent);
        let stored = (normalized != DEFAULT_UI_SCALE_PERCENT).then_some(normalized);
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        if guard.ui_scale_percent != stored {
            guard.ui_scale_percent = stored;
            persist_state(&*self.config, &guard)?;
        }
        Ok(normalized)
    }

    pub fn theme_id(&self) -> Option<String> {
        self.state
            .read()
            .ok()
            .and_then(|g| g.theme_id.clone())
            .and_then(|id| normalize_theme_id(Some(&id)))
    }

    pub fn set_theme_id(&self, id: Option<&str>) -> Result<Option<String>, CoreError> {
        let stored = normalize_theme_id(id);
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        if guard.theme_id != stored {
            guard.theme_id = stored.clone();
            persist_state(&*self.config, &guard)?;
        }
        Ok(stored)
    }

    pub fn minimize_to_tray(&self) -> bool {
        self.state
            .read()
            .ok()
            .and_then(|g| g.minimize_to_tray)
            .unwrap_or(DEFAULT_MINIMIZE_TO_TRAY)
    }

    pub fn set_minimize_to_tray(&self, enabled: bool) -> Result<bool, CoreError> {
        let stored = (enabled != DEFAULT_MINIMIZE_TO_TRAY).then_some(enabled);
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        if guard.minimize_to_tray != stored {
            guard.minimize_to_tray = stored;
            if stored == Some(false) && guard.always_show_tray_icon.is_none() {
                guard.always_show_tray_icon = Some(DEFAULT_ALWAYS_SHOW_TRAY_ICON);
            } else if stored.is_none()
                && guard.always_show_tray_icon == Some(DEFAULT_ALWAYS_SHOW_TRAY_ICON)
            {
                guard.always_show_tray_icon = None;
            }
            persist_state(&*self.config, &guard)?;
        }
        Ok(enabled)
    }

    pub fn always_show_tray_icon(&self) -> bool {
        self.state
            .read()
            .ok()
            .and_then(|g| g.always_show_tray_icon)
            .unwrap_or(DEFAULT_ALWAYS_SHOW_TRAY_ICON)
    }

    pub fn set_always_show_tray_icon(&self, enabled: bool) -> Result<bool, CoreError> {
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        let current = guard
            .always_show_tray_icon
            .unwrap_or(DEFAULT_ALWAYS_SHOW_TRAY_ICON);
        let stored = if enabled == DEFAULT_ALWAYS_SHOW_TRAY_ICON
            && guard.minimize_to_tray != Some(false)
        {
            None
        } else {
            Some(enabled)
        };
        if current != enabled || guard.always_show_tray_icon != stored {
            guard.always_show_tray_icon = stored;
            persist_state(&*self.config, &guard)?;
        }
        Ok(enabled)
    }

    pub fn native_notifications_enabled(&self) -> bool {
        self.state
            .read()
            .ok()
            .and_then(|g| g.native_notifications_enabled)
            .unwrap_or(DEFAULT_NATIVE_NOTIFICATIONS_ENABLED)
    }

    pub fn set_native_notifications_enabled(&self, enabled: bool) -> Result<bool, CoreError> {
        let stored = (enabled != DEFAULT_NATIVE_NOTIFICATIONS_ENABLED).then_some(enabled);
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        if guard.native_notifications_enabled != stored {
            guard.native_notifications_enabled = stored;
            persist_state(&*self.config, &guard)?;
        }
        Ok(enabled)
    }

    pub fn starred_projects(&self, profile_id: &str) -> Vec<String> {
        self.state
            .read()
            .ok()
            .and_then(|g| g.starred_projects.get(profile_id).cloned())
            .unwrap_or_default()
    }

    pub fn is_project_starred(&self, profile_id: &str, project_id: &str) -> bool {
        let trimmed = project_id.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.state
            .read()
            .ok()
            .and_then(|g| g.starred_projects.get(profile_id).map(|v| v.iter().any(|id| id == trimmed)))
            .unwrap_or(false)
    }

    pub fn set_starred_projects(
        &self,
        profile_id: &str,
        project_ids: Vec<String>,
    ) -> Result<Vec<String>, CoreError> {
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        if !guard.profiles.iter().any(|p| p.id == profile_id) {
            return Err(CoreError::ProfileNotFound(profile_id.to_string()));
        }
        let normalized = normalize_starred_ids(project_ids);
        let changed = match guard.starred_projects.get(profile_id) {
            Some(existing) => existing != &normalized,
            None => !normalized.is_empty(),
        };
        if changed {
            if normalized.is_empty() {
                guard.starred_projects.remove(profile_id);
            } else {
                guard
                    .starred_projects
                    .insert(profile_id.to_string(), normalized.clone());
            }
            persist_state(&*self.config, &guard)?;
        }
        Ok(normalized)
    }

    pub fn toggle_starred_project(
        &self,
        profile_id: &str,
        project_id: &str,
    ) -> Result<bool, CoreError> {
        let trimmed = project_id.trim();
        let mut guard = self
            .state
            .write()
            .map_err(|_| CoreError::Storage("profile store lock poisoned".to_string()))?;
        if !guard.profiles.iter().any(|p| p.id == profile_id) {
            return Err(CoreError::ProfileNotFound(profile_id.to_string()));
        }
        if trimmed.is_empty() {
            return Ok(false);
        }
        let mut list = guard
            .starred_projects
            .get(profile_id)
            .cloned()
            .unwrap_or_default();
        let now_starred = if let Some(pos) = list.iter().position(|id| id == trimmed) {
            list.remove(pos);
            false
        } else {
            list.push(trimmed.to_string());
            true
        };
        if list.is_empty() {
            guard.starred_projects.remove(profile_id);
        } else {
            guard.starred_projects.insert(profile_id.to_string(), list);
        }
        persist_state(&*self.config, &guard)?;
        Ok(now_starred)
    }
}

/// Sort projects for the sidebar: starred projects first, then unstarred projects.
/// Within each group, projects are ordered by most recent chat activity (`last_at` descending),
/// preserving original server order for ties.
pub fn sort_projects_with_stars(projects: &[Project], starred_ids: &[String]) -> Vec<Project> {
    let starred_set: HashSet<&str> = starred_ids.iter().map(String::as_str).collect();
    let mut sorted = projects.to_vec();
    sorted.sort_by(|a, b| {
        let a_star = starred_set.contains(a.id.as_str());
        let b_star = starred_set.contains(b.id.as_str());
        b_star.cmp(&a_star).then_with(|| {
            let a_ts = a.last_at.as_deref().unwrap_or("");
            let b_ts = b.last_at.as_deref().unwrap_or("");
            b_ts.cmp(a_ts)
        })
    });
    sorted
}

fn normalize_starred_ids(ids: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in ids {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn load_state_from_backend(backend: &dyn ConfigBackend) -> Result<ProfileStoreState, CoreError> {
    let Some(raw) = backend.load()? else {
        return Ok(ProfileStoreState::default());
    };
    if raw.trim().is_empty() {
        return Ok(ProfileStoreState::default());
    }
    let doc: StoredProfilesDocument = serde_json::from_str(&raw)?;
    let mut seen = HashSet::new();
    let mut profiles = Vec::new();
    for mut p in doc.profiles {
        let id = p.id.trim().to_string();
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let Ok(url) = normalize_profile_url(&p.url) else {
            continue;
        };
        p.id = id;
        p.url = url;
        if p.name.trim().is_empty() {
            p.name = format_profile_host(&p.url);
        } else {
            p.name = p.name.trim().to_string();
        }
        if p.meta.is_some() {
            p.meta_legacy = false;
        }
        profiles.push(p);
    }

    let active_id = doc
        .active_id
        .filter(|id| profiles.iter().any(|p| &p.id == id))
        .or_else(|| profiles.first().map(|p| p.id.clone()));

    let ui_scale_percent = doc
        .ui_scale_percent
        .map(normalize_ui_scale_percent)
        .filter(|&v| v != DEFAULT_UI_SCALE_PERCENT);
    let theme_id = normalize_theme_id(doc.theme_id.as_deref());

    let valid_profile_ids: HashSet<&str> = profiles.iter().map(|p| p.id.as_str()).collect();
    let mut starred_projects = BTreeMap::new();
    for (profile_id, ids) in doc.starred_projects {
        if !valid_profile_ids.contains(profile_id.as_str()) {
            continue;
        }
        let cleaned = normalize_starred_ids(ids);
        if !cleaned.is_empty() {
            starred_projects.insert(profile_id, cleaned);
        }
    }

    let minimize_to_tray = doc
        .minimize_to_tray
        .filter(|&v| v != DEFAULT_MINIMIZE_TO_TRAY);
    let always_show_tray_icon = match doc.always_show_tray_icon {
        Some(v) => {
            if v == DEFAULT_ALWAYS_SHOW_TRAY_ICON && minimize_to_tray != Some(false) {
                None
            } else {
                Some(v)
            }
        }
        None if minimize_to_tray == Some(false) => Some(false),
        None => None,
    };

    Ok(ProfileStoreState {
        profiles,
        active_id,
        ui_scale_percent,
        theme_id,
        starred_projects,
        minimize_to_tray,
        always_show_tray_icon,
        native_notifications_enabled: doc
            .native_notifications_enabled
            .filter(|&v| v != DEFAULT_NATIVE_NOTIFICATIONS_ENABLED),
    })
}

fn persist_state(backend: &dyn ConfigBackend, state: &ProfileStoreState) -> Result<(), CoreError> {
    let doc = StoredProfilesDocument {
        version: 1,
        active_id: state.active_id.clone(),
        profiles: state.profiles.clone(),
        ui_scale_percent: state.ui_scale_percent,
        theme_id: state.theme_id.clone(),
        starred_projects: state.starred_projects.clone(),
        minimize_to_tray: state.minimize_to_tray,
        always_show_tray_icon: state.always_show_tray_icon,
        native_notifications_enabled: state.native_notifications_enabled,
    };
    let raw = serde_json::to_string_pretty(&doc)?;
    backend.save(&raw)
}

fn generate_profile_id(existing: &[ServerProfile]) -> String {
    let base = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros())
        .unwrap_or(0);
    let mut n = 0u64;
    loop {
        let candidate = format!(
            "srv-{:x}{}",
            base as u64,
            if n == 0 {
                String::new()
            } else {
                format!("-{n}")
            }
        );
        if !existing.iter().any(|p| p.id == candidate) {
            return candidate;
        }
        n += 1;
    }
}
