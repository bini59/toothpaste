use crate::board::StageTone;
use crate::types::{
    DashboardState, DiffItem, PrState, PullRequest, Release, ReleasePrSummary, ReviewVerdict,
    Stage, StagingDiff, StagingDiffVerdict, Ticket, VersionBump,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub const LIVE_RELEASE_STATUSES: &[&str] = &["requested", "running", "pending", "deploying"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RuleStaging {
    pub branch: String,
    pub pipeline: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RuleProd {
    pub branch: String,
    pub pipeline: Option<String>,
    pub workflow: Option<String>,
    pub release: Option<bool>,
    pub ecs: Option<Value>,
    pub smoke: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DeployRule {
    pub staging: Option<RuleStaging>,
    pub prod: RuleProd,
    pub via: Option<String>,
    pub target: String,
    pub merge: String,
    pub modes: Vec<String>,
    pub train: bool,
    pub version: Option<String>,
    pub preview_label: Option<String>,
    #[serde(rename = "_note")]
    pub note: Option<String>,
}

impl DeployRule {
    pub fn supports_version_bump(&self) -> bool {
        self.prod.release.unwrap_or(false) || self.version.as_deref().is_some_and(|s| !s.is_empty())
    }

    pub fn has_mode(&self, mode: &str) -> bool {
        self.modes.iter().any(|m| m == mode)
    }

    pub fn branch_flow(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(stg) = &self.staging
            && !stg.branch.is_empty()
        {
            out.push(stg.branch.clone());
        }
        if let Some(via) = &self.via
            && !via.is_empty()
        {
            out.push(via.clone());
        }
        if !self.prod.branch.is_empty() {
            out.push(self.prod.branch.clone());
        }
        out
    }

    pub fn verify_text(&self) -> String {
        let p = &self.prod;
        let mut parts: Vec<String> = Vec::new();
        if let Some(pipeline) = p.pipeline.as_deref().filter(|s| !s.is_empty()) {
            parts.push(format!("CodePipeline {pipeline}"));
        } else if let Some(workflow) = p.workflow.as_deref().filter(|s| !s.is_empty()) {
            parts.push(format!("GitHub Actions {workflow}"));
        } else if p.release.unwrap_or(false) {
            parts.push("GitHub Release".to_string());
        } else {
            parts.push("확인 방법 없음".to_string());
        }
        if p.ecs.as_ref().is_some_and(|v| !v.is_null() && v != &Value::Bool(false)) {
            parts.push("ECS 롤아웃".to_string());
        }
        if let Some(smoke) = &p.smoke
            && !smoke.is_empty()
        {
            parts.push(format!("스모크 {}개", smoke.len()));
        }
        parts.join(" + ")
    }

    pub fn direct_plan(&self, pr: &PullRequest, mode: &str) -> String {
        let prod = &self.prod.branch;
        let pr_base = pr.base.as_deref().unwrap_or("");
        let has_version = self.version.as_deref().is_some_and(|s| !s.is_empty());
        let plain = mode == "direct" && pr_base == self.target && !has_version;
        let mut steps: Vec<String> = Vec::new();
        if plain {
            let sq = if self.merge == "squash" { "squash " } else { "" };
            steps.push(format!(
                "PR #{}을 {}에 {}머지",
                pr.number, self.target, sq
            ));
        } else {
            steps.push(format!(
                "{}에서 release 브랜치를 따서 PR #{}의 커밋만 cherry-pick{} → {}에 머지",
                self.target,
                pr.number,
                if has_version { " + 버전 올림" } else { "" },
                self.target
            ));
        }
        if mode == "direct" && !plain && pr_base != self.target && !pr_base.is_empty() {
            steps.push(format!("원래 PR은 {pr_base}에도 머지"));
        }
        if let Some(via) = self.via.as_deref().filter(|s| !s.is_empty()) {
            steps.push(format!(
                "{via} → {prod} 머지{}",
                if has_version {
                    " + 태그·GitHub 릴리스"
                } else {
                    ""
                }
            ));
        }
        steps.push(format!("{}로 반영 확인 → 작업 완료", self.verify_text()));
        steps.join(" → ")
    }
}

pub fn parse_deploy_rules(state: &DashboardState) -> BTreeMap<String, DeployRule> {
    let mut out = BTreeMap::new();
    for (name, val) in &state.meta.rules {
        if let Ok(rule) = serde_json::from_value::<DeployRule>(val.clone()) {
            out.insert(name.clone(), rule);
        }
    }
    out
}

pub fn preview_next_version(current: Option<&str>, bump: VersionBump) -> Option<String> {
    let trimmed = current?.trim();
    let (prefix, rest) = if let Some(r) = trimmed.strip_prefix('v') {
        ("v", r)
    } else {
        ("", trimmed)
    };
    let mut parts = rest.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next()?.parse().ok()?;
    let patch: u64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(match bump {
        VersionBump::Major => format!("{prefix}{}.0.0", major + 1),
        VersionBump::Minor => format!("{prefix}{major}.{}.0", minor + 1),
        VersionBump::Patch => format!("{prefix}{major}.{minor}.{}", patch + 1),
    })
}

pub fn release_bump(rel: &Release) -> Option<VersionBump> {
    if let Some(b) = rel.bump {
        return Some(b);
    }
    let raw = rel.state_json.as_deref()?;
    let parsed: Value = serde_json::from_str(raw).ok()?;
    match parsed.get("bump").and_then(Value::as_str)? {
        "patch" => Some(VersionBump::Patch),
        "minor" => Some(VersionBump::Minor),
        "major" => Some(VersionBump::Major),
        _ => None,
    }
}

pub fn is_live_release(rel: &Release) -> bool {
    LIVE_RELEASE_STATUSES.contains(&rel.status.as_str())
}

pub fn parse_diff_items(items_json: Option<&str>) -> Vec<DiffItem> {
    items_json
        .and_then(|s| serde_json::from_str::<Vec<DiffItem>>(s).ok())
        .unwrap_or_default()
}

pub fn pending_diff_items(diff: &StagingDiff) -> Vec<DiffItem> {
    parse_diff_items(diff.items_json.as_deref())
        .into_iter()
        .filter(|i| !i.live.unwrap_or(false) && i.kind != "merge")
        .collect()
}

pub fn parse_release_prs(prs_json: Option<&str>) -> Vec<ReleasePrSummary> {
    prs_json
        .and_then(|s| serde_json::from_str::<Vec<ReleasePrSummary>>(s).ok())
        .unwrap_or_default()
}

pub fn latest_pr_for_ticket<'a>(state: &'a DashboardState, gid: &str) -> Option<&'a PullRequest> {
    state
        .prs
        .iter()
        .filter(|p| p.ticket_gid == gid)
        .max_by_key(|p| p.number)
}

pub fn live_release_of<'a>(state: &'a DashboardState, gid: &str) -> Option<&'a Release> {
    let needle = format!("\"ticket_gid\": \"{gid}\"");
    let needle_compact = format!("\"ticket_gid\":\"{gid}\"");
    state.releases.iter().find(|r| {
        is_live_release(r)
            && (r.ticket_gid.as_deref() == Some(gid)
                || r.prs_json
                    .as_deref()
                    .is_some_and(|j| j.contains(&needle) || j.contains(&needle_compact)))
    })
}

