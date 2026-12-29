use crate::board::{project_label, stage_meta};
use crate::milestone::extract_milestones;
use crate::profile::{ServerProfile, format_profile_host};
use crate::types::{DashboardState, Project};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaletteKind {
    Screen,
    Project,
    Ticket,
    Milestone,
    Profile,
}

impl PaletteKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Screen => "화면",
            Self::Project => "프로젝트",
            Self::Ticket => "티켓",
            Self::Milestone => "마일스톤",
            Self::Profile => "서버 프로필",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteTarget {
    Screen(String),
    Project { project_id: String },
    Ticket { key: String, gid: String },
    Milestone { gid: String },
    Profile { profile_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteItem {
    pub id: String,
    pub kind: PaletteKind,
    pub label: String,
    pub subtitle: String,
    pub hint: String,
    pub target: PaletteTarget,
    /// Lowercase searchable text including key, repo names, aliases, host, etc.
    pub search_text: String,
    /// Prefix-matchable primary text (e.g. bare project name or ticket key).
    pub primary_match: String,
    /// True for starred projects / active items shown first when query is empty.
    pub starred: bool,
    /// Ordering key for empty-query default view (lower comes first).
    pub default_rank: u32,
}

pub struct PaletteInput<'a> {
    pub projects: &'a [Project],
    pub starred_project_ids: &'a [String],
    pub dashboard: Option<&'a DashboardState>,
    pub profiles: &'a [ServerProfile],
    pub active_profile_id: Option<&'a str>,
}

const DEFAULT_SCREENS: &[(&str, &str, &str)] = &[
    ("inbox", "수신함", "알림 · 안 읽은 대화"),
    ("chat", "전체 대화", "모든 프로젝트 질의 · 초안 생성"),
    ("board", "보드", "칸반 보드 · 리뷰 · 승인"),
    ("tickets", "전체 티켓", "검색 · 필터 · 테이블"),
    ("blocked", "막힘 티켓", "막힘 이력 타임라인 · 답장"),
    ("milestones", "마일스톤", "하위작업 · dev 서버 · 완료"),
    ("release", "배포", "staging · 프로덕션 릴리스"),
    ("office", "작업실", "레포별 파이프라인 · 활성 에이전트"),
    ("automations", "자동화", "루틴 · AI 빌더 · 실행 모니터링"),
    ("gardener", "정원사", "반복 실수 분석 · 제안 승인 · 리뷰 지적"),
    ("monitoring", "모니터링", "지표 · 리뷰 · 로그 · 시스템 자동화 · 설정 이력"),
    ("metrics", "지표", "도달률 · 토큰 · 작업/리뷰 시간 · CI/CD · 채팅 압축"),
    ("model-eval", "모델 평가", "실운영 모델 비교 · 골든셋 벤치마크"),
    ("dispatch", "배차 담당", "티켓 배정 · 작업 시작 · 배차 자동화 로그"),
    ("reviews", "리뷰어", "PR AI 리뷰 목록 · 판정 · 본문"),
    ("deploy", "배포 담당", "승인 · staging 머지 · 배포 자동화 로그"),
    ("cleanup", "청소부", "워크트리 · 브랜치 정리 자동화 로그"),
    ("log", "전체 로그", "이벤트 · tp tick 자동화 스냅샷"),
    ("system-jobs", "시스템 자동화", "launchd · cron · Codex 앱 로그"),
    ("history", "설정 이력", "전역 · 저장소 · 프로젝트 변경 내역"),
    ("help", "도움말", "사용 설명서 · 목차 · 마크다운"),
    ("settings", "설정", "프로필 · 테마 · 앱 업데이트"),
];

fn bare_name(name: &str) -> String {
    let trimmed = name.trim();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0 && i < bytes.len() && (bytes[i] == b'_' || bytes[i] == b'-') {
        trimmed[i + 1..].to_lowercase()
    } else {
        trimmed.to_lowercase()
    }
}

pub fn build_palette_items(input: &PaletteInput<'_>) -> Vec<PaletteItem> {
    let mut items = Vec::new();
    let starred_set: HashSet<&str> = input
        .starred_project_ids
        .iter()
        .map(String::as_str)
        .collect();

    // 1. Projects (starred first, then 5 most recently active, then the rest)
    let mut starred_projects: Vec<&Project> = input
        .projects
        .iter()
        .filter(|p| starred_set.contains(p.id.as_str()))
        .collect();
    starred_projects.sort_by(|a, b| a.name.cmp(&b.name));

    let mut recent_projects: Vec<&Project> = input
        .projects
        .iter()
        .filter(|p| !starred_set.contains(p.id.as_str()) && p.last_at.as_deref().is_some_and(|s| !s.is_empty()))
        .collect();
    recent_projects.sort_by(|a, b| b.last_at.cmp(&a.last_at));
    recent_projects.truncate(5);
    let recent_ids: HashSet<&str> = recent_projects.iter().map(|p| p.id.as_str()).collect();

    let mut other_projects: Vec<&Project> = input
        .projects
        .iter()
        .filter(|p| !starred_set.contains(p.id.as_str()) && !recent_ids.contains(p.id.as_str()))
        .collect();
    other_projects.sort_by(|a, b| a.name.cmp(&b.name));

    let mut rank = 0u32;
    for p in starred_projects
        .into_iter()
        .chain(recent_projects)
        .chain(other_projects)
    {
        let is_starred = starred_set.contains(p.id.as_str());
        let repo_names: Vec<&str> = p.repos.iter().map(|r| r.name.as_str()).collect();
        let search_text = format!(
            "{} {} {}",
            p.name.to_lowercase(),
            p.id.to_lowercase(),
            repo_names.join(" ").to_lowercase()
        );
        items.push(PaletteItem {
            id: format!("project:{}", p.id),
            kind: PaletteKind::Project,
            label: p.name.clone(),
            subtitle: repo_names.join(" · "),
            hint: if is_starred {
                "별표 프로젝트".to_string()
            } else {
                "프로젝트".to_string()
            },
            target: PaletteTarget::Project {
                project_id: p.id.clone(),
            },
            search_text,
            primary_match: bare_name(&p.name),
            starred: is_starred,
            default_rank: rank,
        });
        rank += 1;
    }

    // 2. Screens
    for (key, label, subtitle) in DEFAULT_SCREENS {
        items.push(PaletteItem {
            id: format!("screen:{key}"),
            kind: PaletteKind::Screen,
            label: (*label).to_string(),
            subtitle: (*subtitle).to_string(),
            hint: "화면".to_string(),
            target: PaletteTarget::Screen((*key).to_string()),
            search_text: format!("{} {} {}", label.to_lowercase(), key, subtitle.to_lowercase()),
            primary_match: label.to_lowercase(),
            starred: false,
            default_rank: 1000 + rank,
        });
        rank += 1;
    }

    // 3. Milestones & Tickets from DashboardState
    if let Some(dashboard) = input.dashboard {
        let milestones = extract_milestones(dashboard);
        for (idx, ms) in milestones.iter().enumerate() {
            let status_hint = if ms.finished { "완료" } else { "진행 중" };
            let subtitle = match ms.project.as_deref().filter(|s| !s.is_empty()) {
                Some(proj) => format!("{proj} · {}", ms.branch),
                None => ms.branch.clone(),
            };
            items.push(PaletteItem {
                id: format!("milestone:{}", ms.gid),
                kind: PaletteKind::Milestone,
                label: ms.name.clone(),
                subtitle: subtitle.clone(),
                hint: format!("마일스톤 · {status_hint}"),
                target: PaletteTarget::Milestone {
                    gid: ms.gid.clone(),
                },
                search_text: format!(
                    "{} {} {} {}",
                    ms.name.to_lowercase(),
                    ms.branch.to_lowercase(),
                    subtitle.to_lowercase(),
                    ms.gid.to_lowercase()
                ),
                primary_match: ms.name.to_lowercase(),
                starred: false,
                default_rank: 2000 + idx as u32,
            });
        }

        for (idx, ticket) in dashboard.tickets.iter().enumerate() {
            let (stage_label, _) = stage_meta(&ticket.stage);
            let proj = project_label(ticket.project_name.as_deref());
            items.push(PaletteItem {
                id: format!("ticket:{}", ticket.gid),
                kind: PaletteKind::Ticket,
                label: format!("{} {}", ticket.key, ticket.name),
                subtitle: proj.clone(),
                hint: format!("티켓 · {stage_label}"),
                target: PaletteTarget::Ticket {
                    key: ticket.key.clone(),
                    gid: ticket.gid.clone(),
                },
                search_text: format!(
                    "{} {} {} {} {}",
                    ticket.key.to_lowercase(),
                    ticket.name.to_lowercase(),
                    proj.to_lowercase(),
                    ticket.stage.to_lowercase(),
                    stage_label.to_lowercase()
                ),
                primary_match: ticket.key.to_lowercase(),
                starred: false,
                default_rank: 3000 + idx as u32,
            });
        }
    }

    // 4. Server Profiles
    for (idx, profile) in input.profiles.iter().enumerate() {
        let is_active = input.active_profile_id == Some(profile.id.as_str());
        let host = format_profile_host(&profile.url);
        let name = profile.display_name().to_string();
        items.push(PaletteItem {
            id: format!("profile:{}", profile.id),
            kind: PaletteKind::Profile,
            label: name.clone(),
            subtitle: host.clone(),
            hint: if is_active {
                "현재 서버".to_string()
            } else {
                "서버 전환".to_string()
            },
            target: PaletteTarget::Profile {
                profile_id: profile.id.clone(),
            },
            search_text: format!(
                "{} {} {} {}",
                name.to_lowercase(),
                host.to_lowercase(),
                profile.url.to_lowercase(),
                profile.login.as_deref().unwrap_or("").to_lowercase()
            ),
            primary_match: name.to_lowercase(),
            starred: is_active,
            default_rank: 4000 + idx as u32,
        });
    }

    items
}

/// Filter and rank palette items for the given search query.
pub fn filter_palette_items(items: &[PaletteItem], query: &str, limit: usize) -> Vec<PaletteItem> {
    let trimmed = query.trim().to_lowercase();
    if trimmed.is_empty() {
        // Empty query: show projects + screens + up to 5 milestones + profiles (skip dumping all tickets)
        let mut out: Vec<PaletteItem> = Vec::new();
        let mut milestone_count = 0usize;
        for item in items {
            match item.kind {
                PaletteKind::Ticket => continue,
                PaletteKind::Milestone => {
                    if milestone_count >= 5 {
                        continue;
                    }
                    milestone_count += 1;
                    out.push(item.clone());
                }
                _ => out.push(item.clone()),
            }
            if out.len() >= limit {
                break;
            }
        }
        return out;
    }

    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    let mut scored: Vec<(u8, u32, &PaletteItem)> = items
        .iter()
        .filter(|item| tokens.iter().all(|tok| item.search_text.contains(tok)))
        .map(|item| {
            let prefix_rank = if item.primary_match == trimmed {
                0
            } else if item.primary_match.starts_with(&trimmed)
                || item.label.to_lowercase().starts_with(&trimmed)
            {
                1
            } else {
                2
            };
            let kind_rank = match item.kind {
                PaletteKind::Project => 0,
                PaletteKind::Screen => 1,
                PaletteKind::Ticket => 2,
                PaletteKind::Milestone => 3,
                PaletteKind::Profile => 4,
            };
            (prefix_rank * 10 + kind_rank, item.default_rank, item)
        })
        .collect();

    scored.sort_by_key(|(score, rank, _)| (*score, *rank));
    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, item)| item.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::ProfileColor;
    use crate::types::{ProjectRepo, Ticket};

    fn sample_input() -> (Vec<Project>, Vec<String>, DashboardState, Vec<ServerProfile>) {
        let projects = vec![
            Project {
                id: "p1".to_string(),
                name: "330_toothpaste".to_string(),
                repos: vec![ProjectRepo {
                    name: "toothpaste".to_string(),
                    ..Default::default()
                }],
                last_at: Some("2026-12-15T12:00:00Z".to_string()),
                ..Default::default()
            },
            Project {
                id: "p2".to_string(),
                name: "100_alpha".to_string(),
                repos: vec![ProjectRepo {
                    name: "alpha-web".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        ];
        let starred = vec!["p2".to_string()];
        let dashboard = DashboardState {
            tickets: vec![
                Ticket {
                    gid: "t1".to_string(),
                    key: "TP-415".to_string(),
                    name: "GPUI 커맨드 팔레트 구현".to_string(),
                    project_name: Some("330_toothpaste".to_string()),
                    stage: "in_progress".to_string(),
                    ..Default::default()
                },
                Ticket {
                    gid: "ms:parent1:toothpaste".to_string(),
                    key: "TP-406".to_string(),
                    name: "GPUI 데스크톱 마일스톤".to_string(),
                    parent_gid: Some("parent1".to_string()),
                    parent_name: Some("GPUI 데스크톱 마일스톤".to_string()),
                    stage: "collecting".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let profiles = vec![ServerProfile {
            id: "prof-1".to_string(),
            name: "Oracle Prod".to_string(),
            url: "https://tp.example.dev".to_string(),
            color: ProfileColor::Info,
            login: Some("alice".to_string()),
            meta: None,
            meta_legacy: false,
        }];
        (projects, starred, dashboard, profiles)
    }

    #[test]
    fn empty_query_shows_starred_projects_screens_and_profiles() {
        let (projects, starred, dashboard, profiles) = sample_input();
        let items = build_palette_items(&PaletteInput {
            projects: &projects,
            starred_project_ids: &starred,
            dashboard: Some(&dashboard),
            profiles: &profiles,
            active_profile_id: Some("prof-1"),
        });
        let filtered = filter_palette_items(&items, "", 40);
        // Starred project comes first
        assert_eq!(filtered[0].id, "project:p2");
        assert!(filtered[0].starred);
        // Screens are included
        assert!(filtered.iter().any(|i| i.id == "screen:board"));
        assert!(filtered.iter().any(|i| i.id == "screen:tickets"));
        // Profiles are included
        assert!(filtered.iter().any(|i| i.id == "profile:prof-1"));
        // Tickets are omitted on empty query to avoid flooding
        assert!(!filtered.iter().any(|i| i.kind == PaletteKind::Ticket));
    }

    #[test]
    fn searches_tickets_by_key_and_title_projects_by_bare_name_and_profiles_by_host() {
        let (projects, starred, dashboard, profiles) = sample_input();
        let items = build_palette_items(&PaletteInput {
            projects: &projects,
            starred_project_ids: &starred,
            dashboard: Some(&dashboard),
            profiles: &profiles,
            active_profile_id: Some("prof-1"),
        });

        let by_key = filter_palette_items(&items, "tp-415", 20);
        assert_eq!(by_key.len(), 1);
        assert_eq!(by_key[0].kind, PaletteKind::Ticket);

        let by_bare = filter_palette_items(&items, "tooth", 20);
        assert_eq!(by_bare[0].id, "project:p1");

        let by_host = filter_palette_items(&items, "example.dev", 20);
        assert_eq!(by_host.len(), 1);
        assert_eq!(by_host[0].kind, PaletteKind::Profile);

        let by_screen = filter_palette_items(&items, "막힘", 20);
        assert!(by_screen.iter().any(|i| i.id == "screen:blocked"));

        let by_eval = filter_palette_items(&items, "모델 평가", 20);
        assert!(by_eval.iter().any(|i| i.id == "screen:model-eval"));

        let by_dispatch = filter_palette_items(&items, "배차 담당", 20);
        assert!(by_dispatch.iter().any(|i| i.id == "screen:dispatch"));

        let by_deploy = filter_palette_items(&items, "배포 담당", 20);
        assert!(by_deploy.iter().any(|i| i.id == "screen:deploy"));

        let by_cleanup = filter_palette_items(&items, "청소부", 20);
        assert!(by_cleanup.iter().any(|i| i.id == "screen:cleanup"));
    }
}
