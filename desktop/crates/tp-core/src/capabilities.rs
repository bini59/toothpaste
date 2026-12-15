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
pub struct RestrictedFeature {
    pub key: String,
    pub name: String,
    pub description: String,
    pub impact: String,
    pub affected_areas: Vec<String>,
    pub required: bool,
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
    pub restricted_features: Vec<RestrictedFeature>,
    pub warning_banner: Option<String>,
    pub short_badge_label: Option<String>,
    pub tooltip: Option<String>,
}

pub fn format_version_label(version: Option<&str>, fallback: &str) -> String {
    match version.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => v.to_string(),
        None => fallback.to_string(),
    }
}

pub fn describe_capability(key: &str, required: bool) -> RestrictedFeature {
    match key {
        "bearer_auth" => RestrictedFeature {
            key: key.to_string(),
            name: "원격 Bearer 인증".to_string(),
            description: "원격 서버에 GitHub Device Flow 토큰(Authorization: Bearer)으로 안전하게 로그인합니다."
                .to_string(),
            impact: "원격 서버 로그인 및 세션 유지가 제한되어 동일 오리진 쿠키 접속만 가능할 수 있습니다."
                .to_string(),
            affected_areas: vec!["원격 서버 로그인".to_string(), "프로필 전환".to_string()],
            required,
        },
        "fetch_sse" => RestrictedFeature {
            key: key.to_string(),
            name: "실시간 스트림 (fetch-SSE)".to_string(),
            description: "Bearer 헤더를 포함한 fetch 기반 SSE 스트림으로 보드·수신함·채팅 진행 상태를 즉시 받습니다."
                .to_string(),
            impact: "실시간 스트림 대신 주기적 폴링으로 자동 전환되어 화면 갱신과 채팅 응답 표시가 다소 느려질 수 있습니다."
                .to_string(),
            affected_areas: vec![
                "보드·수신함 실시간 갱신".to_string(),
                "프로젝트 채팅 스트리밍".to_string(),
            ],
            required,
        },
        "file_token" => RestrictedFeature {
            key: key.to_string(),
            name: "원격 첨부 파일 토큰".to_string(),
            description: "단기 일회성 파일 토큰을 발급받아 인증이 필요한 원격 첨부 파일을 새 탭에서 안전하게 엽니다."
                .to_string(),
            impact: "새 탭으로 직접 열기 대신 임시 다운로드 또는 웹에서 열기로 대체 동작합니다."
                .to_string(),
            affected_areas: vec![
                "채팅 첨부 파일".to_string(),
                "이미지 뷰어 새 탭 열기".to_string(),
            ],
            required,
        },
        "web_push" => RestrictedFeature {
            key: key.to_string(),
            name: "백그라운드 웹 푸시 알림".to_string(),
            description: "앱을 닫아 둔 상태에서도 서버가 보내는 웹 푸시 알림을 수신합니다."
                .to_string(),
            impact: "백그라운드 푸시 구독이 비활성화되며, 앱이 열려 있을 때의 알림만 동작합니다."
                .to_string(),
            affected_areas: vec!["설정 → 알림".to_string(), "수신함 푸시 구독".to_string()],
            required,
        },
        other => RestrictedFeature {
            key: other.to_string(),
            name: format!("신규 기능 ({other})"),
            description: format!(
                "서버가 '{other}' 기능을 제공하지 않아 최신 앱 기능을 그대로 사용할 수 없습니다."
            ),
            impact: "해당 기능에 의존하는 최신 동작이 비활성화되거나 기본 동작으로 제한됩니다."
                .to_string(),
            affected_areas: vec!["최신 API 기능".to_string()],
            required,
        },
    }
}

pub fn map_missing_capabilities(
    missing_keys: &[String],
    required_keys: &[String],
) -> Vec<RestrictedFeature> {
    let required_set: HashSet<&str> = required_keys.iter().map(String::as_str).collect();
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for key in missing_keys {
        if !seen.insert(key.as_str()) {
            continue;
        }
        items.push(describe_capability(
            key,
            required_set.contains(key.as_str()),
        ));
    }
    items.sort_by_key(|item| !item.required);
    items
}