pub fn release_status_meta(status: &str) -> (&'static str, StageTone) {
    match status {
        "requested" => ("요청됨", StageTone::Info),
        "running" => ("진행 중", StageTone::Info),
        "pending" => ("대기", StageTone::Info),
        "deploying" => ("배포 확인 중", StageTone::Info),
        "done" => ("완료", StageTone::Success),
        "aborted" => ("중단", StageTone::Warning),
        "failed" => ("실패", StageTone::Danger),
        "empty" => ("배포할 것 없음", StageTone::Neutral),
        "cancelled" => ("취소", StageTone::Neutral),
        _ => ("알 수 없음", StageTone::Neutral),
    }
}

pub fn diff_verdict_meta(verdict: &str) -> (&'static str, StageTone) {
    match StagingDiffVerdict::parse(verdict) {
        Some(StagingDiffVerdict::Ready) => ("배포 가능", StageTone::Success),
        Some(StagingDiffVerdict::Building) => ("staging 빌드 중", StageTone::Info),
        Some(StagingDiffVerdict::Broken) => ("staging 빌드 실패", StageTone::Danger),
        Some(StagingDiffVerdict::None) => ("차이 없음", StageTone::Neutral),
        Some(StagingDiffVerdict::Error) => ("비교 실패", StageTone::Danger),
        None => ("알 수 없음", StageTone::Neutral),
    }
}

pub fn note_level_meta(level: &str) -> Option<(&'static str, StageTone)> {
    match level {
        "ok" => Some(("AI: 배포 추천", StageTone::Success)),
        "check" => Some(("AI: 확인 필요", StageTone::Warning)),
        "hold" => Some(("AI: 보류", StageTone::Danger)),
        _ => None,
    }
}

pub fn bump_tone(bump: VersionBump) -> StageTone {
    match bump {
        VersionBump::Patch => StageTone::Neutral,
        VersionBump::Minor => StageTone::Info,
        VersionBump::Major => StageTone::Warning,
    }
}

