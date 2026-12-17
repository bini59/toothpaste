use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const ONBOARD_REPO_ROLES: [&str; 4] = ["fe", "be", "admin", "app"];
pub const ONBOARD_UNSORTED_PROJECT_ID: &str = "unsorted";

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
}
