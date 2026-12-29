use crate::types::{
    ACTIVE_RUN_STAGES, DashboardState, Project, PullRequest, ReviewVerdict, Run, Stage, Ticket,
    is_run_paused,
};
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Percent-encode a single path segment for web hash routes (mirrors JS `encodeURIComponent`).
pub fn encode_hash_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Percent-decode a single path segment from web hash routes (mirrors JS `decodeURIComponent`).
pub fn decode_hash_segment(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| segment.to_string())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub const DONE_KEEP_DAYS: i64 = 7;

pub const PENDING_STAGES: &[&str] = &["queued", "needs_repo", "unmapped", "waiting_dep"];
pub const BLOCKED_STAGES: &[&str] = &["blocked", "milestone_error", "needs_staging"];
pub const DROPPABLE_STAGES: &[&str] = &[
    "conflict",
    "rework",
    "dispatched",
    "in_progress",
    "blocked",
    "agent_done",
    "pr_open",
    "reviewed",
    "approving",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StageTone {
    Neutral,
    Primary,
    Info,
    Success,
    Warning,
    Danger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoardColumnId {
    Waiting,
    InProgress,
    Blocked,
    ReviewWait,
    Reviewed,
    DeployWait,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoardColumnSpec {
    pub id: BoardColumnId,
    pub title: &'static str,
    pub stages: &'static [&'static str],
}

pub const BOARD_COLUMNS: &[BoardColumnSpec] = &[
    BoardColumnSpec {
        id: BoardColumnId::Waiting,
        title: "대기",
        stages: &[
            "conflict",
            "rework",
            "queued",
            "needs_repo",
            "unmapped",
            "waiting_dep",
            "ms_hold",
        ],
    },
    BoardColumnSpec {
        id: BoardColumnId::InProgress,
        title: "작업 중",
        stages: &["collecting", "dispatched", "in_progress"],
    },
    BoardColumnSpec {
        id: BoardColumnId::Blocked,
        title: "막힘",
        stages: BLOCKED_STAGES,
    },
    BoardColumnSpec {
        id: BoardColumnId::ReviewWait,
        title: "PR / 리뷰 대기",
        stages: &["agent_done", "pr_open"],
    },
    BoardColumnSpec {
        id: BoardColumnId::Reviewed,
        title: "리뷰 완료",
        stages: &["reviewed", "approving"],
    },
    BoardColumnSpec {
        id: BoardColumnId::DeployWait,
        title: "배포 대기",
        stages: &["milestone", "deploying", "staged", "merged"],
    },
    BoardColumnSpec {
        id: BoardColumnId::Done,
        title: "완료",
        stages: &["done", "closed"],
    },
];

pub fn stage_meta(stage: &str) -> (&'static str, StageTone) {
    match Stage::parse(stage) {
        Some(Stage::Conflict) => ("충돌 대기", StageTone::Danger),
        Some(Stage::Rework) => ("수정 대기", StageTone::Warning),
        Some(Stage::Queued) => ("투입 대기", StageTone::Info),
        Some(Stage::NeedsRepo) => ("레포 선택 필요", StageTone::Warning),
        Some(Stage::Unmapped) => ("매핑 없음", StageTone::Warning),
        Some(Stage::WaitingDep) => ("선행 작업 대기", StageTone::Warning),
        Some(Stage::MsHold) => ("작업 완료 대기", StageTone::Warning),
        Some(Stage::Collecting) => ("하위작업 진행 중", StageTone::Info),
        Some(Stage::Dispatched) => ("투입됨", StageTone::Info),
        Some(Stage::InProgress) => ("작업 중", StageTone::Info),
        Some(Stage::Blocked) => ("막힘", StageTone::Danger),
        Some(Stage::MilestoneError) => ("마일스톤 연결 확인", StageTone::Danger),
        Some(Stage::NeedsStaging) => ("staging 설정 필요", StageTone::Danger),
        Some(Stage::AgentDone) => ("에이전트 완료", StageTone::Success),
        Some(Stage::PrOpen) => ("리뷰 대기", StageTone::Info),
        Some(Stage::Reviewed) => ("리뷰 완료", StageTone::Success),
        Some(Stage::Approving) => ("staging 머지 중", StageTone::Info),
        Some(Stage::Milestone) => ("마일스톤에 합침", StageTone::Success),
        Some(Stage::Deploying) => ("배포 중", StageTone::Info),
        Some(Stage::Staged) => ("배포 대기", StageTone::Info),
        Some(Stage::Merged) => ("배포 대기", StageTone::Info),
        Some(Stage::Done) => ("완료", StageTone::Success),
        Some(Stage::Closed) => ("닫힘", StageTone::Neutral),
        Some(Stage::Skipped) => ("건너뜀", StageTone::Neutral),
        Some(Stage::Open) => ("미투입", StageTone::Neutral),
        None => ("알 수 없음", StageTone::Neutral),
    }
}

pub fn review_verdict_meta(verdict: ReviewVerdict) -> (&'static str, StageTone) {
    match verdict {
        ReviewVerdict::Approve => ("괜찮음", StageTone::Success),
        ReviewVerdict::Changes => ("수정 필요", StageTone::Warning),
        ReviewVerdict::Blocked => ("막힘", StageTone::Danger),
    }
}

pub fn verdict_meta(verdict: &str) -> Option<(&'static str, StageTone)> {
    ReviewVerdict::parse(verdict).map(review_verdict_meta)
}

pub fn is_milestone_ticket(gid: &str) -> bool {
    gid.starts_with("ms:")
}

pub fn milestone_repo(gid: &str) -> &str {
    match gid.rfind(':') {
        Some(idx) => &gid[idx + 1..],
        None => gid,
    }
}

pub fn on_board(ticket: &Ticket) -> bool {
    ticket.stage == "needs_staging"
        || ticket.milestone_kind_blocked.unwrap_or(false)
        || !(ticket.in_milestone.unwrap_or(0) != 0 && ticket.parent_gid.is_some())
}

pub fn project_label(project_name: Option<&str>) -> String {
    project_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("(없음)")
        .to_string()
}

pub fn is_overdue(due_on: Option<&str>, now: DateTime<Utc>) -> bool {
    let Some(due) = due_on.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let today = now.format("%Y-%m-%d").to_string();
    due < today.as_str()
}

pub fn is_stale_done(ticket: &Ticket, now: DateTime<Utc>) -> bool {
    if ticket.stage != "done" && ticket.stage != "closed" {
        return false;
    }
    let Some(done_at) = ticket.done_at.as_deref() else {
        return false;
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(done_at) else {
        return false;
    };
    now.signed_duration_since(parsed.with_timezone(&Utc)) > Duration::days(DONE_KEEP_DAYS)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoBadge {
    pub repo: String,
    pub label: String,
}

fn short_repo(repo: &str) -> &str {
    repo.rsplit('_')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(repo)
}

pub fn format_repo_badges(repos: &[String]) -> Vec<RepoBadge> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for repo in repos {
        *counts.entry(short_repo(repo)).or_insert(0) += 1;
    }
    repos
        .iter()
        .map(|repo| {
            let short = short_repo(repo);
            let label = if counts.get(short).copied().unwrap_or(0) > 1 {
                repo.clone()
            } else {
                short.to_string()
            };
            RepoBadge {
                repo: repo.clone(),
                label,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoardMilestoneGroup {
    pub parent_gid: String,
    pub stage: String,
    pub title: String,
    pub key: String,
    pub url: Option<String>,
    pub due_on: Option<String>,
    pub project_name: Option<String>,
    pub repos: Vec<String>,
    pub repo_badges: Vec<RepoBadge>,
    pub tickets: Vec<Ticket>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BoardItem {
    Ticket(Box<Ticket>),
    Milestone(Box<BoardMilestoneGroup>),
}

impl BoardItem {
    pub fn key(&self) -> String {
        match self {
            Self::Ticket(t) => t.gid.clone(),
            Self::Milestone(g) => format!("ms-group:{}:{}", g.parent_gid, g.stage),
        }
    }

    pub fn stage(&self) -> &str {
        match self {
            Self::Ticket(t) => &t.stage,
            Self::Milestone(g) => &g.stage,
        }
    }

    pub fn due_on(&self) -> Option<&str> {
        match self {
            Self::Ticket(t) => t.due_on.as_deref(),
            Self::Milestone(g) => g.due_on.as_deref(),
        }
    }

    pub fn project_name(&self) -> Option<&str> {
        match self {
            Self::Ticket(t) => t.project_name.as_deref(),
            Self::Milestone(g) => g.project_name.as_deref(),
        }
    }
}

pub fn group_board_tickets(state: &DashboardState, rows: &[&Ticket]) -> Vec<BoardItem> {
    enum Entry {
        Ticket(Box<Ticket>),
        Group {
            parent_gid: String,
            stage: String,
            tickets: Vec<Ticket>,
        },
    }

    let mut entries: Vec<Entry> = Vec::new();
    let mut group_indices: HashMap<(String, String), usize> = HashMap::new();

    for ticket in rows {
        if is_milestone_ticket(&ticket.gid)
            && let Some(parent_gid) = ticket.parent_gid.as_deref()
            && (ticket.stage == "collecting" || ticket.stage == "ms_hold")
        {
            let key = (parent_gid.to_string(), ticket.stage.clone());
            if let Some(&idx) = group_indices.get(&key) {
                if let Entry::Group { tickets, .. } = &mut entries[idx] {
                    tickets.push((*ticket).clone());
                }
            } else {
                let idx = entries.len();
                group_indices.insert(key, idx);
                entries.push(Entry::Group {
                    parent_gid: parent_gid.to_string(),
                    stage: ticket.stage.clone(),
                    tickets: vec![(*ticket).clone()],
                });
            }
        } else {
            entries.push(Entry::Ticket(Box::new((*ticket).clone())));
        }
    }

    entries
        .into_iter()
        .map(|entry| match entry {
            Entry::Ticket(t) => BoardItem::Ticket(t),
            Entry::Group {
                parent_gid,
                stage,
                mut tickets,
            } => {
                tickets.sort_by(|a, b| a.gid.cmp(&b.gid));
                let repos: Vec<String> = tickets
                    .iter()
                    .map(|mt| {
                        mt.repo_override
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| milestone_repo(&mt.gid))
                            .to_string()
                    })
                    .filter(|s| !s.is_empty())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let repo_badges = format_repo_badges(&repos);

                let parent = state.tickets.iter().find(|x| x.gid == parent_gid);
                let title = parent
                    .map(|p| p.name.clone())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        tickets
                            .iter()
                            .find_map(|x| x.parent_name.clone().filter(|s| !s.is_empty()))
                    })
                    .or_else(|| {
                        state.tickets.iter().find_map(|x| {
                            (x.parent_gid.as_deref() == Some(parent_gid.as_str()))
                                .then(|| x.parent_name.clone())
                                .flatten()
                                .filter(|s| !s.is_empty())
                        })
                    })
                    .or_else(|| tickets.first().map(|x| x.name.clone()))
                    .unwrap_or_else(|| parent_gid.clone());

                let url = parent
                    .map(|p| p.url.clone())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        tickets
                            .iter()
                            .find_map(|x| x.parent_url.clone().filter(|s| !s.is_empty()))
                    })
                    .or_else(|| {
                        state.tickets.iter().find_map(|x| {
                            (x.parent_gid.as_deref() == Some(parent_gid.as_str()))
                                .then(|| x.parent_url.clone())
                                .flatten()
                                .filter(|s| !s.is_empty())
                        })
                    })
                    .or_else(|| {
                        tickets
                            .iter()
                            .find_map(|x| (!x.url.is_empty()).then(|| x.url.clone()))
                    });

                let key = parent
                    .map(|p| p.key.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "마일스톤".to_string());

                let mut due_candidates: Vec<String> = Vec::new();
                if let Some(d) = parent
                    .and_then(|p| p.due_on.clone())
                    .filter(|s| !s.is_empty())
                {
                    due_candidates.push(d);
                }
                for t in &tickets {
                    if let Some(d) = t.due_on.clone().filter(|s| !s.is_empty()) {
                        due_candidates.push(d);
                    }
                }
                due_candidates.sort();
                let due_on = due_candidates.into_iter().next();

                let project_name = tickets
                    .iter()
                    .find_map(|x| x.project_name.clone().filter(|s| !s.is_empty()))
                    .or_else(|| {
                        parent
                            .and_then(|p| p.project_name.clone())
                            .filter(|s| !s.is_empty())
                    });

                BoardItem::Milestone(Box::new(BoardMilestoneGroup {
                    parent_gid,
                    stage,
                    title,
                    key,
                    url,
                    due_on,
                    project_name,
                    repos,
                    repo_badges,
                    tickets,
                }))
            }
        })
        .collect()
}

pub fn available_board_projects(state: &DashboardState) -> Vec<String> {
    let mut set = BTreeSet::new();
    for t in &state.tickets {
        let is_open_assigned = t.completed == 0 && t.assigned != 0;
        let is_tracked = t.stage != "open";
        if is_open_assigned || is_tracked {
            set.insert(project_label(t.project_name.as_deref()));
        }
    }
    set.into_iter().collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoardColumnData {
    pub id: BoardColumnId,
    pub title: &'static str,
    pub items: Vec<BoardItem>,
    pub summary_count: usize,
    pub hidden_done_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoardSummary {
    pub incoming_open: usize,
    pub blocked: usize,
    pub overdue: usize,
    pub tracked_total: usize,
    pub hidden_milestone_subtasks: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoardSnapshot {
    pub projects: Vec<String>,
    pub selected_project: Option<String>,
    pub summary: BoardSummary,
    pub columns: Vec<BoardColumnData>,
    pub has_any_tracked_tickets: bool,
}

fn sort_priority(stage: &str) -> u8 {
    match stage {
        "conflict" => 2,
        "rework" => 1,
        _ => 0,
    }
}

pub fn ticket_repos(state: &DashboardState, ticket: &Ticket) -> Vec<String> {
    if let Some(ov) = ticket
        .repo_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return vec![ov.to_string()];
    }
    let mapped: Vec<String> = ticket
        .project_gid
        .as_deref()
        .filter(|g| !g.is_empty())
        .map(|pgid| {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for m in &state.project_map {
                if m.project_gid.as_deref() == Some(pgid)
                    && let Some(repo) = m.repo.as_deref().filter(|r| !r.is_empty())
                    && seen.insert(repo.to_string())
                {
                    out.push(repo.to_string());
                }
            }
            out
        })
        .unwrap_or_default();
    if mapped.len() == 1 || ticket.stage == "needs_repo" {
        return mapped;
    }
    let mut used_seen = HashSet::new();
    let mut used = Vec::new();
    for run in &state.runs {
        if run.ticket_gid == ticket.gid
            && !run.repo.is_empty()
            && used_seen.insert(run.repo.clone())
        {
            used.push(run.repo.clone());
        }
    }
    for pr in &state.prs {
        if pr.ticket_gid == ticket.gid && !pr.repo.is_empty() && used_seen.insert(pr.repo.clone()) {
            used.push(pr.repo.clone());
        }
    }
    if !used.is_empty() {
        return used;
    }
    if !mapped.is_empty() {
        return mapped;
    }
    if is_milestone_ticket(&ticket.gid) {
        let r = milestone_repo(&ticket.gid);
        if !r.is_empty() {
            return vec![r.to_string()];
        }
    }
    Vec::new()
}

/// Mirror of web `inProject(s, I, t, p)`:
/// a ticket whose `project_gid` is mapped in `project_map` belongs only to those mapped project IDs;
/// otherwise it belongs to any project containing one of the ticket's repos.
pub fn ticket_in_project(state: &DashboardState, ticket: &Ticket, project: &Project) -> bool {
    if let Some(pgid) = ticket.project_gid.as_deref().filter(|g| !g.is_empty()) {
        let owners: Vec<&str> = state
            .project_map
            .iter()
            .filter(|m| m.project_gid.as_deref() == Some(pgid))
            .map(|m| m.project_id.as_str())
            .collect();
        if !owners.is_empty() {
            return owners.contains(&project.id.as_str());
        }
    }
    let project_repos: HashSet<&str> = project.repos.iter().map(|r| r.name.as_str()).collect();
    if project_repos.is_empty() {
        return false;
    }
    ticket_repos(state, ticket)
        .iter()
        .any(|r| project_repos.contains(r.as_str()))
}

pub fn build_board_snapshot(
    state: &DashboardState,
    project_filter: Option<&str>,
    now: DateTime<Utc>,
) -> BoardSnapshot {
    let projects = available_board_projects(state);
    let selected_project = project_filter
        .map(str::trim)
        .filter(|p| !p.is_empty() && projects.iter().any(|cand| cand == p))
        .map(str::to_string);

    let sel_ref = selected_project.clone();
    let has_any_tracked_tickets = state.tickets.iter().any(|t| t.stage != "open");
    build_board_snapshot_inner(
        state,
        projects,
        selected_project,
        has_any_tracked_tickets,
        now,
        |t| match sel_ref.as_deref() {
            None => true,
            Some(sel) => project_label(t.project_name.as_deref()) == sel,
        },
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenDoneTicketsLink {
    pub project_id: String,
    pub hidden_count: usize,
    pub summary_text: String,
    pub link_label: &'static str,
}

/// Build the footer link metadata for stale-done tickets hidden in a project board column.
/// Returns `Some` only when `col.hidden_done_count > 0` and a scoped project with a non-empty id is active.
pub fn board_hidden_done_link(
    col: &BoardColumnData,
    scoped_project: Option<&Project>,
) -> Option<HiddenDoneTicketsLink> {
    let project = scoped_project?;
    let project_id = project.id.trim();
    if col.hidden_done_count == 0 || project_id.is_empty() {
        return None;
    }
    Some(HiddenDoneTicketsLink {
        project_id: project_id.to_string(),
        hidden_count: col.hidden_done_count,
        summary_text: format!("{DONE_KEEP_DAYS}일 지난 완료 {}개 숨김", col.hidden_done_count),
        link_label: "전체 티켓에서 보기 →",
    })
}

pub fn build_project_board_snapshot(
    state: &DashboardState,
    project: &Project,
    now: DateTime<Utc>,
) -> BoardSnapshot {
    let has_any_tracked_tickets = state
        .tickets
        .iter()
        .any(|t| ticket_in_project(state, t, project) && t.stage != "open");
    build_board_snapshot_inner(
        state,
        Vec::new(),
        Some(project.name.clone()),
        has_any_tracked_tickets,
        now,
        |t| ticket_in_project(state, t, project),
    )
}

fn build_board_snapshot_inner<F>(
    state: &DashboardState,
    projects: Vec<String>,
    selected_project: Option<String>,
    has_any_tracked_tickets: bool,
    now: DateTime<Utc>,
    matches_project: F,
) -> BoardSnapshot
where
    F: Fn(&Ticket) -> bool,
{

    let board_tickets: Vec<&Ticket> = state
        .tickets
        .iter()
        .filter(|t| matches_project(t) && on_board(t))
        .collect();

    let hidden_milestone_subtasks = state
        .tickets
        .iter()
        .filter(|t| matches_project(t) && !on_board(t) && t.stage != "open" && t.completed == 0)
        .count();

    let tracked_rows: Vec<&Ticket> = board_tickets
        .iter()
        .copied()
        .filter(|t| t.stage != "open")
        .collect();
    let tagged = group_board_tickets(state, &tracked_rows);

    let incoming_rows: Vec<&Ticket> = state
        .tickets
        .iter()
        .filter(|t| t.completed == 0 && t.assigned != 0 && matches_project(t) && on_board(t))
        .collect();
    let incoming_grouped = group_board_tickets(state, &incoming_rows);
    let overdue = incoming_grouped
        .iter()
        .filter(|it| is_overdue(it.due_on(), now))
        .count();

    let all_column_stages: Vec<&str> = BOARD_COLUMNS
        .iter()
        .flat_map(|col| col.stages.iter().copied())
        .collect();

    let mut columns = Vec::with_capacity(BOARD_COLUMNS.len());
    for (idx, col) in BOARD_COLUMNS.iter().enumerate() {
        let is_last = idx + 1 == BOARD_COLUMNS.len();
        let summary_count = tagged
            .iter()
            .filter(|it| {
                let st = it.stage();
                col.stages.contains(&st) || (is_last && !all_column_stages.contains(&st))
            })
            .count();

        let col_all: Vec<BoardItem> = tagged
            .iter()
            .filter(|it| col.stages.contains(&it.stage()))
            .cloned()
            .collect();
        let total_in_col = col_all.len();

        let mut visible: Vec<BoardItem> = col_all
            .into_iter()
            .filter(|it| match it {
                BoardItem::Milestone(_) => true,
                BoardItem::Ticket(t) => !is_stale_done(t, now),
            })
            .collect();

        visible.sort_by(|a, b| {
            sort_priority(b.stage())
                .cmp(&sort_priority(a.stage()))
                .then_with(|| {
                    let da = a.due_on().unwrap_or("9999");
                    let db = b.due_on().unwrap_or("9999");
                    da.cmp(db)
                })
        });

        let hidden_done_count = total_in_col.saturating_sub(visible.len());
        columns.push(BoardColumnData {
            id: col.id,
            title: col.title,
            items: visible,
            summary_count,
            hidden_done_count,
        });
    }

    let blocked = columns
        .iter()
        .find(|c| c.id == BoardColumnId::Blocked)
        .map(|c| c.summary_count)
        .unwrap_or(0);

    BoardSnapshot {
        projects,
        selected_project,
        summary: BoardSummary {
            incoming_open: incoming_grouped.len(),
            blocked,
            overdue,
            tracked_total: tagged.len(),
            hidden_milestone_subtasks,
        },
        columns,
        has_any_tracked_tickets,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoardProjectLane {
    pub project: String,
    pub total_count: usize,
    pub columns: Vec<BoardColumnData>,
}

/// Partition a `BoardSnapshot`'s columns by project name (for "프로젝트별로 나눠 보기").
pub fn build_board_project_lanes(snapshot: &BoardSnapshot) -> Vec<BoardProjectLane> {
    let item_project = |it: &BoardItem| -> String {
        match it {
            BoardItem::Ticket(t) => project_label(t.project_name.as_deref()),
            BoardItem::Milestone(g) => project_label(g.project_name.as_deref()),
        }
    };

    let mut lane_names = BTreeSet::new();
    for col in &snapshot.columns {
        for it in &col.items {
            lane_names.insert(item_project(it));
        }
    }

    lane_names
        .into_iter()
        .map(|project| {
            let mut total_count = 0usize;
            let columns = snapshot
                .columns
                .iter()
                .map(|col| {
                    let items: Vec<BoardItem> = col
                        .items
                        .iter()
                        .filter(|it| item_project(it) == project)
                        .cloned()
                        .collect();
                    let count = items.len();
                    total_count += count;
                    BoardColumnData {
                        id: col.id,
                        title: col.title,
                        items,
                        summary_count: count,
                        hidden_done_count: 0,
                    }
                })
                .collect();
            BoardProjectLane {
                project,
                total_count,
                columns,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TicketCardContext {
    pub latest_run: Option<Run>,
    pub latest_pr: Option<PullRequest>,
    pub repo_options: Vec<RepoOption>,
    pub staging_branch: Option<String>,
    pub conflict: bool,
    pub check_gate: Option<String>,
    pub can_approve: bool,
    pub can_approve_with_check_override: bool,
    pub can_approve_with_review_override: bool,
    pub can_ignore_checks: bool,
    pub can_cancel_approve: bool,
    pub is_blocked: bool,
    pub is_active_run: bool,
    pub is_paused: bool,
    pub can_pause: bool,
    pub can_resume: bool,
    pub block_reason: Option<String>,
    pub can_reply: bool,
    pub can_cancel_reply: bool,
    pub can_skip: bool,
    pub can_unskip: bool,
    pub can_drop: bool,
    pub web_hash: String,
}

fn rule_staging_branch(rule: &Value) -> Option<String> {
    let modes = rule.get("modes")?.as_array()?;
    let has_staging = modes.iter().any(|m| m.as_str() == Some("staging"));
    if !has_staging {
        return None;
    }
    rule.get("staging")?
        .get("branch")?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn compute_ticket_card_context(state: &DashboardState, ticket: &Ticket) -> TicketCardContext {
    let latest_run = state
        .runs
        .iter()
        .filter(|r| r.ticket_gid == ticket.gid)
        .max_by_key(|r| r.id)
        .cloned();

    let latest_pr = state
        .prs
        .iter()
        .filter(|p| p.ticket_gid == ticket.gid)
        .max_by_key(|p| p.number)
        .cloned();

    let repo_options: Vec<RepoOption> = if ticket.stage == "needs_repo" {
        let mut seen = BTreeSet::new();
        state
            .project_map
            .iter()
            .filter(|m| {
                ticket.project_gid.is_some()
                    && m.project_gid == ticket.project_gid
                    && m.repo.as_deref().is_some_and(|r| !r.is_empty())
            })
            .filter_map(|m| {
                let repo = m.repo.as_deref()?.to_string();
                if !seen.insert(repo.clone()) {
                    return None;
                }
                let label = match m.role.as_deref().filter(|r| !r.is_empty()) {
                    Some(role) => format!("{repo} ({role})"),
                    None => repo.clone(),
                };
                Some(RepoOption { value: repo, label })
            })
            .collect()
    } else if ticket.stage == "unmapped" {
        state
            .repos
            .iter()
            .filter(|r| !r.name.is_empty())
            .map(|r| RepoOption {
                value: r.name.clone(),
                label: r.name.clone(),
            })
            .collect()
    } else {
        Vec::new()
    };

    let ms_base = latest_pr
        .as_ref()
        .and_then(|pr| pr.base.as_deref())
        .filter(|b| b.starts_with("milestone/"))
        .map(str::to_string);

    let staging_branch = latest_pr.as_ref().and_then(|pr| {
        let rule = state.meta.rules.get(&pr.repo)?;
        let rule_branch = rule_staging_branch(rule)?;
        Some(ms_base.clone().unwrap_or(rule_branch))
    });

    let block_error = ticket
        .milestone_error
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            ticket
                .staging_config_error
                .clone()
                .filter(|s| !s.trim().is_empty())
        });
    let milestone_error = block_error.clone().or_else(|| {
        latest_pr
            .as_ref()
            .and_then(|pr| pr.staging_deploy_error.clone())
            .filter(|s| !s.trim().is_empty())
    });

    let pr_open = latest_pr
        .as_ref()
        .is_some_and(|pr| pr.state.eq_ignore_ascii_case("OPEN"));
    let verdict = latest_pr
        .as_ref()
        .and_then(|pr| pr.head_ai_verdict.as_deref());
    let base_ok = match (&latest_pr, &staging_branch) {
        (Some(pr), Some(stg)) => pr.base.as_deref() == Some(stg.as_str()),
        _ => false,
    };
    let conflict =
        pr_open && latest_pr.as_ref().and_then(|pr| pr.mergeable.as_deref()) == Some("CONFLICTING");

    let check_overridden = ticket
        .check_override
        .as_deref()
        .is_some_and(|s| !s.is_empty())
        && latest_pr
            .as_ref()
            .is_some_and(|pr| pr.head_sha.is_some() && pr.head_sha == ticket.check_override_sha);
    let check_gate = if check_overridden {
        None
    } else {
        latest_pr
            .as_ref()
            .and_then(|pr| pr.checks.as_ref())
            .and_then(|c| c.gate.clone())
            .filter(|g| !g.trim().is_empty())
    };

    let ok_review = milestone_error.is_none()
        && ticket.stage == "reviewed"
        && pr_open
        && verdict == Some("approve");
    let approval_shown = staging_branch.is_some() && ok_review && base_ok && !conflict;
    let can_approve = approval_shown && check_gate.is_none();
    let can_approve_with_check_override = approval_shown && check_gate.is_some();

    let ws_comment = latest_run
        .as_ref()
        .and_then(|r| r.ws_comment.as_deref())
        .unwrap_or("");
    let can_approve_with_review_override = milestone_error.is_none()
        && staging_branch.is_some()
        && pr_open
        && base_ok
        && !conflict
        && check_gate.is_none()
        && (ticket.stage == "reviewed"
            || ticket.stage == "rework"
            || (ticket.stage == "blocked" && !ws_comment.starts_with("BLOCKED: 규칙 위반")))
        && matches!(verdict, Some("blocked") | Some("changes"));

    let checks_state = latest_pr
        .as_ref()
        .and_then(|pr| pr.checks.as_ref())
        .map(|c| c.state.as_str());
    let can_ignore_checks = check_gate.is_some()
        && pr_open
        && !approval_shown
        && ticket.stage != "approving"
        && matches!(checks_state, Some("fail") | Some("error"));

    let can_cancel_approve = ticket.stage == "approving";

    let is_blocked = BLOCKED_STAGES.contains(&ticket.stage.as_str());
    let is_active_run = ACTIVE_RUN_STAGES.contains(&ticket.stage.as_str());
    let is_paused = is_run_paused(&ticket.stage, latest_run.as_ref());
    let has_reply = ticket
        .reply
        .as_deref()
        .is_some_and(|r| !r.trim().is_empty());
    let can_pause = is_active_run;
    let can_resume = is_paused && !has_reply;
    let milestone_kind_blocked = ticket.milestone_kind_blocked.unwrap_or(false);
    let can_reply = ticket.stage == "blocked" && !milestone_kind_blocked && !has_reply;
    let can_cancel_reply = ticket.stage == "blocked" && !milestone_kind_blocked && has_reply;

    let block_reason = block_error
        .or_else(|| {
            latest_run
                .as_ref()
                .and_then(|r| r.ws_comment.clone())
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| {
            latest_run
                .as_ref()
                .and_then(|r| r.block_reason.clone())
                .filter(|s| !s.trim().is_empty())
        });

    let can_skip = PENDING_STAGES.contains(&ticket.stage.as_str());
    let can_unskip = ticket.stage == "skipped";
    let can_drop = DROPPABLE_STAGES.contains(&ticket.stage.as_str())
        && (ticket.stage != "blocked" || !has_reply || milestone_kind_blocked);

    let web_hash = if ticket.stage == "needs_staging" || ticket.stage == "unmapped" {
        "#settings".to_string()
    } else if !ticket.key.trim().is_empty() {
        format!("#board/{}", encode_hash_segment(ticket.key.trim()))
    } else {
        "#board".to_string()
    };

    TicketCardContext {
        latest_run,
        latest_pr,
        repo_options,
        staging_branch,
        conflict,
        check_gate,
        can_approve,
        can_approve_with_check_override,
        can_approve_with_review_override,
        can_ignore_checks,
        can_cancel_approve,
        is_blocked,
        is_active_run,
        is_paused,
        can_pause,
        can_resume,
        block_reason,
        can_reply,
        can_cancel_reply,
        can_skip,
        can_unskip,
        can_drop,
        web_hash,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{PrChecks, ProjectMapRow, RepoInfo};
    use chrono::TimeZone;
    use serde_json::json;

    fn sample_ticket(gid: &str, key: &str, stage: &str) -> Ticket {
        Ticket {
            gid: gid.to_string(),
            key: key.to_string(),
            name: format!("Ticket {key}"),
            url: format!("https://example.com/{key}"),
            stage: stage.to_string(),
            project_name: Some("Alpha".to_string()),
            project_gid: Some("proj-1".to_string()),
            assigned: 1,
            ..Ticket::default()
        }
    }

    #[test]
    fn groups_collecting_and_ms_hold_milestone_tickets_into_single_card() {
        let mut state = DashboardState::default();
        let mut parent = sample_ticket("p1", "MS-1", "open");
        parent.name = "Desktop MVP".to_string();
        parent.due_on = Some("2026-12-20".to_string());

        let mut ms_a = sample_ticket("ms:p1:org_api", "MS-1", "collecting");
        ms_a.parent_gid = Some("p1".to_string());
        ms_a.repo_override = Some("org_api".to_string());

        let mut ms_b = sample_ticket("ms:p1:org_web", "MS-1", "collecting");
        ms_b.parent_gid = Some("p1".to_string());
        ms_b.repo_override = Some("org_web".to_string());

        let mut ms_hold = sample_ticket("ms:p1:org_ios", "MS-1", "ms_hold");
        ms_hold.parent_gid = Some("p1".to_string());
        ms_hold.repo_override = Some("org_ios".to_string());

        let mut normal = sample_ticket("t1", "TP-1", "in_progress");
        normal.project_name = Some("Alpha".to_string());

        // Subtask inside milestone should be hidden from board
        let mut sub = sample_ticket("sub1", "TP-2", "in_progress");
        sub.parent_gid = Some("p1".to_string());
        sub.in_milestone = Some(1);

        state.tickets = vec![parent, ms_a, ms_b, ms_hold, normal, sub];

        let now = Utc.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap();
        let snap = build_board_snapshot(&state, None, now);

        assert_eq!(snap.summary.hidden_milestone_subtasks, 1);

        let in_progress = snap
            .columns
            .iter()
            .find(|c| c.id == BoardColumnId::InProgress)
            .unwrap();
        assert_eq!(in_progress.items.len(), 2);
        let ms_card = in_progress.items.iter().find_map(|it| match it {
            BoardItem::Milestone(g) => Some(g),
            _ => None,
        });
        let ms_card = ms_card.expect("collecting milestone card");
        assert_eq!(ms_card.title, "Desktop MVP");
        assert_eq!(ms_card.repos, vec!["org_api", "org_web"]);
        assert_eq!(
            ms_card.repo_badges,
            vec![
                RepoBadge {
                    repo: "org_api".to_string(),
                    label: "api".to_string(),
                },
                RepoBadge {
                    repo: "org_web".to_string(),
                    label: "web".to_string(),
                },
            ]
        );

        let waiting = snap
            .columns
            .iter()
            .find(|c| c.id == BoardColumnId::Waiting)
            .unwrap();
        assert_eq!(waiting.items.len(), 1);
        assert!(matches!(waiting.items[0], BoardItem::Milestone(_)));
    }

    #[test]
    fn filters_by_project_sorts_conflict_rework_and_hides_stale_done() {
        let now = Utc.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap();
        let mut state = DashboardState::default();

        let mut queued = sample_ticket("t1", "TP-1", "queued");
        queued.due_on = Some("2026-12-10".to_string());

        let mut rework = sample_ticket("t2", "TP-2", "rework");
        rework.due_on = Some("2026-12-30".to_string());

        let mut conflict = sample_ticket("t3", "TP-3", "conflict");
        conflict.due_on = Some("2026-12-31".to_string());

        let mut other_proj = sample_ticket("t4", "TP-4", "blocked");
        other_proj.project_name = Some("Beta".to_string());

        let mut stale = sample_ticket("t5", "TP-5", "done");
        stale.done_at = Some("2026-12-01T00:00:00Z".to_string());

        let mut fresh_done = sample_ticket("t6", "TP-6", "done");
        fresh_done.done_at = Some("2026-12-14T00:00:00Z".to_string());

        state.tickets = vec![queued, rework, conflict, other_proj, stale, fresh_done];

        let all = build_board_snapshot(&state, None, now);
        assert_eq!(all.projects, vec!["Alpha", "Beta"]);
        assert_eq!(all.summary.blocked, 1);
        assert_eq!(all.summary.overdue, 1);

        let waiting = all
            .columns
            .iter()
            .find(|c| c.id == BoardColumnId::Waiting)
            .unwrap();
        let keys: Vec<String> = waiting.items.iter().map(BoardItem::key).collect();
        assert_eq!(keys, vec!["t3", "t2", "t1"]);

        let done = all
            .columns
            .iter()
            .find(|c| c.id == BoardColumnId::Done)
            .unwrap();
        assert_eq!(done.items.len(), 1);
        assert_eq!(done.hidden_done_count, 1);

        let alpha_only = build_board_snapshot(&state, Some("Alpha"), now);
        assert_eq!(alpha_only.selected_project.as_deref(), Some("Alpha"));
        assert_eq!(alpha_only.summary.blocked, 0);

        // Unknown project falls back to all
        let fallback = build_board_snapshot(&state, Some("Missing"), now);
        assert_eq!(fallback.selected_project, None);
        assert_eq!(fallback.summary.blocked, 1);
    }

    #[test]
    fn computes_card_actions_for_approve_cancel_reply_repo_skip_and_drop() {
        let mut state = DashboardState::default();
        state.meta.rules.insert(
            "app".to_string(),
            json!({
                "staging": { "branch": "staging" },
                "prod": { "branch": "main" },
                "modes": ["staging", "release"]
            }),
        );
        state.project_map.push(ProjectMapRow {
            project_id: "p1".to_string(),
            project_gid: Some("proj-1".to_string()),
            project_name: "Alpha".to_string(),
            repo: Some("app".to_string()),
            role: Some("backend".to_string()),
            ..ProjectMapRow::default()
        });
        state.repos.push(RepoInfo {
            name: "app".to_string(),
            ..RepoInfo::default()
        });

        // 1. Reviewed + approved + no gate -> can_approve
        let reviewed = sample_ticket("t-rev", "TP-10", "reviewed");
        state.prs.push(PullRequest {
            ticket_gid: "t-rev".to_string(),
            repo: "app".to_string(),
            url: "https://github.com/org/app/pull/10".to_string(),
            number: 10,
            state: "OPEN".to_string(),
            base: Some("staging".to_string()),
            head_sha: Some("abc1234".to_string()),
            head_ai_verdict: Some("approve".to_string()),
            checks: Some(PrChecks {
                state: "pass".to_string(),
                rows: Vec::new(),
                gate: None,
            }),
            ..PullRequest::default()
        });
        let ctx = compute_ticket_card_context(&state, &reviewed);
        assert!(ctx.can_approve);
        assert!(!ctx.can_cancel_approve);
        assert!(ctx.can_drop);
        assert_eq!(ctx.staging_branch.as_deref(), Some("staging"));

        // 2. Approving -> can_cancel_approve
        let approving = sample_ticket("t-app", "TP-11", "approving");
        let ctx_app = compute_ticket_card_context(&state, &approving);
        assert!(ctx_app.can_cancel_approve);
        assert!(!ctx_app.can_approve);

        // 3. Blocked -> can_reply, and once replied -> can_cancel_reply & !can_drop
        let mut blocked = sample_ticket("t-blk", "TP-12", "blocked");
        state.runs.push(Run {
            ticket_gid: "t-blk".to_string(),
            ws_comment: Some("BLOCKED: Need API key".to_string()),
            ..Run::default()
        });
        let ctx_blk = compute_ticket_card_context(&state, &blocked);
        assert!(ctx_blk.is_blocked);
        assert!(ctx_blk.can_reply);
        assert!(!ctx_blk.can_cancel_reply);
        assert!(ctx_blk.can_drop);
        assert_eq!(
            ctx_blk.block_reason.as_deref(),
            Some("BLOCKED: Need API key")
        );

        blocked.reply = Some("Use mock key".to_string());
        let ctx_replied = compute_ticket_card_context(&state, &blocked);
        assert!(!ctx_replied.can_reply);
        assert!(ctx_replied.can_cancel_reply);
        assert!(!ctx_replied.can_drop);

        // 4. needs_repo -> repo_options + can_skip
        let needs_repo = sample_ticket("t-repo", "TP-13", "needs_repo");
        let ctx_repo = compute_ticket_card_context(&state, &needs_repo);
        assert_eq!(
            ctx_repo.repo_options,
            vec![RepoOption {
                value: "app".to_string(),
                label: "app (backend)".to_string(),
            }]
        );
        assert!(ctx_repo.can_skip);
        assert!(!ctx_repo.can_drop);

        // 5. unmapped -> all repos + web_hash #settings
        let unmapped = sample_ticket("t-unm", "TP-14", "unmapped");
        let ctx_unm = compute_ticket_card_context(&state, &unmapped);
        assert_eq!(ctx_unm.repo_options.len(), 1);
        assert_eq!(ctx_unm.web_hash, "#settings");
    }

    #[test]
    fn format_repo_badges_keeps_full_name_on_suffix_collision() {
        let badges = format_repo_badges(&[
            "team_a_web".to_string(),
            "team_b_web".to_string(),
            "team_a_api".to_string(),
        ]);
        assert_eq!(
            badges,
            vec![
                RepoBadge {
                    repo: "team_a_web".to_string(),
                    label: "team_a_web".to_string(),
                },
                RepoBadge {
                    repo: "team_b_web".to_string(),
                    label: "team_b_web".to_string(),
                },
                RepoBadge {
                    repo: "team_a_api".to_string(),
                    label: "api".to_string(),
                },
            ]
        );
    }

    #[test]
    fn encode_hash_segment_percent_encodes_reserved_and_non_ascii_bytes() {
        assert_eq!(encode_hash_segment("TOOTHPASTE-376"), "TOOTHPASTE-376");
        assert_eq!(
            encode_hash_segment("gh:org/repo#12"),
            "gh%3Aorg%2Frepo%2312"
        );
        assert_eq!(encode_hash_segment("a b?c"), "a%20b%3Fc");
    }

    #[test]
    fn board_hidden_done_link_targets_scoped_project_tickets_only_when_hidden_exist() {
        let now = DateTime::parse_from_rfc3339("2026-12-15T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let project = Project {
            id: "toothpaste".to_string(),
            name: "Toothpaste".to_string(),
            repos: vec![crate::types::ProjectRepo {
                name: "toothpaste".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut stale_done = sample_ticket("t-stale", "TP-1", "done");
        stale_done.repo_override = Some("toothpaste".to_string());
        stale_done.done_at = Some("2026-12-01T10:00:00Z".to_string());
        let mut recent_done = sample_ticket("t-recent", "TP-2", "done");
        recent_done.repo_override = Some("toothpaste".to_string());
        recent_done.done_at = Some("2026-12-13T10:00:00Z".to_string());

        let state = DashboardState {
            tickets: vec![stale_done, recent_done],
            ..Default::default()
        };
        let snapshot = build_project_board_snapshot(&state, &project, now);
        let done_col = snapshot
            .columns
            .iter()
            .find(|c| c.id == BoardColumnId::Done)
            .expect("done column");
        assert_eq!(done_col.hidden_done_count, 1);

        // Project board -> link present with target project id and label.
        let link = board_hidden_done_link(done_col, Some(&project)).expect("hidden done link");
        assert_eq!(link.project_id, "toothpaste");
        assert_eq!(link.hidden_count, 1);
        assert_eq!(link.summary_text, format!("{DONE_KEEP_DAYS}일 지난 완료 1개 숨김"));
        assert_eq!(link.link_label, "전체 티켓에서 보기 →");

        // Global board (no scoped project) -> no project link.
        assert!(board_hidden_done_link(done_col, None).is_none());

        // Column without hidden done tickets -> no link.
        let waiting_col = snapshot
            .columns
            .iter()
            .find(|c| c.id == BoardColumnId::Waiting)
            .expect("waiting column");
        assert!(board_hidden_done_link(waiting_col, Some(&project)).is_none());
    }
}
