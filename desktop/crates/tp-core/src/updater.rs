use crate::capabilities::{compare_versions, parse_semver};
use crate::error::CoreError;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_RELEASES_REPO: &str = "bini59/toothpaste";
pub const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
pub const DEFAULT_RELEASES_PER_PAGE: usize = 20;
pub const DESKTOP_CHECKSUM_ASSET_NAMES: &[&str] = &["desktop-SHA256SUMS.txt", "SHA256SUMS.txt"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopPlatform {
    MacosArm64,
    WindowsX64Msi,
    WindowsX64Portable,
    Unsupported,
}

impl DesktopPlatform {
    /// Detect the current desktop platform and (on Windows) MSI vs portable install mode.
    pub fn current() -> Self {
        let exe_path = std::env::current_exe().ok();
        let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        Self::detect_for_exe(
            std::env::consts::OS,
            std::env::consts::ARCH,
            exe_path.as_deref(),
            local_app_data.as_deref(),
        )
    }

    /// Pure platform & install-kind detection helper (testable across OSes).
    pub fn detect_for_exe(
        os: &str,
        arch: &str,
        exe_path: Option<&Path>,
        local_app_data: Option<&Path>,
    ) -> Self {
        match (os, arch) {
            ("macos", "aarch64") => Self::MacosArm64,
            ("windows", "x86_64") => {
                if is_windows_msi_install_path(exe_path, local_app_data) {
                    Self::WindowsX64Msi
                } else {
                    Self::WindowsX64Portable
                }
            }
            _ => Self::Unsupported,
        }
    }

    /// Expected filename suffix for the in-app updatable release asset.
    pub fn asset_suffix(self) -> Option<&'static str> {
        match self {
            Self::MacosArm64 => Some("-macos-arm64.app.tar.gz"),
            Self::WindowsX64Msi => Some("-windows-x64.msi"),
            Self::WindowsX64Portable => Some("-windows-x64.zip"),
            Self::Unsupported => None,
        }
    }

    /// Human-readable platform label for UI display.
    pub fn label(self) -> &'static str {
        match self {
            Self::MacosArm64 => "macOS (Apple Silicon)",
            Self::WindowsX64Msi => "Windows x64 (MSI 설치판)",
            Self::WindowsX64Portable => "Windows x64 (포터블 ZIP)",
            Self::Unsupported => "지원하지 않는 플랫폼",
        }
    }
}