pub fn release_at_from_state(state: &DashboardState) -> String {
    state
        .meta
        .settings
        .get("release")
        .and_then(|v| v.get("at"))
        .and_then(Value::as_str)
        .unwrap_or("10:00")
        .to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseCandidate {
    pub ticket: Ticket,
    pub pr: PullRequest,
    pub staged: bool,
}

pub fn build_release_candidates(
    state: &DashboardState,
    rules: &BTreeMap<String, DeployRule>,
) -> Vec<ReleaseCandidate> {
    let tickets_by_gid: HashMap<&str, &Ticket> =
        state.tickets.iter().map(|t| (t.gid.as_str(), t)).collect();
    let prs_by_url: HashMap<&str, &PullRequest> =
        state.prs.iter().map(|pr| (pr.url.as_str(), pr)).collect();

    let mut cands: Vec<ReleaseCandidate> = Vec::new();

    for t in &state.tickets {
        if t.completed != 0 || t.milestone_error.is_some() || t.stage != Stage::Reviewed.as_str() {
            continue;
        }
        let Some(pr) = latest_pr_for_ticket(state, &t.gid) else {
            continue;
        };
        let approved = pr.state == PrState::Open.as_str()
            && (rules.contains_key(&pr.repo) || pr.staging_deploy_error.is_some())
            && pr.head_verdict.as_deref() == Some(ReviewVerdict::Approve.as_str());
        if approved {
            cands.push(ReleaseCandidate {
                ticket: t.clone(),
                pr: pr.clone(),
                staged: false,
            });
        }
    }

    for urls in state.staged_pr_urls.values() {
        for url in urls {
            if let Some(pr) = prs_by_url.get(url.as_str())
                && let Some(t) = tickets_by_gid.get(pr.ticket_gid.as_str())
            {
                cands.push(ReleaseCandidate {
                    ticket: (*t).clone(),
                    pr: (*pr).clone(),
                    staged: true,
                });
            }
        }
    }

    cands.sort_by(|a, b| {
        a.staged
            .cmp(&b.staged)
            .then_with(|| a.pr.repo.cmp(&b.pr.repo))
            .then_with(|| b.pr.number.cmp(&a.pr.number))
    });
    cands
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_next_version_handles_v_prefix_and_bumps() {
        assert_eq!(
            preview_next_version(Some("1.2.3"), VersionBump::Patch).as_deref(),
            Some("1.2.4")
        );
        assert_eq!(
            preview_next_version(Some("v1.2.3"), VersionBump::Minor).as_deref(),
            Some("v1.3.0")
        );
        assert_eq!(
            preview_next_version(Some("v1.2.3"), VersionBump::Major).as_deref(),
            Some("v2.0.0")
        );
        assert_eq!(preview_next_version(Some("invalid"), VersionBump::Patch), None);
        assert_eq!(preview_next_version(None, VersionBump::Patch), None);
    }

    #[test]
    fn release_bump_reads_direct_field_or_state_json_fallback() {
        let r1 = Release {
            bump: Some(VersionBump::Minor),
            ..Default::default()
        };
        assert_eq!(release_bump(&r1), Some(VersionBump::Minor));

        let r2 = Release {
            bump: None,
            state_json: Some(r#"{"bump":"major"}"#.to_string()),
            ..Default::default()
        };
        assert_eq!(release_bump(&r2), Some(VersionBump::Major));

        let r3 = Release::default();
        assert_eq!(release_bump(&r3), None);
    }

    #[test]
    fn deploy_rule_supports_version_bump_and_direct_plan() {
        let rule = DeployRule {
            staging: Some(RuleStaging {
                branch: "staging".to_string(),
                pipeline: Some("stg-pipe".to_string()),
            }),
            prod: RuleProd {
                branch: "main".to_string(),
                release: Some(true),
                ..Default::default()
            },
            via: None,
            target: "main".to_string(),
            merge: "squash".to_string(),
            modes: vec!["staging".into(), "direct".into(), "promote".into(), "all".into()],
            train: true,
            version: None,
            preview_label: None,
            note: None,
        };
        assert!(rule.supports_version_bump());
        assert_eq!(rule.branch_flow(), vec!["staging", "main"]);
        assert_eq!(rule.verify_text(), "GitHub Release");

        let pr = PullRequest {
            number: 42,
            base: Some("staging".to_string()),
            ..Default::default()
        };
        let plan = rule.direct_plan(&pr, "direct");
        assert!(plan.contains("PR #42"));
        assert!(plan.contains("cherry-pick"));
        assert!(plan.contains("staging에도 머지"));
    }
}
