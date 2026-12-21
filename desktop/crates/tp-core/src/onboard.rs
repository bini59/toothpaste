use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const ONBOARD_REPO_ROLES: [&str; 4] = ["fe", "be", "admin", "app"];
pub const ONBOARD_UNSORTED_PROJECT_ID: &str = "unsorted";
pub const MAX_CREATE_REPO_NAME_LEN: usize = 100;
pub const MAX_CREATE_REPO_DESCRIPTION_LEN: usize = 350;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OnboardGithubRepo {
    pub full_name: String,
    pub description: Option<String>,
    pub default_branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OnboardGithubReposResponse {
    pub repos: Vec<OnboardGithubRepo>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OnboardAsanaProject {
    pub gid: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OnboardAsanaProjectsResponse {
    pub projects: Vec<OnboardAsanaProject>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardCheckPathRequest {
    pub path: String,
    pub github: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OnboardPathCheck {
    pub exists: bool,
    pub is_git: bool,
    pub origin: Option<String>,
    pub matches: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardCloneRequest {
    pub github: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OnboardCloneStatus {
    #[default]
    Running,
    Done,
    Exists,
    Error,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OnboardCloneJob {
    pub id: i64,
    pub github: String,
    pub path: String,
    pub status: OnboardCloneStatus,
    pub error: Option<String>,
}

/// Request payload for `POST /api/onboard/create-repo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardCreateRepoRequest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub private: bool,
    pub init_readme: bool,
}

/// Response payload for `POST /api/onboard/create-repo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OnboardCreateRepoResponse {
    pub github: String,
    pub path: String,
    pub clone: OnboardCloneJob,
}

/// New GitHub repo intent carried inside a `project-draft` block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OnboardCreateRepoSpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub init_readme: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigUpdateItem {
    pub scope: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub create: bool,
    pub value: Value,
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// Generate a project id slug identically to web `projectFields.ts::slug`.
pub fn slugify_project_id(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = true;
    for ch in name.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            out.push(lower);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() > 40 {
        out.truncate(40);
        while out.ends_with('-') {
            out.pop();
        }
    }
    out
}

/// Check project id format identically to web `ID_RE = /^[a-z0-9][a-z0-9-]{0,39}$/`.
pub fn is_valid_project_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 40 {
        return false;
    }
    let bytes = id.as_bytes();
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// Validate project id identically to web `Onboard.tsx`.
pub fn validate_project_id(id: &str, existing_project_ids: &[&str]) -> Option<&'static str> {
    if id.is_empty() {
        return Some("id를 정해 주세요 (영문 소문자, 숫자, -)");
    }
    if !is_valid_project_id(id) {
        return Some("영문 소문자, 숫자, - 로 40자 이내");
    }
    if id == ONBOARD_UNSORTED_PROJECT_ID || existing_project_ids.contains(&id) {
        return Some("이미 있는 id예요");
    }
    None
}

/// Check repo name format identically to web `NAME_RE = /^[A-Za-z0-9_.-]+$/`.
pub fn is_valid_repo_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Validate repo name identically to web `Onboard.tsx`.
pub fn validate_repo_name(name: &str, taken_names: &[&str]) -> Option<&'static str> {
    if name.is_empty() {
        return Some("이름을 정해 주세요");
    }
    if !is_valid_repo_name(name) {
        return Some("영문, 숫자, _ . - 만 써요");
    }
    if taken_names.contains(&name) {
        return Some("이미 있는 레포 이름이에요");
    }
    None
}

/// Derive the default short repo name from `owner/repo`.
pub fn default_repo_name_from_github(full_name: &str) -> String {
    full_name
        .split('/')
        .nth(1)
        .filter(|s| !s.is_empty())
        .unwrap_or(full_name)
        .to_string()
}

pub fn normalize_draft_role(role: Option<&str>) -> &'static str {
    match role.unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "fe" | "frontend" => "fe",
        "be" | "backend" => "be",
        "admin" => "admin",
        "app" => "app",
        _ => "app",
    }
}

pub fn validate_create_repo_name(raw_name: &str, taken_names: &[&str]) -> Option<&'static str> {
    let name = raw_name.trim();
    if name.is_empty() {
        return Some("레포 이름을 정해 주세요");
    }
    if !is_valid_repo_name(name)
        || name.starts_with('-')
        || name == "."
        || name == ".."
        || name.chars().count() > MAX_CREATE_REPO_NAME_LEN
        || name.to_ascii_lowercase().ends_with(".git")
    {
        return Some("영문, 숫자, _ . - 만 써요 (최대 100자, 하이픈 시작/.git 끝 불가)");
    }
    if taken_names.contains(&name) {
        return Some("이미 있는 레포 이름이에요");
    }
    None
}

pub fn validate_create_repo_owner(raw_owner: &str) -> Option<&'static str> {
    let owner = raw_owner.trim();
    if owner.is_empty() {
        return None;
    }
    let bytes = owner.as_bytes();
    let valid_len = !bytes.is_empty() && bytes.len() <= 39;
    let valid_chars = bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-');
    let valid_edges = bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric);
    if !(valid_len && valid_chars && valid_edges) {
        return Some("owner는 영문, 숫자, - 만 쓸 수 있어요 (1~39자, 시작/끝 하이픈 불가)");
    }
    None
}