/// Returns true if `exe_path` resides in the per-user MSI install folder (`%LOCALAPPDATA%\Programs\toothpaste`).
pub fn is_windows_msi_install_path(
    exe_path: Option<&Path>,
    local_app_data: Option<&Path>,
) -> bool {
    let (Some(exe), Some(local)) = (exe_path, local_app_data) else {
        return false;
    };
    let normalize = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    let exe_norm = normalize(exe);
    let msi_dir_norm = normalize(&local.join("Programs").join("toothpaste"));
    if msi_dir_norm.is_empty() {
        return false;
    }
    exe_norm == msi_dir_norm || exe_norm.starts_with(&format!("{msi_dir_norm}\\"))
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct GitHubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<GitHubReleaseAsset>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct GitHubReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAssetInfo {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopUpdateRelease {
    pub tag_name: String,
    pub title: String,
    pub notes: String,
    pub html_url: String,
    pub published_at: Option<String>,
    pub asset: ReleaseAssetInfo,
    pub checksum_asset: Option<ReleaseAssetInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub platform: DesktopPlatform,
    pub latest: Option<DesktopUpdateRelease>,
    pub update_available: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

impl DownloadProgress {
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total_bytes.filter(|&t| t > 0)?;
        Some((self.downloaded_bytes as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }

    pub fn percent(&self) -> Option<u8> {
        self.fraction().map(|f| (f * 100.0).round() as u8)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedUpdate {
    pub archive_path: PathBuf,
    pub temp_dir: PathBuf,
    pub sha256: String,
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInstallPlan {
    pub program: String,
    pub args: Vec<String>,
    pub helper_script_path: Option<PathBuf>,
    pub helper_script_contents: Option<String>,
}

/// Select the newest stable GitHub release that contains a matching desktop asset for `platform`.
///
/// Releases without desktop assets (for example server-only releases when `build_desktop` was skipped)
/// are ignored so the updater still discovers the latest available desktop build.
pub fn select_latest_desktop_release(
    releases: &[GitHubRelease],
    platform: DesktopPlatform,
) -> Option<DesktopUpdateRelease> {
    let suffix = platform.asset_suffix()?;
    let mut best: Option<DesktopUpdateRelease> = None;

    for release in releases {
        if release.draft || release.prerelease {
            continue;
        }
        if parse_semver(&release.tag_name).is_none() {
            continue;
        }
        let Some(asset) = release.assets.iter().find(|a| {
            a.name.starts_with("toothpaste-")
                && a.name.ends_with(suffix)
                && !a.browser_download_url.trim().is_empty()
        }) else {
            continue;
        };

        let is_newer_than_best = match &best {
            None => true,
            Some(prev) => {
                compare_versions(&prev.tag_name, &release.tag_name) == Some(Ordering::Less)
            }
        };
        if !is_newer_than_best {
            continue;
        }

        let checksum_asset = DESKTOP_CHECKSUM_ASSET_NAMES
            .iter()
            .find_map(|wanted| {
                release.assets.iter().find(|a| {
                    a.name == *wanted && !a.browser_download_url.trim().is_empty()
                })
            })
            .map(|a| ReleaseAssetInfo {
                name: a.name.clone(),
                download_url: a.browser_download_url.clone(),
                size: a.size,
            });

        let title = release
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&release.tag_name)
            .to_string();

        best = Some(DesktopUpdateRelease {
            tag_name: release.tag_name.trim().to_string(),
            title,
            notes: release.body.clone().unwrap_or_default(),
            html_url: release.html_url.clone(),
            published_at: release.published_at.clone(),
            asset: ReleaseAssetInfo {
                name: asset.name.clone(),
                download_url: asset.browser_download_url.clone(),
                size: asset.size,
            },
            checksum_asset,
        });
    }

    best
}

/// Returns true if `latest_tag` is strictly newer than `current_version` by SemVer.
pub fn is_newer_version(current_version: &str, latest_tag: &str) -> bool {
    compare_versions(current_version, latest_tag) == Some(Ordering::Less)
}

/// Produce a short, readable plain-text summary of GitHub release notes for the update card.
pub fn summarize_release_notes(body: &str, max_lines: usize, max_chars: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    for raw in body.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Strip leading markdown heading hashes while keeping bullet markers readable.
        let cleaned = trimmed.trim_start_matches('#').trim();
        if cleaned.is_empty() {
            continue;
        }
        lines.push(cleaned.to_string());
        if lines.len() >= max_lines {
            break;
        }
    }
    let joined = lines.join("\n");
    if joined.chars().count() <= max_chars {
        return joined;
    }
    let truncated: String = joined.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", truncated.trim_end())
}

/// Parse `sha256sum` / `shasum -a 256` output into a map of `basename -> lowercase_sha256_hex`.
pub fn parse_sha256_sums(contents: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let Some(hash_raw) = parts.next() else {
            continue;
        };
        let Some(rest_raw) = parts.next() else {
            continue;
        };
        let hash = hash_raw.trim();
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let filename_raw = rest_raw.trim().trim_start_matches('*').trim();
        if filename_raw.is_empty() {
            continue;
        }
        let basename = filename_raw
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(filename_raw)
            .trim();
        if basename.is_empty() {
            continue;
        }
        map.insert(basename.to_string(), hash.to_ascii_lowercase());
    }
    map
}

/// Look up the expected SHA-256 hex digest for `asset_name` in a `SHA256SUMS` file.
pub fn expected_sha256_for_asset(sums_contents: &str, asset_name: &str) -> Option<String> {
    let basename = asset_name.rsplit(['/', '\\']).next().unwrap_or(asset_name);
    parse_sha256_sums(sums_contents).remove(basename)
}

/// Compute lowercase SHA-256 hex digest of a file on disk using streaming reads.
pub fn compute_file_sha256(path: &Path) -> Result<String, CoreError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Verify that `path` matches `expected_hex` (case-insensitive). Returns the actual lowercase hex digest on match.
pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<String, CoreError> {
    let expected = expected_hex.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::Update(format!(
            "유효하지 않은 SHA-256 체크섬 형식입니다: {expected_hex}"
        )));
    }
    let actual = compute_file_sha256(path)?;
    if actual != expected {
        return Err(CoreError::Update(format!(
            "SHA-256 무결성 검증에 실패했습니다 (기대: {}…, 실제: {}…). 보안을 위해 설치를 중단했습니다.",
            &expected[..12],
            &actual[..12],
        )));
    }
    Ok(actual)
}

/// Locate the enclosing `.app` bundle directory from an executable path like
/// `/Applications/toothpaste.app/Contents/MacOS/tp-desktop`.
pub fn locate_macos_app_bundle(exe_path: &Path) -> Result<PathBuf, CoreError> {
    for ancestor in exe_path.ancestors() {
        if let Some(ext) = ancestor.extension()
            && ext.eq_ignore_ascii_case("app")
        {
            return Ok(ancestor.to_path_buf());
        }
    }
    Err(CoreError::Update(format!(
        "현재 실행 파일({})이 macOS .app 번들 내부가 아닙니다. 자동 교체는 패키지된 toothpaste.app에서 실행할 때만 지원됩니다.",
        exe_path.display()
    )))
}

/// Verify that `dir` is writable by creating and deleting a temporary probe file.
pub fn check_dir_writable(dir: &Path) -> Result<(), CoreError> {
    let probe = dir.join(format!(".tp-update-write-check-{}", std::process::id()));
    match File::create(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(err) => Err(CoreError::Update(format!(
            "앱 설치 폴더({})에 쓰기 권한이 없습니다 ({err}). 쓰기 가능한 경로로 앱을 옮기거나 GitHub Releases에서 최신 설치 파일을 직접 내려받아 설치해 주세요.",
            dir.display()
        ))),
    }
}

fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Build the detached POSIX `/bin/sh` helper script for macOS `.app` atomic swap + rollback + relaunch.
pub fn build_macos_replace_script(
    pid: u32,
    current_app: &Path,
    staged_app: &Path,
    temp_dir: &Path,
) -> String {
    let current_q = shell_single_quote(&current_app.to_string_lossy());
    let staged_q = shell_single_quote(&staged_app.to_string_lossy());
    let temp_q = shell_single_quote(&temp_dir.to_string_lossy());
    let staged_parent_q = staged_app
        .parent()
        .map(|p| shell_single_quote(&p.to_string_lossy()))
        .unwrap_or_else(|| "''".to_string());
    let backup_path = format!("{}.update-backup-{pid}", current_app.to_string_lossy());
    let backup_q = shell_single_quote(&backup_path);

    format!(
        r#"#!/bin/sh
set -eu
PID={pid}
CURRENT_APP={current_q}
STAGED_APP={staged_q}
STAGED_PARENT={staged_parent_q}
BACKUP_APP={backup_q}
TEMP_DIR={temp_q}

# Wait for the running app process to exit (up to 60 seconds)
WAITED=0
while kill -0 "$PID" 2>/dev/null; do
  sleep 0.25
  WAITED=$((WAITED + 1))
  if [ "$WAITED" -ge 240 ]; then
    exit 1
  fi
done

if [ ! -d "$STAGED_APP" ]; then
  exit 1
fi

rm -rf "$BACKUP_APP"
mv "$CURRENT_APP" "$BACKUP_APP"
if ! mv "$STAGED_APP" "$CURRENT_APP"; then
  rm -rf "$CURRENT_APP"
  mv "$BACKUP_APP" "$CURRENT_APP" || true
  exit 1
fi

rm -rf "$BACKUP_APP"
if [ -n "$STAGED_PARENT" ] && [ "$STAGED_PARENT" != "$TEMP_DIR" ] && [ -d "$STAGED_PARENT" ]; then
  case "$(basename "$STAGED_PARENT")" in
    .toothpaste-update-stage-*) rm -rf "$STAGED_PARENT" ;;
  esac
fi
rm -rf "$TEMP_DIR"
open "$CURRENT_APP"
"#
    )
}

/// Plan the detached macOS replacement command & script.
pub fn plan_macos_app_replace(
    pid: u32,
    current_app: &Path,
    staged_app: &Path,
    temp_dir: &Path,
) -> UpdateInstallPlan {
    let script_path = temp_dir.join("apply-macos-update.sh");
    let contents = build_macos_replace_script(pid, current_app, staged_app, temp_dir);
    UpdateInstallPlan {
        program: "/bin/sh".to_string(),
        args: vec![script_path.to_string_lossy().to_string()],
        helper_script_path: Some(script_path),
        helper_script_contents: Some(contents),
    }
}

/// Plan the Windows MSI silent/passive upgrade command (`msiexec /i <path> /passive`).
pub fn plan_windows_msi_install(msi_path: &Path) -> UpdateInstallPlan {
    UpdateInstallPlan {
        program: "msiexec.exe".to_string(),
        args: vec![
            "/i".to_string(),
            msi_path.to_string_lossy().to_string(),
            "/passive".to_string(),
        ],
        helper_script_path: None,
        helper_script_contents: None,
    }
}

/// Build the detached PowerShell helper script for Windows portable `.exe` replace + rollback + relaunch.
pub fn build_windows_portable_replace_script(
    pid: u32,
    current_exe: &Path,
    staged_exe: &Path,
    temp_dir: &Path,
) -> String {
    let current_q = ps_single_quote(&current_exe.to_string_lossy());
    let staged_q = ps_single_quote(&staged_exe.to_string_lossy());
    let temp_q = ps_single_quote(&temp_dir.to_string_lossy());
    let backup_path = format!("{}.update-backup-{pid}", current_exe.to_string_lossy());
    let backup_q = ps_single_quote(&backup_path);

    format!(
        r#"$ErrorActionPreference = 'Stop'
$pidToWait = {pid}
$currentExe = {current_q}
$stagedExe = {staged_q}
$backupExe = {backup_q}
$tempDir = {temp_q}

$deadline = (Get-Date).AddSeconds(60)
while (Get-Process -Id $pidToWait -ErrorAction SilentlyContinue) {{
    if ((Get-Date) -gt $deadline) {{
        exit 1
    }}
    Start-Sleep -Milliseconds 250
}}

if (-not (Test-Path -LiteralPath $stagedExe -PathType Leaf)) {{
    exit 1
}}

if (Test-Path -LiteralPath $backupExe) {{
    Remove-Item -LiteralPath $backupExe -Force -ErrorAction SilentlyContinue
}}

$moved = $false
for ($attempt = 0; $attempt -lt 12; $attempt++) {{
    try {{
        Move-Item -LiteralPath $currentExe -Destination $backupExe -Force
        $moved = $true
        break
    }} catch {{
        Start-Sleep -Milliseconds 250
    }}
}}
if (-not $moved) {{
    exit 1
}}
try {{
    Copy-Item -LiteralPath $stagedExe -Destination $currentExe -Force
}} catch {{
    if (Test-Path -LiteralPath $backupExe) {{
        Move-Item -LiteralPath $backupExe -Destination $currentExe -Force
    }}
    throw
}}

Remove-Item -LiteralPath $backupExe -Force -ErrorAction SilentlyContinue
Start-Process -FilePath $currentExe
Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
"#
    )
}

/// Plan the detached Windows portable ZIP replacement command & PowerShell helper script.
pub fn plan_windows_portable_replace(
    pid: u32,
    current_exe: &Path,
    staged_exe: &Path,
    temp_dir: &Path,
) -> UpdateInstallPlan {
    let script_path = temp_dir.join("apply-windows-update.ps1");
    let contents = build_windows_portable_replace_script(pid, current_exe, staged_exe, temp_dir);
    UpdateInstallPlan {
        program: "powershell.exe".to_string(),
        args: vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-WindowStyle".to_string(),
            "Hidden".to_string(),
            "-ExecutionPolicy".to_string(),
            "Bypass".to_string(),
            "-File".to_string(),
            script_path.to_string_lossy().to_string(),
        ],
        helper_script_path: Some(script_path),
        helper_script_contents: Some(contents),
    }
}

