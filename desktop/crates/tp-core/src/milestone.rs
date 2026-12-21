use crate::board::{
    BLOCKED_STAGES, StageTone, is_milestone_ticket, milestone_repo, project_label,
    ticket_in_project,
};
use crate::types::{DashboardState, Project, Run, RunState, Stage, Ticket};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MilestoneColumnId {
    Waiting,
    InProgress,
    Blocked,
    Reviewing,
    Landed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MilestoneColumnSpec {
    pub id: MilestoneColumnId,
    pub title: &'static str,
    pub stages: &'static [&'static str],
}

/// 5-column milestone subtask board (mirrors `web/src/lib.ts` `MILESTONE_COLS`).
pub const MILESTONE_COLUMNS: &[MilestoneColumnSpec] = &[
    MilestoneColumnSpec {
        id: MilestoneColumnId::Waiting,
        title: "대기",
        stages: &[
            "conflict",
            "rework",
            "queued",
            "needs_repo",
            "unmapped",
            "waiting_dep",
            "collecting",
            "open",
        ],
    },
    MilestoneColumnSpec {
        id: MilestoneColumnId::InProgress,
        title: "작업 중",
        stages: &["dispatched", "in_progress"],
    },
    MilestoneColumnSpec {
        id: MilestoneColumnId::Blocked,
        title: "막힘",
        stages: BLOCKED_STAGES,
    },
    MilestoneColumnSpec {
        id: MilestoneColumnId::Reviewing,
        title: "리뷰 중",
        stages: &["agent_done", "pr_open", "reviewed", "approving"],
    },
    MilestoneColumnSpec {
        id: MilestoneColumnId::Landed,
        title: "반영 완료",
        stages: &[
            "milestone",
            "deploying",
            "staged",
            "merged",
            "done",
            "closed",
            "skipped",
        ],
    },
];

const MS_FINISHED_STAGES: &[&str] = &[
    "milestone",
    "done",
    "closed",
    "skipped",
    "staged",
    "merged",
    "deploying",
];

pub fn milestone_column_index(stage: &str) -> Option<usize> {
    MILESTONE_COLUMNS
        .iter()
        .position(|c| c.stages.contains(&stage))
}

pub fn milestone_branch(gid: &str) -> String {
    if gid.starts_with("gh:") {
        let mut sanitized = String::with_capacity(gid.len());
        for ch in gid.chars() {
            if matches!(ch, ':' | '/' | '#') {
                sanitized.push('-');
            } else {
                sanitized.push(ch);
            }
        }
        format!("milestone/{}", sanitized.replace("..", "+"))
    } else {
        format!("milestone/{}", gid.strip_prefix("notion:").unwrap_or(gid))
    }
}

pub fn short_milestone_repo(gid: &str) -> &str {
    let repo = milestone_repo(gid);
    repo.rsplit('_')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(repo)
}

fn is_ms_terminal(stage: &str) -> bool {
    stage == "done" || stage == "closed"
}

fn is_subtask_terminal(stage: &str) -> bool {
    stage == "done" || stage == "closed" || stage == "skipped"
}

#[derive(Debug, Clone, PartialEq)]
pub struct MilestoneData {
    pub gid: String,
    pub name: String,
    pub url: Option<String>,
    pub project: Option<String>,
    pub branch: String,
    pub subtasks: Vec<Ticket>,
    pub ms: Vec<Ticket>,
    pub column_counts: [usize; 5],
    pub finished: bool,
    pub busy_subtasks_count: usize,
    pub done_at: Option<String>,
    pub has_open_ms: bool,
}

impl MilestoneData {
    pub fn total_subtasks(&self) -> usize {
        self.subtasks.len()
    }

    pub fn landed_subtasks(&self) -> usize {
        self.column_counts[4]
    }

    pub fn progress_ratio(&self) -> f32 {
        let total = self.subtasks.len();
        if total == 0 {
            0.0
        } else {
            self.column_counts[4] as f32 / total as f32
        }
    }