pub fn validate_create_repo_description(raw_description: &str) -> Option<&'static str> {
    let desc = raw_description.trim();
    if desc.is_empty() {
        return None;
    }
    if desc.chars().count() > MAX_CREATE_REPO_DESCRIPTION_LEN {
        return Some("설명은 350자 이내여야 해요");
    }
    if desc.chars().any(|ch| ch.is_control()) {
        return Some("설명에 제어 문자를 넣을 수 없어요");
    }
    None
}

pub fn build_create_repo_request(
    owner: &str,
    name: &str,
    description: &str,
    private: bool,
    init_readme: bool,
    taken_names: &[&str],
) -> Result<OnboardCreateRepoRequest, &'static str> {
    if let Some(err) = validate_create_repo_name(name, taken_names) {
        return Err(err);
    }
    if let Some(err) = validate_create_repo_owner(owner) {
        return Err(err);
    }
    if let Some(err) = validate_create_repo_description(description) {
        return Err(err);
    }
    let clean_owner = owner.trim();
    let clean_desc = description.trim();
    Ok(OnboardCreateRepoRequest {
        name: name.trim().to_string(),
        owner: (!clean_owner.is_empty()).then(|| clean_owner.to_string()),
        description: (!clean_desc.is_empty()).then(|| clean_desc.to_string()),
        private,
        init_readme,
    })
}