/// Client for checking, downloading, verifying, and applying GitHub Releases desktop updates.
#[derive(Debug, Clone)]
pub struct AppUpdater {
    http: reqwest::Client,
    api_base: String,
    repo: String,
}

impl AppUpdater {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            api_base: DEFAULT_GITHUB_API_BASE.to_string(),
            repo: DEFAULT_RELEASES_REPO.to_string(),
        }
    }

    pub fn with_endpoint(
        http: reqwest::Client,
        api_base: impl Into<String>,
        repo: impl Into<String>,
    ) -> Self {
        Self {
            http,
            api_base: api_base.into().trim_end_matches('/').to_string(),
            repo: repo.into().trim_matches('/').to_string(),
        }
    }

    /// Fetch the latest releases from GitHub and check whether a newer desktop build is available.
    pub async fn check_for_update(
        &self,
        current_version: &str,
        platform: DesktopPlatform,
    ) -> Result<UpdateCheckResult, CoreError> {
        let url = format!(
            "{}/repos/{}/releases?per_page={}",
            self.api_base, self.repo, DEFAULT_RELEASES_PER_PAGE
        );
        let ua = format!(
            "toothpaste-desktop/{}",
            if current_version.trim().is_empty() {
                "dev"
            } else {
                current_version.trim()
            }
        );

        let resp = self
            .http
            .get(&url)
            .header(reqwest::header::USER_AGENT, ua)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::Update(format!(
                "GitHub 릴리즈 조회 실패 (HTTP {}): {}",
                status.as_u16(),
                body.lines().next().unwrap_or("알 수 없는 오류").trim()
            )));
        }

        let releases: Vec<GitHubRelease> = resp.json().await?;
        let latest = select_latest_desktop_release(&releases, platform);
        let update_available = latest
            .as_ref()
            .is_some_and(|rel| is_newer_version(current_version, &rel.tag_name));

        Ok(UpdateCheckResult {
            current_version: current_version.trim().to_string(),
            platform,
            latest,
            update_available,
        })
    }

    /// Stream-download the release asset to a temporary directory and verify its SHA-256 checksum.
    pub async fn download_and_verify<F>(
        &self,
        release: &DesktopUpdateRelease,
        mut on_progress: F,
    ) -> Result<DownloadedUpdate, CoreError>
    where
        F: FnMut(DownloadProgress),
    {
        let checksum_asset = release.checksum_asset.as_ref().ok_or_else(|| {
            CoreError::Update(
                "이 릴리즈에 SHA-256 체크섬 파일(desktop-SHA256SUMS.txt)이 없어 자동 업데이트를 진행할 수 없습니다."
                    .to_string(),
            )
        })?;

        let sums_resp = self
            .http
            .get(&checksum_asset.download_url)
            .header(reqwest::header::USER_AGENT, "toothpaste-desktop")
            .send()
            .await?;
        if !sums_resp.status().is_success() {
            return Err(CoreError::Update(format!(
                "체크섬 파일 다운로드 실패 (HTTP {})",
                sums_resp.status().as_u16()
            )));
        }
        let sums_text = sums_resp.text().await?;
        let expected_sha = expected_sha256_for_asset(&sums_text, &release.asset.name)
            .ok_or_else(|| {
                CoreError::Update(format!(
                    "체크섬 파일({})에서 에셋 '{}'의 SHA-256 항목을 찾을 수 없습니다.",
                    checksum_asset.name, release.asset.name
                ))
            })?;

        let temp_dir = create_unique_update_temp_dir()?;
        let safe_name = release
            .asset
            .name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("update-asset");
        let archive_path = temp_dir.join(safe_name);

        let resp = match self
            .http
            .get(&release.asset.download_url)
            .header(reqwest::header::USER_AGENT, "toothpaste-desktop")
            .send()
            .await
        {
            Ok(r) => r,
            Err(err) => {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(CoreError::Http(err));
            }
        };
        if !resp.status().is_success() {
            let _ = fs::remove_dir_all(&temp_dir);
            return Err(CoreError::Update(format!(
                "업데이트 파일 다운로드 실패 (HTTP {})",
                resp.status().as_u16()
            )));
        }

        let total_bytes = resp
            .content_length()
            .or_else(|| (release.asset.size > 0).then_some(release.asset.size));

        let mut file = match File::create(&archive_path) {
            Ok(f) => f,
            Err(err) => {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(CoreError::Io(err));
            }
        };
        let mut hasher = Sha256::new();
        let mut downloaded_bytes: u64 = 0;
        on_progress(DownloadProgress {
            downloaded_bytes: 0,
            total_bytes,
        });

        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(err) => {
                    let _ = fs::remove_dir_all(&temp_dir);
                    return Err(CoreError::Http(err));
                }
            };
            if let Err(err) = file.write_all(&chunk) {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(CoreError::Io(err));
            }
            hasher.update(&chunk);
            downloaded_bytes = downloaded_bytes.saturating_add(chunk.len() as u64);
            on_progress(DownloadProgress {
                downloaded_bytes,
                total_bytes,
            });
        }
        if let Err(err) = file.flush() {
            let _ = fs::remove_dir_all(&temp_dir);
            return Err(CoreError::Io(err));
        }
        drop(file);

        let actual_sha = hex::encode(hasher.finalize());
        if actual_sha != expected_sha {
            let _ = fs::remove_file(&archive_path);
            let _ = fs::remove_dir_all(&temp_dir);
            return Err(CoreError::Update(format!(
                "SHA-256 무결성 검증에 실패했습니다 (기대: {}…, 실제: {}…). 보안을 위해 설치를 중단했습니다.",
                &expected_sha[..12],
                &actual_sha[..12],
            )));
        }

        Ok(DownloadedUpdate {
            archive_path,
            temp_dir,
            sha256: actual_sha,
            verified: true,
        })
    }
}

