use crate::types::ServerMeta;
use std::cmp::Ordering;
use std::collections::HashSet;

pub const EXPECTED_API_VERSION: u32 = 1;
pub const REQUIRED_CAPABILITIES: &[&str] = &["bearer_auth", "fetch_sse", "file_token"];
pub const OPTIONAL_CAPABILITIES: &[&str] = &["web_push"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompatibilityStatus {
    Compatible,
    BackendOutdated,
    FrontendOutdated,
    MetaUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemverParts {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

/// Parse semver or git-describe tag strings such as `v0.5.50` or `v0.5.50-12-g51bd454`.
pub fn parse_semver(raw: &str) -> Option<SemverParts> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let core = without_v.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(SemverParts {
        major,
        minor,
        patch,
    })
}

/// Compare two version strings numerically on major/minor/patch; returns `None` if either is unparseable.
pub fn compare_versions(a: &str, b: &str) -> Option<Ordering> {
    let va = parse_semver(a)?;
    let vb = parse_semver(b)?;
    Some(
        va.major
            .cmp(&vb.major)
            .then_with(|| va.minor.cmp(&vb.minor))
            .then_with(|| va.patch.cmp(&vb.patch)),
    )
}

#[derive(Debug, Clone)]
pub struct EvaluateCapabilitiesOptions {
    pub is_remote: bool,
    pub meta_legacy: bool,
    pub app_version: String,
    pub expected_api_version: u32,
    pub required_capabilities: Option<Vec<String>>,
    pub optional_capabilities: Option<Vec<String>>,
}

impl Default for EvaluateCapabilitiesOptions {
    fn default() -> Self {
        Self {
            is_remote: true,
            meta_legacy: false,
            app_version: String::new(),
            expected_api_version: EXPECTED_API_VERSION,
            required_capabilities: None,
            optional_capabilities: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityReport {
    pub status: CompatibilityStatus,
    pub app_version: String,
    pub server_version: Option<String>,
    pub expected_api_version: u32,
    pub server_api_version: Option<u32>,
    pub supports_bearer_auth: bool,
    pub supports_fetch_sse: bool,
    pub supports_file_token: bool,
    pub supports_web_push: bool,
    pub legacy_server: bool,
    pub has_warning: bool,
    pub missing_required_capabilities: Vec<String>,
    pub missing_optional_capabilities: Vec<String>,
    pub missing_capabilities: Vec<String>,
    pub warning_banner: Option<String>,
    pub short_badge_label: Option<String>,
}

fn has_capability(meta: &ServerMeta, cap: &str) -> bool {
    meta.capabilities.iter().any(|c| c == cap)
}

fn dedup_strings(items: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

/// Evaluate version and capability compatibility between this desktop client and a backend server.
pub fn evaluate_server_capabilities(
    meta: Option<&ServerMeta>,
    opts: &EvaluateCapabilitiesOptions,
) -> CapabilityReport {
    let app_version = opts.app_version.trim().to_string();
    let expected_api_version = opts.expected_api_version;
    let required_caps: Vec<String> = match &opts.required_capabilities {
        Some(list) => list.clone(),
        None if opts.is_remote => REQUIRED_CAPABILITIES
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        None => Vec::new(),
    };
    let optional_caps: Vec<String> = match &opts.optional_capabilities {
        Some(list) => list.clone(),
        None => OPTIONAL_CAPABILITIES
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
    };

    if meta.is_none() || opts.meta_legacy {
        if !opts.is_remote && !opts.meta_legacy {
            return CapabilityReport {
                status: CompatibilityStatus::Compatible,
                app_version,
                server_version: None,
                expected_api_version,
                server_api_version: None,
                supports_bearer_auth: true,
                supports_fetch_sse: true,
                supports_file_token: true,
                supports_web_push: false,
                legacy_server: false,
                has_warning: false,
                missing_required_capabilities: Vec::new(),
                missing_optional_capabilities: Vec::new(),
                missing_capabilities: Vec::new(),
                warning_banner: None,
                short_badge_label: None,
            };
        }

        let missing_required = required_caps.clone();
        let missing_optional = optional_caps.clone();
        let mut missing_all = missing_required.clone();
        missing_all.extend(missing_optional.clone());
        let missing_all = dedup_strings(missing_all);

        let warning_banner = if opts.is_remote {
            "구버전 서버(/api/meta 미지원)에 연결돼 있어요. 실시간 스트림 대신 폴링으로 동작하며 원격 파일 열기 등 일부 기능이 제한될 수 있어요."
        } else {
            "구버전 서버(/api/meta 미지원)에 연결돼 있어요. 서버를 업데이트하면 버전 확인과 최신 기능을 사용할 수 있어요."
        };

        return CapabilityReport {
            status: CompatibilityStatus::MetaUnavailable,
            app_version,
            server_version: None,
            expected_api_version,
            server_api_version: None,
            supports_bearer_auth: !opts.is_remote,
            supports_fetch_sse: !opts.is_remote,
            supports_file_token: !opts.is_remote,
            supports_web_push: false,
            legacy_server: true,
            has_warning: true,
            missing_required_capabilities: missing_required,
            missing_optional_capabilities: missing_optional,
            missing_capabilities: missing_all,
            warning_banner: Some(warning_banner.to_string()),
            short_badge_label: Some("/api/meta 없음".to_string()),
        };
    }

    let meta = meta.expect("checked above");
    let supports_bearer_auth = !opts.is_remote || has_capability(meta, "bearer_auth");
    let supports_fetch_sse = !opts.is_remote || has_capability(meta, "fetch_sse");
    let supports_file_token = !opts.is_remote || has_capability(meta, "file_token");
    let supports_web_push = has_capability(meta, "web_push");

    let missing_required_capabilities: Vec<String> = required_caps
        .into_iter()
        .filter(|cap| !has_capability(meta, cap))
        .collect();
    let missing_optional_capabilities: Vec<String> = optional_caps
        .into_iter()
        .filter(|cap| !has_capability(meta, cap))
        .collect();
    let mut missing_all = missing_required_capabilities.clone();
    missing_all.extend(missing_optional_capabilities.clone());
    let missing_capabilities = dedup_strings(missing_all);

    let server_version = {
        let trimmed = meta.version.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    };
    let server_api_version = meta.api_version;
    let version_cmp = server_version
        .as_deref()
        .and_then(|sv| compare_versions(&app_version, sv));

    let status = if server_api_version > expected_api_version {
        CompatibilityStatus::FrontendOutdated
    } else if server_api_version < expected_api_version || !missing_required_capabilities.is_empty()
    {
        CompatibilityStatus::BackendOutdated
    } else if version_cmp == Some(Ordering::Less) {
        CompatibilityStatus::FrontendOutdated
    } else if version_cmp == Some(Ordering::Greater) {
        CompatibilityStatus::BackendOutdated
    } else {
        CompatibilityStatus::Compatible
    };

    let app_label = if app_version.is_empty() {
        "미확인".to_string()
    } else {
        app_version.clone()
    };
    let server_label = server_version
        .clone()
        .unwrap_or_else(|| "구버전".to_string());

    let (warning_banner, short_badge_label) = match status {
        CompatibilityStatus::Compatible => (None, None),
        CompatibilityStatus::BackendOutdated => {
            let banner = if !missing_required_capabilities.is_empty() {
                format!(
                    "이 서버({server_label})는 필수 기능 일부({})를 지원하지 않아요. (앱 {app_label} vs 서버 {server_label})",
                    missing_required_capabilities.join(", ")
                )
            } else if server_api_version < expected_api_version {
                format!(
                    "이 서버의 API 버전(v{server_api_version})이 현재 앱(v{expected_api_version})보다 낮아요. 일부 기능이 제한될 수 있어요."
                )
            } else {
                format!(
                    "연결된 서버({server_label})가 현재 앱({app_label})보다 구버전이에요. 서버를 업데이트해 주세요."
                )
            };
            (Some(banner), Some("구버전".to_string()))
        }
        CompatibilityStatus::FrontendOutdated => {
            let banner = if server_api_version > expected_api_version {
                format!(
                    "연결된 서버 API(v{server_api_version})가 현재 앱(v{expected_api_version})보다 최신이에요. 데스크톱 앱을 업데이트하세요."
                )
            } else {
                format!(
                    "연결된 서버({server_label})가 현재 앱({app_label})보다 최신이에요. 데스크톱 앱을 업데이트하세요."
                )
            };
            (Some(banner), Some("앱 업데이트".to_string()))
        }
        CompatibilityStatus::MetaUnavailable => unreachable!(),
    };

    CapabilityReport {
        status,
        app_version,
        server_version,
        expected_api_version,
        server_api_version: Some(server_api_version),
        supports_bearer_auth,
        supports_fetch_sse,
        supports_file_token,
        supports_web_push,
        legacy_server: status == CompatibilityStatus::BackendOutdated,
        has_warning: status != CompatibilityStatus::Compatible,
        missing_required_capabilities,
        missing_optional_capabilities,
        missing_capabilities,
        warning_banner,
        short_badge_label,
    }
}