pub fn extract_owner_suggestions(repos: &[OnboardGithubRepo]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for repo in repos {
        if let Some(owner) = repo.full_name.split('/').next().map(str::trim)
            && !owner.is_empty()
            && seen.insert(owner.to_ascii_lowercase())
        {
            out.push(owner.to_string());
        }
    }
    out.sort_by_key(|a| a.to_ascii_lowercase());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_matches_web_rules() {
        assert_eq!(slugify_project_id("My App 2"), "my-app-2");
        assert_eq!(slugify_project_id("  ---Hello__World---  "), "hello-world");
        assert_eq!(slugify_project_id("한글 프로젝트"), "");
        assert_eq!(
            slugify_project_id("a".repeat(39).as_str()),
            "a".repeat(39)
        );
        let long = format!("{}-{}", "a".repeat(39), "bbb");
        assert_eq!(slugify_project_id(&long), "a".repeat(39));
    }

    #[test]
    fn validate_project_id_checks_format_reserved_and_duplicates() {
        assert!(validate_project_id("", &[]).is_some());
        assert!(validate_project_id("-abc", &[]).is_some());
        assert!(validate_project_id("Abc", &[]).is_some());
        assert!(validate_project_id("abc_def", &[]).is_some());
        assert!(validate_project_id(&"a".repeat(41), &[]).is_some());
        assert!(validate_project_id("unsorted", &[]).is_some());
        assert!(validate_project_id("existing", &["existing"]).is_some());
        assert_eq!(validate_project_id("my-proj-1", &["existing"]), None);
    }

    #[test]
    fn validate_repo_name_checks_format_and_duplicates() {
        assert!(validate_repo_name("", &[]).is_some());
        assert!(validate_repo_name("bad/name", &[]).is_some());
        assert!(validate_repo_name("bad name", &[]).is_some());
        assert!(validate_repo_name("taken", &["taken"]).is_some());
        assert_eq!(validate_repo_name("my_repo.v1-rc", &["taken"]), None);
    }

    #[test]
    fn default_repo_name_extracts_repo_segment() {
        assert_eq!(default_repo_name_from_github("acme/demo-app"), "demo-app");
        assert_eq!(default_repo_name_from_github("standalone"), "standalone");
    }

    #[test]
    fn onboard_types_deserialize_with_defaults() {
        let gh: OnboardGithubReposResponse = serde_json::from_str(
            r#"{"repos":[{"full_name":"org/app","description":"Main","default_branch":"main"}]}"#,
        )
        .unwrap();
        assert_eq!(gh.repos.len(), 1);
        assert_eq!(gh.repos[0].full_name, "org/app");
        assert_eq!(gh.repos[0].description.as_deref(), Some("Main"));
        assert_eq!(gh.repos[0].default_branch.as_deref(), Some("main"));
        assert_eq!(gh.error, None);

        let gh_err: OnboardGithubReposResponse =
            serde_json::from_str(r#"{"repos":[],"error":"gh auth needed"}"#).unwrap();
        assert!(gh_err.repos.is_empty());
        assert_eq!(gh_err.error.as_deref(), Some("gh auth needed"));

        let asana: OnboardAsanaProjectsResponse =
            serde_json::from_str(r#"{"projects":[{"gid":"123","name":"Roadmap"}]}"#).unwrap();
        assert_eq!(asana.projects.len(), 1);
        assert_eq!(asana.projects[0].gid, "123");
        assert_eq!(asana.projects[0].name, "Roadmap");

        let check: OnboardPathCheck = serde_json::from_str(
            r#"{"exists":true,"is_git":true,"origin":"git@github.com:org/app.git","matches":true}"#,
        )
        .unwrap();
        assert!(check.exists && check.is_git && check.matches);
        assert_eq!(check.origin.as_deref(), Some("git@github.com:org/app.git"));

        let job: OnboardCloneJob = serde_json::from_str(
            r#"{"id":7,"github":"org/app","path":"/tmp/repos/app","status":"running","error":null}"#,
        )
        .unwrap();
        assert_eq!(job.id, 7);
        assert_eq!(job.status, OnboardCloneStatus::Running);
        assert_eq!(job.error, None);

        let unknown_job: OnboardCloneJob =
            serde_json::from_str(r#"{"id":8,"status":"future_status"}"#).unwrap();
        assert_eq!(unknown_job.status, OnboardCloneStatus::Unknown);
    }

    #[test]
    fn config_update_item_serializes_create_only_when_true() {
        let created = ConfigUpdateItem {
            scope: "project.demo".to_string(),
            create: true,
            value: serde_json::json!({"name": "Demo"}),
        };
        let v = serde_json::to_value(&created).unwrap();
        assert_eq!(v["create"], true);

        let updated = ConfigUpdateItem {
            scope: "project.demo".to_string(),
            create: false,
            value: serde_json::json!({"name": "Demo"}),
        };
        let v2 = serde_json::to_value(&updated).unwrap();
        assert!(v2.get("create").is_none());
    }

    #[test]
    fn create_repo_validation_and_payload_builder() {
        assert!(validate_create_repo_name("", &[]).is_some());
        assert!(validate_create_repo_name("-bad", &[]).is_some());
        assert!(validate_create_repo_name("..", &[]).is_some());
        assert!(validate_create_repo_name("repo.git", &[]).is_some());
        assert!(validate_create_repo_name("taken", &["taken"]).is_some());
        assert_eq!(validate_create_repo_name("good_repo-1.2", &["taken"]), None);

        assert_eq!(validate_create_repo_owner(""), None);
        assert_eq!(validate_create_repo_owner("bini59"), None);
        assert!(validate_create_repo_owner("-bad").is_some());
        assert!(validate_create_repo_owner("bad-").is_some());
        assert!(validate_create_repo_owner("bad_owner").is_some());

        assert_eq!(validate_create_repo_description(""), None);
        assert_eq!(validate_create_repo_description("Clean desc"), None);
        assert!(validate_create_repo_description("bad\nline").is_some());
        assert!(validate_create_repo_description(&"a".repeat(351)).is_some());

        let req = build_create_repo_request(" bini59 ", " new-app ", " Desc ", true, true, &[])
            .expect("valid request");
        let val = serde_json::to_value(&req).unwrap();
        assert_eq!(val["name"], "new-app");
        assert_eq!(val["owner"], "bini59");
        assert_eq!(val["description"], "Desc");
        assert_eq!(val["private"], true);
        assert_eq!(val["init_readme"], true);

        let minimal = build_create_repo_request("", "solo", "", false, false, &[]).unwrap();
        let mval = serde_json::to_value(&minimal).unwrap();
        assert!(mval.get("owner").is_none());
        assert!(mval.get("description").is_none());

        assert_eq!(normalize_draft_role(Some("frontend")), "fe");
        assert_eq!(normalize_draft_role(Some("backend")), "be");
        assert_eq!(normalize_draft_role(Some("admin")), "admin");
        assert_eq!(normalize_draft_role(Some("unknown")), "app");

        let owners = extract_owner_suggestions(&[
            OnboardGithubRepo {
                full_name: "zeta/one".to_string(),
                ..Default::default()
            },
            OnboardGithubRepo {
                full_name: "Alpha/two".to_string(),
                ..Default::default()
            },
            OnboardGithubRepo {
                full_name: "alpha/three".to_string(),
                ..Default::default()
            },
        ]);
        assert_eq!(owners, vec!["Alpha", "zeta"]);
    }
}