fn create_unique_update_temp_dir() -> Result<PathBuf, CoreError> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "toothpaste-update-{}-{}",
        std::process::id(),
        ts
    ));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Preflight check before downloading a release archive so permission or packaging issues
/// fail immediately instead of wasting bandwidth.
pub fn preflight_update_install(platform: DesktopPlatform) -> Result<(), CoreError> {
    let current_exe = std::env::current_exe().map_err(|err| {
        CoreError::Update(format!("현재 실행 파일 경로를 확인할 수 없습니다: {err}"))
    })?;
    match platform {
        DesktopPlatform::MacosArm64 => {
            let current_app = locate_macos_app_bundle(&current_exe)?;
            let parent_dir = current_app.parent().ok_or_else(|| {
                CoreError::Update("앱 번들의 상위 디렉터리를 확인할 수 없습니다.".to_string())
            })?;
            check_dir_writable(parent_dir)
        }
        DesktopPlatform::WindowsX64Msi => Ok(()),
        DesktopPlatform::WindowsX64Portable => {
            let parent_dir = current_exe.parent().ok_or_else(|| {
                CoreError::Update("실행 파일의 상위 디렉터리를 확인할 수 없습니다.".to_string())
            })?;
            check_dir_writable(parent_dir)
        }
        DesktopPlatform::Unsupported => Err(CoreError::Update(
            "현재 플랫폼에서는 인앱 자동 교체를 지원하지 않습니다. GitHub Releases에서 수동으로 설치해 주세요."
                .to_string(),
        )),
    }
}

