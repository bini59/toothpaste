use crate::board::{BLOCKED_STAGES, is_overdue, on_board, project_label, ticket_in_project, ticket_repos};
use crate::types::{
    ACTIVE_RUN_STAGES, DashboardState, Project, PullRequest, Ticket, TicketHistoryDetail,
    is_run_paused,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TicketSortMode {
    #[default]
    DueAsc,
    StatusThenDue,
    RecentModified,
}

impl TicketSortMode {
    pub const ALL: [Self; 3] = [Self::DueAsc, Self::StatusThenDue, Self::RecentModified];

    pub const fn label(self) -> &'static str {
        match self {
            Self::DueAsc => "마감일순",
            Self::StatusThenDue => "상태순",
            Self::RecentModified => "최근 변경순",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketTableFilter {
    pub query: String,
    pub stage: Option<String>,
    pub project: Option<String>,
    pub repo: Option<String>,
    pub include_done: bool,
    pub sort: TicketSortMode,
}

impl Default for TicketTableFilter {
    fn default() -> Self {
        Self {
            query: String::new(),
            stage: None,
            project: None,
            repo: None,
            include_done: true,
            sort: TicketSortMode::DueAsc,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TicketTableRow {
    pub ticket: Ticket,
    pub repos: Vec<String>,
    pub latest_pr: Option<PullRequest>,
    pub latest_changed: Option<String>,
    pub done_date: Option<String>,
    pub overdue: bool,
    pub is_done: bool,
    pub is_active_run: bool,
    pub is_paused: bool,
    pub can_pause: bool,
    pub can_resume: bool,
}

pub fn is_ticket_done(ticket: &Ticket) -> bool {
    ticket.stage == "done" || ticket.stage == "closed"
}

/// Extract a `YYYY-MM-DD` date string from a ticket's `done_at` timestamp (matching web's `done_at.slice(0, 10)`).
pub fn extract_ticket_done_date(done_at: Option<&str>) -> Option<String> {
    let trimmed = done_at?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(prefix) = trimmed.get(..10)
        && NaiveDate::parse_from_str(prefix, "%Y-%m-%d").is_ok()
    {
        return Some(prefix.to_string());
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.format("%Y-%m-%d").to_string());
    }
    Some(trimmed.to_string())
}

/// Format a ticket's `done_at` timestamp for table display (`YYYY-MM-DD` or `"-"`).
pub fn format_ticket_done_date(done_at: Option<&str>) -> String {
    extract_ticket_done_date(done_at).unwrap_or_else(|| "-".to_string())
}

/// Prepare a `TicketTableFilter` when navigating from a project board's hidden-done footer link
/// so that hidden done tickets in the target project are immediately visible.
pub fn ticket_filter_for_project_all_tickets(base: &TicketTableFilter) -> TicketTableFilter {
    let mut next = base.clone();
    next.query.clear();
    next.project = None;
    next.repo = None;
    next.stage = None;
    next.include_done = true;
    next
}

fn stage_sort_rank(stage: &str) -> u8 {
    match stage {
        "blocked" | "milestone_error" | "needs_staging" => 0,
        "conflict" => 1,
        "rework" => 2,
        "in_progress" | "dispatched" | "collecting" => 3,
        "agent_done" | "pr_open" => 4,
        "reviewed" | "approving" => 5,
        "queued" | "needs_repo" | "unmapped" | "waiting_dep" | "ms_hold" => 6,
        "milestone" | "deploying" | "staged" | "merged" => 7,
        "open" => 8,
        "skipped" => 9,
        "done" | "closed" => 10,
        _ => 11,
    }
}

fn scoped_source_tickets<'a>(
    state: &'a DashboardState,
    scoped_project: Option<&Project>,
) -> Vec<&'a Ticket> {
    match scoped_project {
        Some(project) => state
            .tickets
            .iter()
            .filter(|t| on_board(t) && ticket_in_project(state, t, project))
            .collect(),
        None => state
            .tickets
            .iter()
            .filter(|t| t.completed == 0 && t.assigned != 0)
            .collect(),
    }
}

pub fn available_ticket_projects(
    state: &DashboardState,
    scoped_project: Option<&Project>,
) -> Vec<String> {
    let mut set = BTreeSet::new();
    for t in scoped_source_tickets(state, scoped_project) {
        set.insert(project_label(t.project_name.as_deref()));
    }
    set.into_iter().collect()
}

pub fn available_ticket_repos(
    state: &DashboardState,
    scoped_project: Option<&Project>,
) -> Vec<String> {
    let mut set = BTreeSet::new();
    for t in scoped_source_tickets(state, scoped_project) {
        for r in ticket_repos(state, t) {
            if !r.is_empty() {
                set.insert(r);
            }
        }
    }
    set.into_iter().collect()
}

pub fn available_ticket_stages(
    state: &DashboardState,
    scoped_project: Option<&Project>,
) -> Vec<String> {
    let mut set = BTreeSet::new();
    for t in scoped_source_tickets(state, scoped_project) {
        if !t.stage.is_empty() {
            set.insert(t.stage.clone());
        }
    }
    let mut list: Vec<String> = set.into_iter().collect();
    list.sort_by_key(|s| stage_sort_rank(s));
    list
}

fn latest_changed_at(state: &DashboardState, ticket: &Ticket) -> Option<String> {
    let mut best: Option<(String, i64)> = None;
    let mut consider = |raw: Option<&str>| {
        let Some(s) = raw.filter(|v| !v.trim().is_empty()) else {
            return;
        };
        let ts = DateTime::parse_from_rfc3339(s)
            .map(|dt| dt.timestamp_millis())
            .unwrap_or(0);
        if best.as_ref().is_none_or(|(_, bts)| ts > *bts) {
            best = Some((s.to_string(), ts));
        }
    };
    consider(ticket.asana_modified_at.as_deref());
    consider(ticket.done_at.as_deref());
    for run in state.runs.iter().filter(|r| r.ticket_gid == ticket.gid) {
        consider(Some(run.updated_at.as_str()));
    }
    for pr in state.prs.iter().filter(|p| p.ticket_gid == ticket.gid) {
        consider(pr.updated_at.as_deref());
    }
    best.map(|(s, _)| s)
}

pub fn build_ticket_table_rows(
    state: &DashboardState,
    scoped_project: Option<&Project>,
    filter: &TicketTableFilter,
    now: DateTime<Utc>,
) -> Vec<TicketTableRow> {
    let q = filter.query.trim().to_lowercase();
    let mut rows: Vec<TicketTableRow> = scoped_source_tickets(state, scoped_project)
        .into_iter()
        .filter_map(|t| {
            let done = is_ticket_done(t);
            if scoped_project.is_some() && !filter.include_done && done {
                return None;
            }
            if !q.is_empty() {
                let hay = format!("{} {}", t.key, t.name).to_lowercase();
                if !hay.contains(&q) {
                    return None;
                }
            }
            if let Some(st) = filter.stage.as_deref().filter(|s| !s.is_empty())
                && t.stage != st
            {
                return None;
            }
            if scoped_project.is_none()
                && let Some(proj) = filter.project.as_deref().filter(|s| !s.is_empty())
                && project_label(t.project_name.as_deref()) != proj
            {
                return None;
            }
            let repos = ticket_repos(state, t);
            if let Some(repo) = filter.repo.as_deref().filter(|s| !s.is_empty())
                && !repos.iter().any(|r| r == repo)
            {
                return None;
            }
            let latest_run = state
                .runs
                .iter()
                .filter(|r| r.ticket_gid == t.gid)
                .max_by_key(|r| r.id);
            let latest_pr = state
                .prs
                .iter()
                .filter(|p| p.ticket_gid == t.gid)
                .max_by_key(|p| p.number)
                .cloned();
            let latest_changed = latest_changed_at(state, t);
            let done_date = extract_ticket_done_date(t.done_at.as_deref());
            let overdue = !done && is_overdue(t.due_on.as_deref(), now);
            let is_active_run = ACTIVE_RUN_STAGES.contains(&t.stage.as_str());
            let is_paused = is_run_paused(&t.stage, latest_run);
            let has_reply = t.reply.as_deref().is_some_and(|r| !r.trim().is_empty());
            Some(TicketTableRow {
                ticket: t.clone(),
                repos,
                latest_pr,
                latest_changed,
                done_date,
                overdue,
                is_done: done,
                is_active_run,
                is_paused,
                can_pause: is_active_run,
                can_resume: is_paused && !has_reply,
            })
        })
        .collect();

    rows.sort_by(|a, b| match filter.sort {
        TicketSortMode::DueAsc => a
            .is_done
            .cmp(&b.is_done)
            .then_with(|| {
                if a.is_done {
                    b.ticket
                        .done_at
                        .as_deref()
                        .unwrap_or("")
                        .cmp(a.ticket.done_at.as_deref().unwrap_or(""))
                } else {
                    a.ticket
                        .due_on
                        .as_deref()
                        .unwrap_or("9999")
                        .cmp(b.ticket.due_on.as_deref().unwrap_or("9999"))
                }
            })
            .then_with(|| a.ticket.key.cmp(&b.ticket.key)),
        TicketSortMode::StatusThenDue => stage_sort_rank(&a.ticket.stage)
            .cmp(&stage_sort_rank(&b.ticket.stage))
            .then_with(|| {
                a.ticket
                    .due_on
                    .as_deref()
                    .unwrap_or("9999")
                    .cmp(b.ticket.due_on.as_deref().unwrap_or("9999"))
            })
            .then_with(|| a.ticket.key.cmp(&b.ticket.key)),
        TicketSortMode::RecentModified => b
            .latest_changed
            .as_deref()
            .unwrap_or("")
            .cmp(a.latest_changed.as_deref().unwrap_or(""))
            .then_with(|| a.ticket.key.cmp(&b.ticket.key)),
    });

    rows
}

/// Return blocked tickets for a project (or all projects when `scoped_project` is `None`).
pub fn blocked_tickets_for_scope(
    state: &DashboardState,
    scoped_project: Option<&Project>,
) -> Vec<Ticket> {
    let mut out: Vec<Ticket> = state
        .tickets
        .iter()
        .filter(|t| {
            BLOCKED_STAGES.contains(&t.stage.as_str())
                && match scoped_project {
                    Some(p) => ticket_in_project(state, t, p),
                    None => true,
                }
        })
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        a.due_on
            .as_deref()
            .unwrap_or("9999")
            .cmp(b.due_on.as_deref().unwrap_or("9999"))
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

/// Find the first matching project id for a ticket (used when opening `fetch_ticket_history` from global views).
pub fn resolve_ticket_project_id(
    state: &DashboardState,
    projects: &[Project],
    ticket: &Ticket,
) -> Option<String> {
    projects
        .iter()
        .find(|p| ticket_in_project(state, ticket, p))
        .map(|p| p.id.clone())
        .or_else(|| {
            let pgid = ticket.project_gid.as_deref().filter(|s| !s.is_empty())?;
            state
                .project_map
                .iter()
                .find(|m| m.project_gid.as_deref() == Some(pgid) && !m.project_id.is_empty())
                .map(|m| m.project_id.clone())
        })
}

// ------------------------------------------------------------ Typed Ticket History Timeline

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedTicketSummary {
    pub gid: String,
    pub key: String,
    pub name: String,
    pub url: Option<String>,
    pub stage: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedCurrentBlock {
    pub record_id: Option<String>,
    pub reply_pending: bool,
    pub configuration_error: bool,
    pub can_reply: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimelineEntryData {
    pub url: Option<String>,
    pub pr_url: Option<String>,
    pub comment_url: Option<String>,
    pub block_id: Option<String>,
    pub body: Option<String>,
    pub number: Option<i64>,
    pub status: Option<String>,
    pub verdict: Option<String>,
    pub repo: Option<String>,
    pub worktree: Option<String>,
    pub tool: Option<String>,
    pub finished_at: Option<String>,
    pub exit_code: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimelineEntry {
    pub id: String,
    pub at: Option<String>,
    pub category: String,
    pub kind: String,
    pub text: Option<String>,
    pub actor: Option<String>,
    pub data: TimelineEntryData,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedTicketHistory {
    pub project: String,
    pub ticket: ParsedTicketSummary,
    pub current_block: Option<ParsedCurrentBlock>,
    pub timeline: Vec<TimelineEntry>,
}

fn opt_str(val: &Value, key: &str) -> Option<String> {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty())
}

pub fn parse_ticket_history(raw: &TicketHistoryDetail) -> ParsedTicketHistory {
    let ticket = ParsedTicketSummary {
        gid: opt_str(&raw.ticket, "gid").unwrap_or_default(),
        key: opt_str(&raw.ticket, "key").unwrap_or_default(),
        name: opt_str(&raw.ticket, "name").unwrap_or_default(),
        url: opt_str(&raw.ticket, "url"),
        stage: opt_str(&raw.ticket, "stage").unwrap_or_default(),
    };

    let current_block = raw.current_block.as_ref().map(|b| ParsedCurrentBlock {
        record_id: opt_str(b, "record_id"),
        reply_pending: b.get("reply_pending").and_then(Value::as_bool).unwrap_or(false),
        configuration_error: b
            .get("configuration_error")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        can_reply: b.get("can_reply").and_then(Value::as_bool).unwrap_or(false),
    });

    let timeline = raw
        .timeline
        .iter()
        .map(|entry| {
            let data_val = entry.get("data").unwrap_or(&Value::Null);
            let data = TimelineEntryData {
                url: opt_str(data_val, "url"),
                pr_url: opt_str(data_val, "pr_url"),
                comment_url: opt_str(data_val, "comment_url"),
                block_id: opt_str(data_val, "block_id"),
                body: opt_str(data_val, "body"),
                number: data_val.get("number").and_then(Value::as_i64),
                status: opt_str(data_val, "status"),
                verdict: opt_str(data_val, "verdict"),
                repo: opt_str(data_val, "repo"),
                worktree: opt_str(data_val, "worktree"),
                tool: opt_str(data_val, "tool"),
                finished_at: opt_str(data_val, "finished_at"),
                exit_code: data_val.get("exit_code").and_then(Value::as_i64),
            };
            TimelineEntry {
                id: opt_str(entry, "id").unwrap_or_default(),
                at: opt_str(entry, "at"),
                category: opt_str(entry, "category").unwrap_or_else(|| "system".to_string()),
                kind: opt_str(entry, "kind").unwrap_or_default(),
                text: opt_str(entry, "text"),
                actor: opt_str(entry, "actor"),
                data,
            }
        })
        .collect();

    ParsedTicketHistory {
        project: raw.project.clone(),
        ticket,
        current_block,
        timeline,
    }
}

/// Mirror of web `pendingReplyRecord` in `web/src/views/blocked/Timeline.tsx`.
pub fn pending_reply_record_id(history: &ParsedTicketHistory) -> Option<String> {
    let block = history.current_block.as_ref()?;
    if history.ticket.stage != "blocked" || !block.reply_pending {
        return None;
    }
    let mut latest: Option<&TimelineEntry> = None;
    let mut latest_id: u64 = 0;
    for entry in &history.timeline {
        if entry.id == "pending-reply" {
            return Some(entry.data.block_id.clone().unwrap_or_else(|| entry.id.clone()));
        }
        if entry.kind != "reply" && entry.kind != "reply_cancelled" {
            continue;
        }
        let parsed_id = entry
            .id
            .strip_prefix("event:")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        if parsed_id >= latest_id {
            latest = Some(entry);
            latest_id = parsed_id;
        }
    }
    latest
        .filter(|e| e.kind == "reply")
        .map(|e| e.data.block_id.clone().unwrap_or_else(|| e.id.clone()))
}

pub fn timeline_kind_label(kind: &str) -> &'static str {
    match kind {
        "instruction" => "작업 지시",
        "agent_message" => "에이전트",
        "workspace_memo" => "에이전트 메모",
        "block" => "막힘",
        "reply" => "오너 답장",
        "run" => "워크트리",
        "execution" => "에이전트 실행",
        "pr" => "PR",
        "check" => "검사",
        "review" => "리뷰",
        "configuration" => "설정 오류",
        "reply_cancelled" => "답장 취소",
        "pause" => "일시정지",
        "steer" => "추가 지시",
        "agent_switch" => "에이전트 교체",
        "agent_stalled" => "에이전트 정체 의심",
        "unblock" => "에이전트 재실행",
        "agent_exit" => "에이전트 종료",
        "agent_timeout" => "실행 시간 초과",
        "agent_limit" => "툴콜·토큰 상한 초과",
        "rework_cap" => "리뷰 수정 상한",
        "stage" => "단계 변경",
        _ => "시스템",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn filters_and_sorts_tickets_table_rows() {
        let state = DashboardState {
            tickets: vec![
                Ticket {
                    gid: "1".to_string(),
                    key: "TP-10".to_string(),
                    name: "B task".to_string(),
                    project_name: Some("Alpha".to_string()),
                    stage: "in_progress".to_string(),
                    due_on: Some("2026-12-20".to_string()),
                    assigned: 1,
                    completed: 0,
                    repo_override: Some("repo-a".to_string()),
                    ..Default::default()
                },
                Ticket {
                    gid: "2".to_string(),
                    key: "TP-11".to_string(),
                    name: "A blocked task".to_string(),
                    project_name: Some("Beta".to_string()),
                    stage: "blocked".to_string(),
                    due_on: Some("2026-12-10".to_string()),
                    assigned: 1,
                    completed: 0,
                    repo_override: Some("repo-b".to_string()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let now = DateTime::parse_from_rfc3339("2026-12-15T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let rows = build_ticket_table_rows(&state, None, &TicketTableFilter::default(), now);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].ticket.key, "TP-11");
        assert!(rows[0].overdue);
        assert_eq!(rows[1].ticket.key, "TP-10");
        assert!(!rows[1].overdue);

        let filtered = build_ticket_table_rows(
            &state,
            None,
            &TicketTableFilter {
                repo: Some("repo-a".to_string()),
                ..Default::default()
            },
            now,
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].ticket.key, "TP-10");
    }

    #[test]
    fn parses_ticket_history_and_detects_pending_reply_record() {
        let raw = TicketHistoryDetail {
            project: "p1".to_string(),
            ticket: json!({
                "gid": "t1",
                "key": "TP-99",
                "name": "막힌 티켓",
                "url": "https://example.com/t1",
                "stage": "blocked"
            }),
            current_block: Some(json!({
                "record_id": "event:42",
                "reply_pending": true,
                "configuration_error": false,
                "can_reply": true
            })),
            timeline: vec![
                json!({
                    "id": "event:42",
                    "at": "2026-12-15T10:00:00Z",
                    "category": "message",
                    "kind": "block",
                    "text": "질문 있어요",
                    "actor": "claude",
                    "data": {}
                }),
                json!({
                    "id": "event:45",
                    "at": "2026-12-15T10:05:00Z",
                    "category": "message",
                    "kind": "reply",
                    "text": "이렇게 진행하세요",
                    "actor": "owner",
                    "data": { "block_id": "event:42" }
                }),
            ],
        };
        let parsed = parse_ticket_history(&raw);
        assert_eq!(parsed.ticket.key, "TP-99");
        assert_eq!(parsed.timeline.len(), 2);
        assert_eq!(pending_reply_record_id(&parsed).as_deref(), Some("event:42"));
    }

    #[test]
    fn project_all_tickets_filter_includes_stale_done_and_formats_done_at() {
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
        let state = DashboardState {
            tickets: vec![
                Ticket {
                    gid: "t-done".to_string(),
                    key: "TP-100".to_string(),
                    name: "Completed long ago".to_string(),
                    stage: "done".to_string(),
                    done_at: Some("2026-12-01T14:30:00Z".to_string()),
                    repo_override: Some("toothpaste".to_string()),
                    ..Default::default()
                },
                Ticket {
                    gid: "t-open".to_string(),
                    key: "TP-101".to_string(),
                    name: "Active ticket".to_string(),
                    stage: "in_progress".to_string(),
                    done_at: None,
                    repo_override: Some("toothpaste".to_string()),
                    ..Default::default()
                },
                Ticket {
                    gid: "t-other".to_string(),
                    key: "OTHER-1".to_string(),
                    name: "Other project done".to_string(),
                    stage: "done".to_string(),
                    done_at: Some("2026-12-02T09:00:00Z".to_string()),
                    repo_override: Some("other-repo".to_string()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        // Starting from a restrictive filter (include_done = false, stage = Some("blocked")),
        // navigating via the hidden-done link resets stage/project and enables include_done.
        let prev_filter = TicketTableFilter {
            query: "stale-query".to_string(),
            stage: Some("blocked".to_string()),
            project: Some("Other".to_string()),
            repo: Some("other-repo".to_string()),
            include_done: false,
            ..Default::default()
        };
        let next_filter = ticket_filter_for_project_all_tickets(&prev_filter);
        assert!(next_filter.include_done);
        assert!(next_filter.query.is_empty());
        assert!(next_filter.stage.is_none());
        assert!(next_filter.project.is_none());
        assert!(next_filter.repo.is_none());

        let rows = build_ticket_table_rows(&state, Some(&project), &next_filter, now);
        assert_eq!(rows.len(), 2);
        let open_row = rows.iter().find(|r| r.ticket.key == "TP-101").unwrap();
        let done_row = rows.iter().find(|r| r.ticket.key == "TP-100").unwrap();
        assert_eq!(open_row.done_date, None);
        assert_eq!(format_ticket_done_date(open_row.done_date.as_deref()), "-");
        assert_eq!(done_row.done_date.as_deref(), Some("2026-12-01"));
        assert_eq!(
            format_ticket_done_date(done_row.done_date.as_deref()),
            "2026-12-01"
        );
        assert_eq!(
            format_ticket_done_date(Some("2026-12-03T23:59:59+09:00")),
            "2026-12-03"
        );
        assert_eq!(format_ticket_done_date(Some("")), "-");
    }
}