pub fn build_compatibility_dismiss_key(
    profile_id: &str,
    report: &CapabilityReport,
) -> Option<String> {
    if !report.has_warning {
        return None;
    }
    let status_str = match report.status {
        CompatibilityStatus::Compatible => "compatible",
        CompatibilityStatus::BackendOutdated => "backend_outdated",
        CompatibilityStatus::FrontendOutdated => "frontend_outdated",
        CompatibilityStatus::MetaUnavailable => "meta_unavailable",
    };
    let app = if report.app_version.is_empty() {
        "unknown"
    } else {
        report.app_version.as_str()
    };
    let srv = report.server_version.as_deref().unwrap_or("unknown");
    let api = report
        .server_api_version
        .map(|v| v.to_string())
        .unwrap_or_else(|| "none".to_string());
    let req = report.missing_required_capabilities.join(",");
    Some(format!(
        "{profile_id}|{status_str}|app:{app}|srv:{srv}|api:{api}|req:{req}"
    ))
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
                restricted_features: Vec::new(),
                warning_banner: None,
                short_badge_label: None,
                tooltip: None,
            };
        }

        let missing_required = required_caps.clone();
        let missing_optional = optional_caps.clone();
        let mut missing_all = missing_required.clone();
        missing_all.extend(missing_optional.clone());
        let missing_all = dedup_strings(missing_all);
        let restricted_features = map_missing_capabilities(&missing_all, &missing_required);
        let app_label = format_version_label(Some(&app_version), "미확인");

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
            restricted_features,
            warning_banner: Some(warning_banner.to_string()),
            short_badge_label: Some("/api/meta 없음".to_string()),
            tooltip: Some(format!(
                "구버전 서버(/api/meta 미지원) · 앱 {app_label} · 일부 기능 제한"
            )),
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
    let restricted_features =
        map_missing_capabilities(&missing_capabilities, &missing_required_capabilities);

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

    let app_label = format_version_label(Some(&app_version), "미확인");
    let server_label = format_version_label(server_version.as_deref(), "구버전");

    let (warning_banner, short_badge_label, tooltip) = match status {
        CompatibilityStatus::Compatible => (None, None, None),
        CompatibilityStatus::BackendOutdated => {
            let (banner, tip) = if !missing_required_capabilities.is_empty() {
                let labels = missing_required_capabilities
                    .iter()
                    .map(|c| describe_capability(c, true).name)
                    .collect::<Vec<_>>()
                    .join(", ");
                (
                    format!(
                        "이 서버({server_label})는 필수 기능 일부({labels})를 지원하지 않아 폴링 또는 대체 경로로 동작해요. (앱 {app_label} vs 서버 {server_label})"
                    ),
                    format!("구버전 서버 ({server_label} · 앱 {app_label}) · 제한 기능: {labels}"),
                )
            } else if server_api_version < expected_api_version {
                (
                    format!(
                        "이 서버의 API 버전(v{server_api_version})이 현재 앱(v{expected_api_version})보다 낮아요. 일부 기능이 제한될 수 있어요. (앱 {app_label} vs 서버 {server_label})"
                    ),
                    format!(
                        "구버전 서버 API v{server_api_version} (앱 v{expected_api_version}) · 서버 업데이트 권장"
                    ),
                )
            } else {
                (
                    format!(
                        "연결된 서버({server_label})가 현재 앱({app_label})보다 구버전이에요. 서버를 업데이트해 주세요."
                    ),
                    format!("구버전 서버 ({server_label} < 앱 {app_label}) · 서버 업데이트 권장"),
                )
            };
            (Some(banner), Some("구버전".to_string()), Some(tip))
        }
        CompatibilityStatus::FrontendOutdated => {
            let (banner, tip) = if server_api_version > expected_api_version {
                (
                    format!(
                        "연결된 서버 API(v{server_api_version})가 현재 앱(v{expected_api_version})보다 최신이에요. 데스크톱 앱을 업데이트하세요. (앱 {app_label} → 서버 {server_label})"
                    ),
                    format!(
                        "서버가 더 최신 (API v{server_api_version} > 앱 v{expected_api_version}) · 앱 업데이트 필요"
                    ),
                )
            } else {
                (
                    format!(
                        "연결된 서버({server_label})가 현재 앱({app_label})보다 최신이에요. 데스크톱 앱을 업데이트하세요."
                    ),
                    format!("서버가 더 최신 ({server_label} > 앱 {app_label}) · 앱 업데이트 필요"),
                )
            };
            (Some(banner), Some("앱 업데이트".to_string()), Some(tip))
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
        restricted_features,
        warning_banner,
        short_badge_label,
        tooltip,
    }
}