/// Extract (if needed), write the detached helper script, and spawn the OS-specific update installer.
///
/// On success, the caller should exit the application promptly so the helper can replace files
/// and relaunch the updated binary. On failure, temporary staging files are cleaned up.
pub fn apply_downloaded_update(
    platform: DesktopPlatform,
    downloaded: &DownloadedUpdate,
) -> Result<UpdateInstallPlan, CoreError> {
    let mut extra_cleanup: Option<PathBuf> = None;
    let res = apply_downloaded_update_inner(platform, downloaded, &mut extra_cleanup);
    if res.is_err() {
        if let Some(dir) = extra_cleanup {
            let _ = fs::remove_dir_all(&dir);
        }
        let _ = fs::remove_dir_all(&downloaded.temp_dir);
    }
    res
}

fn apply_downloaded_update_inner(
    platform: DesktopPlatform,
    downloaded: &DownloadedUpdate,
    extra_cleanup: &mut Option<PathBuf>,
) -> Result<UpdateInstallPlan, CoreError> {
    if !downloaded.verified {
        return Err(CoreError::Update(
            "무결성 검증을 통과하지 않은 파일은 설치할 수 없습니다.".to_string(),
        ));
    }

    let pid = std::process::id();
    let current_exe = std::env::current_exe().map_err(|err| {
        CoreError::Update(format!("현재 실행 파일 경로를 확인할 수 없습니다: {err}"))
    })?;

    let plan = match platform {
        DesktopPlatform::MacosArm64 => {
            let current_app = locate_macos_app_bundle(&current_exe)?;
            let parent_dir = current_app.parent().ok_or_else(|| {
                CoreError::Update("앱 번들의 상위 디렉터리를 확인할 수 없습니다.".to_string())
            })?;
            check_dir_writable(parent_dir)?;

            // Stage directly inside `parent_dir` so both `mv` swaps in the helper script are
            // guaranteed same-filesystem atomic rename(2) operations.
            let stage_dir = parent_dir.join(format!(".toothpaste-update-stage-{pid}"));
            let _ = fs::remove_dir_all(&stage_dir);
            fs::create_dir_all(&stage_dir)?;
            *extra_cleanup = Some(stage_dir.clone());

            let status = Command::new("/usr/bin/tar")
                .arg("-xzf")
                .arg(&downloaded.archive_path)
                .arg("-C")
                .arg(&stage_dir)
                .status()
                .map_err(|err| {
                    CoreError::Update(format!("업데이트 압축 해제(tar) 실행 실패: {err}"))
                })?;
            if !status.success() {
                return Err(CoreError::Update(format!(
                    "업데이트 아카이브 압축 해제에 실패했습니다 (종료 코드: {:?}).",
                    status.code()
                )));
            }

            let staged_app = stage_dir.join("toothpaste.app");
            let staged_bin = staged_app.join("Contents/MacOS/tp-desktop");
            if !staged_bin.is_file() {
                return Err(CoreError::Update(
                    "압축 해제된 업데이트에서 toothpaste.app/Contents/MacOS/tp-desktop을 찾을 수 없습니다."
                        .to_string(),
                ));
            }

            plan_macos_app_replace(pid, &current_app, &staged_app, &downloaded.temp_dir)
        }
        DesktopPlatform::WindowsX64Msi => plan_windows_msi_install(&downloaded.archive_path),
        DesktopPlatform::WindowsX64Portable => {
            let parent_dir = current_exe.parent().ok_or_else(|| {
                CoreError::Update("실행 파일의 상위 디렉터리를 확인할 수 없습니다.".to_string())
            })?;
            check_dir_writable(parent_dir)?;

            let extract_dir = downloaded.temp_dir.join("extracted");
            fs::create_dir_all(&extract_dir)?;
            let expand_cmd = format!(
                "Expand-Archive -LiteralPath {} -DestinationPath {} -Force",
                ps_single_quote(&downloaded.archive_path.to_string_lossy()),
                ps_single_quote(&extract_dir.to_string_lossy()),
            );
            let mut expand = Command::new("powershell.exe");
            expand.args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &expand_cmd,
            ]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                expand.creation_flags(CREATE_NO_WINDOW);
            }
            let status = expand.status().map_err(|err| {
                CoreError::Update(format!("ZIP 압축 해제(Expand-Archive) 실행 실패: {err}"))
            })?;
            if !status.success() {
                return Err(CoreError::Update(format!(
                    "포터블 ZIP 압축 해제에 실패했습니다 (종료 코드: {:?}).",
                    status.code()
                )));
            }

            let staged_exe = [
                extract_dir.join("toothpaste").join("tp-desktop.exe"),
                extract_dir.join("tp-desktop.exe"),
            ]
            .into_iter()
            .find(|p| p.is_file())
            .ok_or_else(|| {
                CoreError::Update(
                    "압축 해제된 ZIP에서 tp-desktop.exe를 찾을 수 없습니다.".to_string(),
                )
            })?;

            plan_windows_portable_replace(pid, &current_exe, &staged_exe, &downloaded.temp_dir)
        }
        DesktopPlatform::Unsupported => {
            return Err(CoreError::Update(
                "현재 플랫폼에서는 인앱 자동 교체를 지원하지 않습니다. GitHub Releases에서 수동으로 설치해 주세요."
                    .to_string(),
            ));
        }
    };

    if let (Some(script_path), Some(contents)) =
        (&plan.helper_script_path, &plan.helper_script_contents)
    {
        // Prepend UTF-8 BOM for PowerShell scripts so Windows PowerShell 5.1 decodes non-ASCII paths accurately.
        let is_ps1 = script_path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("ps1"));
        if is_ps1 {
            fs::write(script_path, format!("\u{FEFF}{contents}"))?;
        } else {
            fs::write(script_path, contents)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(script_path)?.permissions();
            perms.set_mode(0o755);
            fs::set_permissions(script_path, perms)?;
        }
    }

    spawn_detached(&plan)?;
    Ok(plan)
}