    pub fn is_visible(&self) -> bool {
        !self.subtasks.is_empty() || !self.ms.is_empty()
    }

    pub fn open_ms_tickets(&self) -> Vec<&Ticket> {
        self.ms
            .iter()
            .filter(|t| t.completed == 0 && t.stage != "closed")
            .collect()
    }

    pub fn subtasks_for_column(&self, col_idx: usize) -> Vec<&Ticket> {
        let Some(spec) = MILESTONE_COLUMNS.get(col_idx) else {
            return Vec::new();
        };
        let mut items: Vec<&Ticket> = self
            .subtasks
            .iter()
            .filter(|t| spec.stages.contains(&t.stage.as_str()))
            .collect();
        items.sort_by(|a, b| {
            a.name.cmp(&b.name).then_with(|| {
                let da = a.due_on.as_deref().unwrap_or("9999");
                let db = b.due_on.as_deref().unwrap_or("9999");
                da.cmp(db)
            })
        });
        items
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MilestonesSnapshot {
    pub projects: Vec<String>,
    pub selected_project: Option<String>,
    pub active: Vec<MilestoneData>,
    pub finished: Vec<MilestoneData>,
    pub milestone_tag: String,
}

pub fn milestone_tag_from_state(state: &DashboardState) -> String {
    state
        .meta
        .settings
        .get("milestone_tag")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("tp-milestone")
        .to_string()
}

pub fn extract_milestones(state: &DashboardState) -> Vec<MilestoneData> {
    let tag = milestone_tag_from_state(state).to_ascii_lowercase();
    let mut ids: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for t in &state.tickets {
        if let Some(parent_gid) = t.parent_gid.as_deref()
            && (is_milestone_ticket(&t.gid) || t.in_milestone.unwrap_or(0) != 0)
        {
            if seen.insert(parent_gid.to_string()) {
                ids.push(parent_gid.to_string());
            }
        } else if !t.gid.starts_with("notion:")
            && let Some(tags_raw) = t.tags.as_deref()
            && let Ok(tags) = serde_json::from_str::<Vec<String>>(tags_raw)
            && tags.iter().any(|x| x.to_ascii_lowercase() == tag)
            && seen.insert(t.gid.clone())
        {
            ids.push(t.gid.clone());
        }
    }

    let mut run_by: HashMap<&str, Vec<&Run>> = HashMap::new();
    for run in &state.runs {
        run_by.entry(run.ticket_gid.as_str()).or_default().push(run);
    }

    ids.into_iter()
        .map(|gid| {
            let parent = state.tickets.iter().find(|t| t.gid == gid);
            let kids: Vec<&Ticket> = state
                .tickets
                .iter()
                .filter(|t| t.parent_gid.as_deref() == Some(gid.as_str()))
                .collect();
            let linked = kids.iter().find(|k| k.parent_url.is_some()).copied();
            let name = parent
                .map(|p| p.name.clone())
                .or_else(|| linked.and_then(|k| k.parent_name.clone()))
                .or_else(|| kids.first().and_then(|k| k.parent_name.clone()))
                .unwrap_or_else(|| gid.clone());
            let url = parent
                .and_then(|p| (!p.url.trim().is_empty()).then(|| p.url.clone()))
                .or_else(|| linked.and_then(|k| k.parent_url.clone()))
                .or_else(|| {
                    kids.iter()
                        .find(|k| is_milestone_ticket(&k.gid))
                        .and_then(|k| (!k.url.trim().is_empty()).then(|| k.url.clone()))
                });
            let project = parent
                .and_then(|p| p.project_name.clone())
                .or_else(|| kids.first().and_then(|k| k.project_name.clone()));

            let subtasks: Vec<Ticket> = kids
                .iter()
                .filter(|k| {
                    !is_milestone_ticket(&k.gid)
                        && (!k.gid.starts_with("gh:") || k.in_milestone.unwrap_or(0) != 0)
                })
                .map(|k| (*k).clone())
                .collect();

            let mut ms: Vec<Ticket> = kids
                .iter()
                .filter(|k| is_milestone_ticket(&k.gid))
                .map(|k| (*k).clone())
                .collect();
            ms.sort_by(|a, b| a.gid.cmp(&b.gid));

            let mut column_counts = [0usize; 5];
            for st in &subtasks {
                if let Some(idx) = milestone_column_index(&st.stage) {
                    column_counts[idx] += 1;
                }
            }

            let finished = (!ms.is_empty() || !subtasks.is_empty())
                && ms.iter().all(|t| is_ms_terminal(&t.stage))
                && subtasks.iter().all(|t| is_subtask_terminal(&t.stage));

            let busy_subtasks_count = subtasks
                .iter()
                .filter(|t| {
                    let latest_run = run_by
                        .get(t.gid.as_str())
                        .and_then(|runs| runs.last().copied());
                    let tracked = (t.has_tag != 0 && t.assigned != 0)
                        || ((t.gid.starts_with("notion:") || t.gid.starts_with("gh:"))
                            && latest_run
                                .is_some_and(|r| r.state.as_deref() != Some(RunState::Abandoned.as_str())));
                    tracked
                        && t.completed == 0
                        && !MS_FINISHED_STAGES.contains(&t.stage.as_str())
                })
                .count();

            let open_ms: Vec<&Ticket> = ms
                .iter()
                .filter(|t| t.completed == 0 && t.stage != Stage::Closed.as_str())
                .collect();
            let has_open_ms = !open_ms.is_empty();
            let done_at = open_ms.iter().find_map(|t| t.ms_done_at.clone());

            let branch = milestone_branch(&gid);

            MilestoneData {
                gid,
                name,
                url,
                project,
                branch,
                subtasks,
                ms,
                column_counts,
                finished,
                busy_subtasks_count,
                done_at,
                has_open_ms,
            }
        })
        .collect()
}

pub fn build_milestones_snapshot(
    state: &DashboardState,
    project_filter: Option<&str>,
    scoped_project: Option<&Project>,
) -> MilestonesSnapshot {
    let all_visible: Vec<MilestoneData> = extract_milestones(state)
        .into_iter()
        .filter(MilestoneData::is_visible)
        .collect();

    let mut project_set = BTreeSet::new();
    for m in &all_visible {
        project_set.insert(project_label(m.project.as_deref()));
    }
    let projects: Vec<String> = project_set.into_iter().collect();

    let selected_project = if scoped_project.is_some() {
        None
    } else {
        project_filter
            .filter(|p| projects.iter().any(|x| x == p))
            .map(str::to_string)
    };

    let filtered: Vec<MilestoneData> = all_visible
        .into_iter()
        .filter(|m| {
            if let Some(proj) = scoped_project {
                m.ms.iter()
                    .chain(m.subtasks.iter())
                    .any(|t| ticket_in_project(state, t, proj))
                    || state
                        .tickets
                        .iter()
                        .any(|t| t.gid == m.gid && ticket_in_project(state, t, proj))
            } else if let Some(sel) = selected_project.as_deref() {
                project_label(m.project.as_deref()) == sel
            } else {
                true
            }
        })
        .collect();

    let mut active: Vec<MilestoneData> = Vec::new();
    let mut finished: Vec<MilestoneData> = Vec::new();
    for m in filtered {
        if m.finished {
            finished.push(m);
        } else {
            active.push(m);
        }
    }
    active.sort_by(|a, b| a.name.cmp(&b.name));
    finished.sort_by(|a, b| a.name.cmp(&b.name));

    MilestonesSnapshot {
        projects,
        selected_project,
        active,
        finished,
        milestone_tag: milestone_tag_from_state(state),
    }
}

pub fn find_milestone(state: &DashboardState, gid: &str) -> Option<MilestoneData> {
    extract_milestones(state)
        .into_iter()
        .find(|m| m.gid == gid)
}

pub fn milestone_column_tone(id: MilestoneColumnId) -> StageTone {
    match id {
        MilestoneColumnId::Waiting => StageTone::Neutral,
        MilestoneColumnId::InProgress => StageTone::Primary,
        MilestoneColumnId::Blocked => StageTone::Danger,
        MilestoneColumnId::Reviewing => StageTone::Warning,
        MilestoneColumnId::Landed => StageTone::Success,
    }
}

pub fn dev_server_url_for_base(base_url: Option<&str>, port: u16) -> String {
    let host = base_url
        .and_then(|raw| url::Url::parse(raw).ok())
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "127.0.0.1".to_string());
    format!("http://{host}:{port}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_ticket(gid: &str, name: &str, stage: &str) -> Ticket {
        Ticket {
            gid: gid.to_string(),
            key: gid.to_string(),
            name: name.to_string(),
            stage: stage.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn milestone_branch_formats_github_notion_and_asana_gids() {
        assert_eq!(
            milestone_branch("gh:acme/app#406"),
            "milestone/gh-acme-app-406"
        );
        assert_eq!(
            milestone_branch("notion:abc-123"),
            "milestone/abc-123"
        );
        assert_eq!(milestone_branch("120001"), "milestone/120001");
    }

    #[test]
    fn extract_and_snapshot_splits_active_and_finished_and_counts_busy_subtasks() {
        let mut state = DashboardState::default();
        // Active milestone
        let mut parent_a = mk_ticket("gh:org/repo#10", "Alpha Milestone", "open");
        parent_a.project_name = Some("ProjA".to_string());
        let mut ms_a = mk_ticket("ms:gh:org/repo#10:app_web", "Alpha (app_web)", "collecting");
        ms_a.parent_gid = Some("gh:org/repo#10".to_string());
        ms_a.project_name = Some("ProjA".to_string());
        let mut sub_a1 = mk_ticket("gh:org/repo#11", "Sub 1", "in_progress");
        sub_a1.parent_gid = Some("gh:org/repo#10".to_string());
        sub_a1.in_milestone = Some(1);
        sub_a1.has_tag = 1;
        sub_a1.assigned = 1;
        let mut sub_a2 = mk_ticket("gh:org/repo#12", "Sub 2", "milestone");
        sub_a2.parent_gid = Some("gh:org/repo#10".to_string());
        sub_a2.in_milestone = Some(1);

        // Finished milestone
        let mut parent_b = mk_ticket("12345", "Beta Milestone", "done");
        parent_b.project_name = Some("ProjB".to_string());
        parent_b.tags = Some(r#"["tp-milestone"]"#.to_string());
        let mut ms_b = mk_ticket("ms:12345:api", "Beta (api)", "done");
        ms_b.parent_gid = Some("12345".to_string());
        ms_b.completed = 1;
        let mut sub_b1 = mk_ticket("12346", "Sub B1", "done");
        sub_b1.parent_gid = Some("12345".to_string());
        sub_b1.in_milestone = Some(1);
        sub_b1.completed = 1;

        state.tickets = vec![parent_a, ms_a, sub_a1, sub_a2, parent_b, ms_b, sub_b1];

        let snap = build_milestones_snapshot(&state, None, None);
        assert_eq!(snap.active.len(), 1);
        assert_eq!(snap.finished.len(), 1);
        assert_eq!(snap.active[0].gid, "gh:org/repo#10");
        assert_eq!(snap.active[0].column_counts, [0, 1, 0, 0, 1]);
        assert_eq!(snap.active[0].busy_subtasks_count, 1);
        assert!(snap.active[0].has_open_ms);
        assert_eq!(snap.finished[0].gid, "12345");
        assert!(!snap.finished[0].has_open_ms);

        // Filter by project
        let filtered = build_milestones_snapshot(&state, Some("ProjB"), None);
        assert!(filtered.active.is_empty());
        assert_eq!(filtered.finished.len(), 1);
    }
}