fn spawn_detached(plan: &UpdateInstallPlan) -> Result<(), CoreError> {
    let mut cmd = Command::new(&plan.program);
    cmd.args(&plan.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);
    }

    cmd.spawn().map_err(|err| {
        CoreError::Update(format!(
            "업데이트 설치 헬퍼({}) 실행에 실패했습니다: {err}",
            plan.program
        ))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_release(tag: &str, assets: &[(&str, &str)], draft: bool, prerelease: bool) -> GitHubRelease {
        GitHubRelease {
            tag_name: tag.to_string(),
            name: Some(format!("Release {tag}")),
            body: Some(format!("## Changes\n- Update for {tag}")),
            html_url: format!("https://github.com/bini59/toothpaste/releases/tag/{tag}"),
            published_at: Some("2026-12-15T00:00:00Z".to_string()),
            draft,
            prerelease,
            assets: assets
                .iter()
                .map(|(name, url)| GitHubReleaseAsset {
                    name: (*name).to_string(),
                    browser_download_url: (*url).to_string(),
                    size: 1024,
                })
                .collect(),
        }
    }

    #[test]
    fn select_latest_desktop_release_skips_releases_without_desktop_assets_and_prereleases() {
        let releases = vec![
            // Newer server-only release with no desktop assets
            make_release(
                "v0.6.5",
                &[("web-dist.tar.gz", "https://example.com/web.tar.gz")],
                false,
                false,
            ),
            // Draft release with desktop asset (must ignore)
            make_release(
                "v0.6.4",
                &[(
                    "toothpaste-v0.6.4-macos-arm64.app.tar.gz",
                    "https://example.com/draft.tar.gz",
                )],
                true,
                false,
            ),
            // Prerelease with desktop asset (must ignore)
            make_release(
                "v0.6.3-rc.1",
                &[(
                    "toothpaste-v0.6.3-rc.1-macos-arm64.app.tar.gz",
                    "https://example.com/pre.tar.gz",
                )],
                false,
                true,
            ),
            // Older desktop release
            make_release(
                "v0.6.1",
                &[
                    (
                        "toothpaste-v0.6.1-macos-arm64.app.tar.gz",
                        "https://example.com/061.app.tar.gz",
                    ),
                    ("SHA256SUMS.txt", "https://example.com/061.sums"),
                ],
                false,
                false,
            ),
            // Latest stable desktop release (listed out of order to verify SemVer sorting)
            make_release(
                "v0.6.2",
                &[
                    (
                        "toothpaste-v0.6.2-macos-arm64.dmg",
                        "https://example.com/062.dmg",
                    ),
                    (
                        "toothpaste-v0.6.2-macos-arm64.app.tar.gz",
                        "https://example.com/062.app.tar.gz",
                    ),
                    (
                        "toothpaste-v0.6.2-windows-x64.msi",
                        "https://example.com/062.msi",
                    ),
                    (
                        "toothpaste-v0.6.2-windows-x64.zip",
                        "https://example.com/062.zip",
                    ),
                    (
                        "desktop-SHA256SUMS.txt",
                        "https://example.com/062.desktop-sums",
                    ),
                ],
                false,
                false,
            ),
        ];

        let mac = select_latest_desktop_release(&releases, DesktopPlatform::MacosArm64)
            .expect("mac release");
        assert_eq!(mac.tag_name, "v0.6.2");
        assert_eq!(mac.asset.name, "toothpaste-v0.6.2-macos-arm64.app.tar.gz");
        assert_eq!(
            mac.checksum_asset.as_ref().map(|a| a.name.as_str()),
            Some("desktop-SHA256SUMS.txt")
        );

        let win_msi = select_latest_desktop_release(&releases, DesktopPlatform::WindowsX64Msi)
            .expect("win msi release");
        assert_eq!(win_msi.tag_name, "v0.6.2");
        assert_eq!(win_msi.asset.name, "toothpaste-v0.6.2-windows-x64.msi");

        let win_zip = select_latest_desktop_release(&releases, DesktopPlatform::WindowsX64Portable)
            .expect("win zip release");
        assert_eq!(win_zip.tag_name, "v0.6.2");
        assert_eq!(win_zip.asset.name, "toothpaste-v0.6.2-windows-x64.zip");

        assert!(select_latest_desktop_release(&releases, DesktopPlatform::Unsupported).is_none());
    }

    #[test]
    fn semver_comparison_for_updates() {
        assert!(is_newer_version("v0.6.1", "v0.6.2"));
        assert!(is_newer_version("0.6.1", "v0.7.0"));
        assert!(is_newer_version("0.1.0", "v0.6.1"));
        assert!(!is_newer_version("v0.6.2", "v0.6.2"));
        assert!(!is_newer_version("v0.7.0", "v0.6.2"));
        assert!(!is_newer_version("not-a-ver", "v0.6.2"));
    }

    #[test]
    fn sha256_sums_parsing_and_file_verification() {
        let content = b"toothpaste desktop update payload";
        let expected_hash = hex::encode(Sha256::digest(content));

        let sums = format!(
            "# comment line\n\
             {expected_hash}  ./toothpaste-v0.6.2-macos-arm64.app.tar.gz\n\
             AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA *toothpaste-v0.6.2-windows-x64.msi\n\
             not-a-valid-hash  ignored.bin\n"
        );
        let parsed = parse_sha256_sums(&sums);
        assert_eq!(
            parsed.get("toothpaste-v0.6.2-macos-arm64.app.tar.gz").map(String::as_str),
            Some(expected_hash.as_str())
        );
        assert_eq!(
            parsed.get("toothpaste-v0.6.2-windows-x64.msi").map(String::as_str),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert!(!parsed.contains_key("ignored.bin"));

        let tmp_dir = create_unique_update_temp_dir().expect("temp dir");
        let payload_path = tmp_dir.join("payload.bin");
        fs::write(&payload_path, content).expect("write payload");

        let ok = verify_file_sha256(&payload_path, &expected_hash.to_uppercase())
            .expect("valid checksum should pass");
        assert_eq!(ok, expected_hash);

        let wrong_hash = "0".repeat(64);
        let err = verify_file_sha256(&payload_path, &wrong_hash).expect_err("mismatch must fail");
        assert!(err.to_string().contains("무결성 검증"));

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn platform_detection_distinguishes_windows_msi_vs_portable() {
        let local = Path::new(r"C:\Users\Alice\AppData\Local");
        let msi_exe = Path::new(r"C:\Users\Alice\AppData\Local\Programs\toothpaste\tp-desktop.exe");
        let portable_exe = Path::new(r"C:\Users\Alice\Downloads\toothpaste\tp-desktop.exe");

        assert_eq!(
            DesktopPlatform::detect_for_exe("windows", "x86_64", Some(msi_exe), Some(local)),
            DesktopPlatform::WindowsX64Msi
        );
        assert_eq!(
            DesktopPlatform::detect_for_exe("windows", "x86_64", Some(portable_exe), Some(local)),
            DesktopPlatform::WindowsX64Portable
        );
        assert_eq!(
            DesktopPlatform::detect_for_exe("macos", "aarch64", None, None),
            DesktopPlatform::MacosArm64
        );
        assert_eq!(
            DesktopPlatform::detect_for_exe("linux", "x86_64", None, None),
            DesktopPlatform::Unsupported
        );
    }

    #[test]
    fn macos_and_windows_replace_plans_and_scripts_are_well_formed() {
        let bundle = locate_macos_app_bundle(Path::new(
            "/Applications/toothpaste.app/Contents/MacOS/tp-desktop",
        ))
        .expect("should locate .app");
        assert_eq!(bundle, PathBuf::from("/Applications/toothpaste.app"));
        assert!(locate_macos_app_bundle(Path::new("/tmp/target/debug/tp-desktop")).is_err());

        let mac_plan = plan_macos_app_replace(
            4242,
            Path::new("/Applications/toothpaste.app"),
            Path::new("/tmp/tp-upd/extracted/toothpaste.app"),
            Path::new("/tmp/tp-upd"),
        );
        assert_eq!(mac_plan.program, "/bin/sh");
        let mac_script = mac_plan.helper_script_contents.expect("mac script");
        assert!(mac_script.contains("PID=4242"));
        assert!(mac_script.contains("kill -0 \"$PID\""));
        assert!(mac_script.contains("mv \"$CURRENT_APP\" \"$BACKUP_APP\""));
        assert!(mac_script.contains("mv \"$BACKUP_APP\" \"$CURRENT_APP\""));
        assert!(mac_script.contains("open \"$CURRENT_APP\""));

        let msi_plan = plan_windows_msi_install(Path::new(r"C:\Temp\toothpaste-v0.6.2-windows-x64.msi"));
        assert_eq!(msi_plan.program, "msiexec.exe");
        assert_eq!(
            msi_plan.args,
            vec!["/i", r"C:\Temp\toothpaste-v0.6.2-windows-x64.msi", "/passive"]
        );

        let win_plan = plan_windows_portable_replace(
            9001,
            Path::new(r"C:\Tools\toothpaste\tp-desktop.exe"),
            Path::new(r"C:\Temp\tp-upd\extracted\toothpaste\tp-desktop.exe"),
            Path::new(r"C:\Temp\tp-upd"),
        );
        assert_eq!(win_plan.program, "powershell.exe");
        assert!(win_plan.args.contains(&"-ExecutionPolicy".to_string()));
        let ps_script = win_plan.helper_script_contents.expect("ps script");
        assert!(ps_script.contains("$pidToWait = 9001"));
        assert!(ps_script.contains("Get-Process -Id $pidToWait"));
        assert!(ps_script.contains("Move-Item -LiteralPath $currentExe -Destination $backupExe"));
        assert!(ps_script.contains("Start-Process -FilePath $currentExe"));
    }

    #[test]
    fn summarize_release_notes_trims_headings_and_limits_length() {
        let body = "\n# Release v0.6.2\n\n- Added in-app updater\n- Fixed bug\n- Extra line\n- Fourth line\n";
        let summary = summarize_release_notes(body, 3, 200);
        assert_eq!(summary, "Release v0.6.2\n- Added in-app updater\n- Fixed bug");

        let clipped = summarize_release_notes("abcdefghij", 3, 5);
        assert_eq!(clipped, "abcd…");
    }
}
