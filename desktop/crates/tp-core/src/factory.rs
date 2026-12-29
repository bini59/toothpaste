use crate::board::{PENDING_STAGES, ticket_repos};
use crate::monitoring::TickAutomationsResponse;
use crate::release::{LIVE_RELEASE_STATUSES, latest_pr_for_ticket};
use crate::types::{CheckRow, DashboardState, RunState, Ticket};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Number of animation frames in one full cycle (LCM of 2, 4, 6).
pub const FACTORY_ANIM_FRAMES: usize = 12;

/// Isometric tile width in native art pixels.
pub const FACTORY_TILE_W: f32 = 32.0;
/// Isometric tile height in native art pixels.
pub const FACTORY_TILE_H: f32 = 16.0;
/// Back wall height in native art pixels.
pub const FACTORY_WALL_H: f32 = 58.0;
const FACTORY_PAD: f32 = 12.0;

const FLOOR_W: f32 = 12.8;
const TOP_MARGIN: f32 = 0.8;
const CRATE_STEP: f32 = 1.5;
const BENCH_STEP: f32 = 1.4;
const OPEN_LANE_DEPTH: f32 = 2.8;
const SHUT_LANE_DEPTH: f32 = 0.8;
const BELT_X: f32 = 5.1;

/// Back-wall span (grid x) of the release schedule board.
pub const FACTORY_BOARD_SPAN: (f32, f32) = (6.3, 12.5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelFamily {
    Grey,
    Primary,
    Secondary,
    Success,
    Warning,
    Danger,
    Info,
}

/// Semantic theme color token resolved against the active light/dark `TpPalette`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PixelColorToken {
    pub family: PixelFamily,
    pub shade: u16,
}

impl PixelColorToken {
    pub const fn new(family: PixelFamily, shade: u16) -> Self {
        Self { family, shade }
    }
    pub const fn grey(shade: u16) -> Self {
        Self::new(PixelFamily::Grey, shade)
    }
    pub const fn primary(shade: u16) -> Self {
        Self::new(PixelFamily::Primary, shade)
    }
    pub const fn success(shade: u16) -> Self {
        Self::new(PixelFamily::Success, shade)
    }
    pub const fn warning(shade: u16) -> Self {
        Self::new(PixelFamily::Warning, shade)
    }
    pub const fn danger(shade: u16) -> Self {
        Self::new(PixelFamily::Danger, shade)
    }
    pub const fn info(shade: u16) -> Self {
        Self::new(PixelFamily::Info, shade)
    }
}

pub fn repo_color_family(repo: &str) -> PixelFamily {
    const FAMILIES: [PixelFamily; 4] = [
        PixelFamily::Success,
        PixelFamily::Secondary,
        PixelFamily::Primary,
        PixelFamily::Info,
    ];
    let hash = repo
        .encode_utf16()
        .fold(7u32, |h, c| h.wrapping_mul(31).wrapping_add(u32::from(c)));
    FAMILIES[(hash as usize) % FAMILIES.len()]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactoryLight {
    Pass,
    Fail,
    Run,
    None,
}

impl FactoryLight {
    pub const fn color(self, blink: bool) -> PixelColorToken {
        match self {
            Self::Pass => PixelColorToken::success(400),
            Self::Fail => PixelColorToken::danger(500),
            Self::Run => {
                if blink {
                    PixelColorToken::warning(300)
                } else {
                    PixelColorToken::warning(600)
                }
            }
            Self::None => PixelColorToken::grey(500),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactoryBenchStage {
    Dispatched,
    InProgress,
    Blocked,
}

impl FactoryBenchStage {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dispatched => "투입됨",
            Self::InProgress => "작업 중",
            Self::Blocked => "막힘",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactorySpot {
    AgentDone,
    PrOpen,
    Reviewed,
    Approving,
    Rework,
    Conflict,
    Milestone,
    MsHold,
    Collecting,
    Staged,
    Merged,
    Deploying,
}

impl FactorySpot {
    pub fn from_stage(stage: &str) -> Option<Self> {
        match stage {
            "agent_done" => Some(Self::AgentDone),
            "pr_open" => Some(Self::PrOpen),
            "reviewed" => Some(Self::Reviewed),
            "approving" => Some(Self::Approving),
            "rework" => Some(Self::Rework),
            "conflict" => Some(Self::Conflict),
            "milestone" => Some(Self::Milestone),
            "ms_hold" => Some(Self::MsHold),
            "collecting" => Some(Self::Collecting),
            "staged" => Some(Self::Staged),
            "merged" => Some(Self::Merged),
            "deploying" => Some(Self::Deploying),
            _ => None,
        }
    }

    pub const fn is_milestone_spot(self) -> bool {
        matches!(self, Self::Milestone | Self::MsHold | Self::Collecting)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactoryCrateReason {
    Queued,
    WaitingDep,
    NeedsRepo,
    Unmapped,
}

impl FactoryCrateReason {
    pub const ALL: [Self; 4] = [
        Self::Queued,
        Self::WaitingDep,
        Self::NeedsRepo,
        Self::Unmapped,
    ];

    pub const fn stage_name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::WaitingDep => "waiting_dep",
            Self::NeedsRepo => "needs_repo",
            Self::Unmapped => "unmapped",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Queued => "투입 대기",
            Self::WaitingDep => "선행 작업 대기",
            Self::NeedsRepo => "레포 선택 필요",
            Self::Unmapped => "매핑 없음",
        }
    }

    pub const fn tag_color(self) -> PixelColorToken {
        match self {
            Self::Queued => PixelColorToken::info(400),
            Self::WaitingDep => PixelColorToken::warning(400),
            Self::NeedsRepo | Self::Unmapped => PixelColorToken::danger(400),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactoryCrewKey {
    Dispatch,
    Review,
    Diff,
    Release,
    Cleanup,
}

impl FactoryCrewKey {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Dispatch => "dispatch",
            Self::Review => "review",
            Self::Diff => "diff",
            Self::Release => "release",
            Self::Cleanup => "cleanup",
        }
    }

    pub const fn color_family(self) -> PixelFamily {
        match self {
            Self::Dispatch => PixelFamily::Warning,
            Self::Review => PixelFamily::Info,
            Self::Diff => PixelFamily::Secondary,
            Self::Release => PixelFamily::Primary,
            Self::Cleanup => PixelFamily::Success,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactoryCrewStatus {
    Run,
    Skip,
    Fail,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryRepo {
    pub name: String,
    pub tool: String,
    pub agent: String,
    pub gates: Vec<String>,
    pub train: bool,
    pub max_rework: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryBench {
    pub gid: String,
    pub key: String,
    pub name: String,
    pub repo: String,
    pub tool: String,
    pub agent: String,
    pub stage: FactoryBenchStage,
    pub ws_comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryItem {
    pub gid: String,
    pub key: String,
    pub name: String,
    pub repo: String,
    pub at: FactorySpot,
    pub lights: Vec<FactoryLight>,
    pub round: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryCrate {
    pub reason: FactoryCrateReason,
    pub count: usize,
    pub gids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryCrew {
    pub key: FactoryCrewKey,
    pub name: &'static str,
    pub status: FactoryCrewStatus,
    pub note: String,
    pub last_run_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FactoryReleaseBoard {
    pub days: String,
    pub at: String,
    pub window: u64,
    pub next: String,
    pub hold: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FactoryScene {
    pub max_runs: usize,
    pub release: FactoryReleaseBoard,
    pub repos: Vec<FactoryRepo>,
    pub benches: Vec<FactoryBench>,
    pub crates: Vec<FactoryCrate>,
    pub items: Vec<FactoryItem>,
    pub crew: Vec<FactoryCrew>,
    pub stray: usize,
    pub stray_gids: Vec<String>,
}

/// Floor footprint `[x0, y0, x1, y1]` in isometric grid units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FactoryRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl FactoryRect {
    pub const fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    pub fn square(cx: f32, cy: f32, r: f32) -> Self {
        Self::new(cx - r, cy - r, cx + r, cy + r)
    }

    pub fn center_x(self) -> f32 {
        (self.x0 + self.x1) * 0.5
    }

    pub fn center_y(self) -> f32 {
        (self.y0 + self.y1) * 0.5
    }

    pub fn overlaps(self, other: Self) -> bool {
        const EPS: f32 = 1e-4;
        self.x0 + EPS < other.x1
            && other.x0 + EPS < self.x1
            && self.y0 + EPS < other.y1
            && other.y0 + EPS < self.y1
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FactoryPt {
    pub x: f32,
    pub y: f32,
}

impl FactoryPt {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Bounding box in native art pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FactoryCanvasBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl FactoryCanvasBox {
    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn area(self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactoryCrateSlot {
    pub crate_pile: FactoryCrate,
    pub rect: FactoryRect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactoryBenchSlot {
    pub bench: Option<FactoryBench>,
    pub rect: FactoryRect,
    pub worker: FactoryRect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactoryLaneLayout {
    pub repo: FactoryRepo,
    pub center_y: f32,
    pub open: bool,
    pub belt: FactoryRect,
    pub rework: Option<FactoryRect>,
    pub posts: Option<[FactoryRect; 2]>,
    pub pallet: Option<FactoryRect>,
    pub shelf: Option<FactoryRect>,
    pub dock: Option<FactoryRect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactoryCrewSlot {
    pub crew: FactoryCrew,
    pub rect: FactoryRect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactoryLayout {
    pub width: f32,
    pub height: f32,
    pub crates: Vec<FactoryCrateSlot>,
    pub benches: Vec<FactoryBenchSlot>,
    pub collector: FactoryRect,
    pub lanes: Vec<FactoryLaneLayout>,
    pub crew: Vec<FactoryCrewSlot>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FactoryProjection {
    pub width: u32,
    pub height: u32,
    pub origin_x: f32,
    pub origin_y: f32,
}

impl FactoryProjection {
    pub fn project(&self, gx: f32, gy: f32, z: f32) -> FactoryPt {
        FactoryPt::new(
            self.origin_x + ((gx - gy) * FACTORY_TILE_W) * 0.5,
            self.origin_y + ((gx + gy) * FACTORY_TILE_H) * 0.5 - z,
        )
    }

    /// Screen bounding box (art px) of a floor footprint `height_px` art px tall.
    pub fn bbox(&self, rect: FactoryRect, height_px: f32) -> FactoryCanvasBox {
        let l = self.project(rect.x0, rect.y1, 0.0).x;
        let r = self.project(rect.x1, rect.y0, 0.0).x;
        let t = self.project(rect.x0, rect.y0, height_px).y;
        let b = self.project(rect.x1, rect.y1, 0.0).y;
        FactoryCanvasBox {
            x: l,
            y: t,
            w: (r - l).max(1.0),
            h: (b - t).max(1.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FactoryTarget {
    Tickets {
        title: String,
        gids: Vec<String>,
    },
    Gate {
        repo: String,
        gates: Vec<String>,
        gids: Vec<String>,
    },
    Robot {
        key: FactoryCrewKey,
        name: String,
        note: String,
        status: FactoryCrewStatus,
    },
    Truck {
        repo: String,
        train: bool,
        deploying_gids: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactoryHitArea {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub foot: FactoryRect,
    pub height_px: f32,
    pub bounds: FactoryCanvasBox,
    pub target: FactoryTarget,
    pub is_blocked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactoryLabel {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub color: PixelColorToken,
    pub hit_id: Option<String>,
    pub align_start: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactoryRasterFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<PixelColorToken>,
    pub labels: Vec<FactoryLabel>,
    pub hits: Vec<FactoryHitArea>,
}

impl FactoryRasterFrame {
    /// Convert the rasterized pixel grid into an integer-scaled BGRA buffer suitable for GPUI `RenderImage`.
    pub fn to_bgra_scaled(
        &self,
        scale: u32,
        resolve: impl Fn(PixelColorToken) -> [u8; 4],
    ) -> (u32, u32, Vec<u8>) {
        let s = scale.max(1);
        let out_w = self.width * s;
        let out_h = self.height * s;
        let mut out = vec![0u8; (out_w as usize) * (out_h as usize) * 4];
        let src_w = self.width as usize;
        let dst_stride = (out_w as usize) * 4;
        for sy in 0..(self.height as usize) {
            let row_offset = sy * src_w;
            for sx in 0..src_w {
                let bgra = resolve(self.pixels[row_offset + sx]);
                let dx0 = sx * (s as usize);
                for dy in 0..(s as usize) {
                    let dst_row = (sy * (s as usize) + dy) * dst_stride;
                    for dx in 0..(s as usize) {
                        let idx = dst_row + (dx0 + dx) * 4;
                        out[idx..idx + 4].copy_from_slice(&bgra);
                    }
                }
            }
        }
        (out_w, out_h, out)
    }
}

fn check_rows_light(rows: &[CheckRow]) -> FactoryLight {
    if rows.is_empty() {
        return FactoryLight::None;
    }
    if rows
        .iter()
        .any(|r| matches!(r.status.as_str(), "fail" | "timeout" | "error"))
    {
        return FactoryLight::Fail;
    }
    if rows
        .iter()
        .any(|r| matches!(r.status.as_str(), "running" | "ci_pending"))
    {
        return FactoryLight::Run;
    }
    FactoryLight::Pass
}

fn format_release_days(weekdays: &[i64]) -> String {
    const DAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];
    if weekdays == [0, 1, 2, 3, 4] {
        return "평일".to_string();
    }
    if weekdays.len() == 7 {
        return "매일".to_string();
    }
    weekdays
        .iter()
        .filter_map(|&d| usize::try_from(d).ok().and_then(|i| DAYS.get(i).copied()))
        .collect::<Vec<_>>()
        .join("·")
}

fn crew_from_tick(
    snap: Option<&TickAutomationsResponse>,
    key: FactoryCrewKey,
    name: &'static str,
) -> FactoryCrew {
    let key_id = key.id();
    let auto = snap.and_then(|s| s.automations.iter().find(|a| a.id == key_id));
    let last_status = snap
        .and_then(|s| s.items.iter().find(|i| i.automation_id == key_id))
        .and_then(|i| i.usage_summary.as_ref())
        .and_then(|u| u.last_run_status.as_deref())
        .unwrap_or("");
    let last_run_at = auto
        .and_then(|a| a.last_run_at.as_ref())
        .and_then(|v| match v {
            Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        });

    let Some(a) = auto else {
        return FactoryCrew {
            key,
            name,
            status: FactoryCrewStatus::Off,
            note: "기록 없음".to_string(),
            last_run_at,
        };
    };
    if !a.enabled {
        return FactoryCrew {
            key,
            name,
            status: FactoryCrewStatus::Off,
            note: "꺼짐".to_string(),
            last_run_at,
        };
    }
    let lower = last_status.to_lowercase();
    if lower.contains("fail") || lower.contains("error") {
        FactoryCrew {
            key,
            name,
            status: FactoryCrewStatus::Fail,
            note: "실패".to_string(),
            last_run_at,
        }
    } else if last_status == "running" {
        FactoryCrew {
            key,
            name,
            status: FactoryCrewStatus::Run,
            note: "실행 중".to_string(),
            last_run_at,
        }
    } else {
        let note = match last_status {
            "skipped_precheck" => "할 일 없음".to_string(),
            "completed" => "완료".to_string(),
            "" => "대기".to_string(),
            other => other.to_string(),
        };
        FactoryCrew {
            key,
            name,
            status: FactoryCrewStatus::Skip,
            note,
            last_run_at,
        }
    }
}

/// Build the pure factory scene from `DashboardState` and optional `TickAutomationsResponse`.
/// When `repo_filter` is `Some(name)` and non-empty, repos/benches/items/crates are filtered to that repo.
pub fn build_factory_scene(
    state: &DashboardState,
    automations: Option<&TickAutomationsResponse>,
    repo_filter: Option<&str>,
) -> FactoryScene {
    let filter_repo = repo_filter.map(str::trim).filter(|s| !s.is_empty());

    let max_runs = state
        .meta
        .settings
        .get("max_active_runs")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;

    let rel = state.meta.settings.get("release");
    let rel_weekdays: Vec<i64> = rel
        .and_then(|v| v.get("weekdays"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    let rel_at = rel
        .and_then(|v| v.get("at"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let rel_window = rel
        .and_then(|v| v.get("window_min"))
        .and_then(Value::as_u64)
        .unwrap_or(0);

    let all_repos: Vec<FactoryRepo> = state
        .repos
        .iter()
        .map(|r| {
            let mut gates = r.checks.clone();
            if r.ci {
                gates.push("CI".to_string());
            }
            let train = r
                .deploy
                .as_ref()
                .and_then(|d| d.get("train"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let agent = match r.agent.model.as_deref() {
                Some(m) if !m.is_empty() && !r.agent.tool.is_empty() => {
                    format!("{}·{}", r.agent.tool, m)
                }
                _ => r.agent.tool.clone(),
            };
            FactoryRepo {
                name: r.name.clone(),
                tool: r.agent.tool.clone(),
                agent,
                gates,
                train,
                max_rework: r.max_rework,
            }
        })
        .collect();

    let repos: Vec<FactoryRepo> = match filter_repo {
        Some(target) => all_repos
            .into_iter()
            .filter(|r| r.name == target)
            .collect(),
        None => all_repos,
    };
    let by_name: HashMap<&str, &FactoryRepo> =
        repos.iter().map(|r| (r.name.as_str(), r)).collect();

    let latest_run_for = |gid: &str| {
        let active = state
            .runs
            .iter()
            .rev()
            .find(|r| r.ticket_gid == gid && r.state.as_deref() == Some(RunState::Active.as_str()));
        active.or_else(|| state.runs.iter().rev().find(|r| r.ticket_gid == gid))
    };

    let repo_of = |t: &Ticket| -> Option<String> {
        latest_run_for(&t.gid)
            .map(|r| r.repo.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                latest_pr_for_ticket(state, &t.gid)
                    .map(|p| p.repo.clone())
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| ticket_repos(state, t).into_iter().next())
    };

    let mut bench_rows: Vec<(String, FactoryBench)> = Vec::new();
    for t in &state.tickets {
        let stage = match t.stage.as_str() {
            "dispatched" => FactoryBenchStage::Dispatched,
            "in_progress" => FactoryBenchStage::InProgress,
            "blocked" => FactoryBenchStage::Blocked,
            _ => continue,
        };
        let Some(run) = latest_run_for(&t.gid) else {
            continue;
        };
        if let Some(target) = filter_repo
            && run.repo != target
        {
            continue;
        }
        let repo_meta = by_name.get(run.repo.as_str()).copied();
        bench_rows.push((
            run.created_at.clone(),
            FactoryBench {
                gid: t.gid.clone(),
                key: t.key.clone(),
                name: t.name.clone(),
                repo: run.repo.clone(),
                tool: repo_meta.map(|r| r.tool.clone()).unwrap_or_default(),
                agent: repo_meta.map(|r| r.agent.clone()).unwrap_or_default(),
                stage,
                ws_comment: run.ws_comment.clone(),
            },
        ));
    }
    bench_rows.sort_by(|a, b| a.0.cmp(&b.0));
    let benches: Vec<FactoryBench> = bench_rows.into_iter().map(|(_, b)| b).collect();

    let mut items = Vec::new();
    let mut stray_gids = Vec::new();
    for t in &state.tickets {
        let Some(spot) = FactorySpot::from_stage(&t.stage) else {
            continue;
        };
        let repo = repo_of(t);
        if let Some(target) = filter_repo
            && repo.as_deref() != Some(target)
        {
            continue;
        }
        let Some(repo_name) = repo else {
            stray_gids.push(t.gid.clone());
            continue;
        };
        let Some(repo_meta) = by_name.get(repo_name.as_str()).copied() else {
            if filter_repo.is_none() {
                stray_gids.push(t.gid.clone());
            }
            continue;
        };
        let pr = latest_pr_for_ticket(state, &t.gid);
        let lights = if spot == FactorySpot::PrOpen {
            let rows = pr
                .and_then(|p| p.checks.as_ref())
                .map(|c| c.rows.as_slice())
                .unwrap_or(&[]);
            repo_meta
                .gates
                .iter()
                .map(|g| {
                    if g == "CI" {
                        check_rows_light(rows)
                    } else {
                        let matching: Vec<CheckRow> =
                            rows.iter().filter(|r| r.name == *g).cloned().collect();
                        check_rows_light(&matching)
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        let round = if spot == FactorySpot::Rework {
            pr.map(|p| p.rework_count).unwrap_or(0)
        } else {
            0
        };
        items.push(FactoryItem {
            gid: t.gid.clone(),
            key: t.key.clone(),
            name: t.name.clone(),
            repo: repo_name,
            at: spot,
            lights,
            round,
        });
    }

    let mut crates = Vec::new();
    for reason in FactoryCrateReason::ALL {
        let stage_name = reason.stage_name();
        debug_assert!(PENDING_STAGES.contains(&stage_name));
        let gids: Vec<String> = state
            .tickets
            .iter()
            .filter(|t| t.stage == stage_name)
            .filter(|t| match filter_repo {
                Some(target) => {
                    let repos_for_ticket = ticket_repos(state, t);
                    repos_for_ticket.iter().any(|r| r == target)
                }
                None => true,
            })
            .map(|t| t.gid.clone())
            .collect();
        if !gids.is_empty() {
            crates.push(FactoryCrate {
                reason,
                count: gids.len(),
                gids,
            });
        }
    }

    let live_release = state
        .releases
        .iter()
        .any(|r| LIVE_RELEASE_STATUSES.contains(&r.status.as_str()));
    let latest_rel = state.releases.first();
    let latest_rel_at = latest_rel.and_then(|r| {
        r.finished_at
            .clone()
            .or_else(|| r.started_at.clone())
            .or_else(|| r.requested_at.clone())
    });
    let recent_release_failure = latest_rel
        .filter(|rel| matches!(rel.status.as_str(), "failed" | "aborted"))
        .filter(|_| {
            latest_rel_at
                .as_deref()
                .and_then(|ts| DateTime::parse_from_rfc3339(ts).ok())
                .map(|dt| (Utc::now() - dt.with_timezone(&Utc)).num_seconds() < 86_400)
                .unwrap_or(false)
        });

    let release_crew = if state.meta.release_hold {
        FactoryCrew {
            key: FactoryCrewKey::Release,
            name: "출하",
            status: FactoryCrewStatus::Off,
            note: "보류".to_string(),
            last_run_at: latest_rel_at,
        }
    } else if live_release {
        FactoryCrew {
            key: FactoryCrewKey::Release,
            name: "출하",
            status: FactoryCrewStatus::Run,
            note: "출하 중".to_string(),
            last_run_at: latest_rel_at,
        }
    } else if let Some(rel_item) = recent_release_failure {
        FactoryCrew {
            key: FactoryCrewKey::Release,
            name: "출하",
            status: FactoryCrewStatus::Fail,
            note: format!("{} 실패", rel_item.repo),
            last_run_at: latest_rel_at,
        }
    } else {
        FactoryCrew {
            key: FactoryCrewKey::Release,
            name: "출하",
            status: FactoryCrewStatus::Skip,
            note: if state.meta.next_release_at.is_empty() {
                "대기".to_string()
            } else {
                format!("다음 {}", state.meta.next_release_at)
            },
            last_run_at: latest_rel_at,
        }
    };

    let crew = vec![
        crew_from_tick(automations, FactoryCrewKey::Dispatch, "배차"),
        crew_from_tick(automations, FactoryCrewKey::Review, "리뷰"),
        crew_from_tick(automations, FactoryCrewKey::Diff, "staging diff"),
        release_crew,
        crew_from_tick(automations, FactoryCrewKey::Cleanup, "정리"),
    ];

    FactoryScene {
        max_runs,
        release: FactoryReleaseBoard {
            days: format_release_days(&rel_weekdays),
            at: rel_at,
            window: rel_window,
            next: state.meta.next_release_at.clone(),
            hold: state.meta.release_hold,
        },
        repos,
        benches,
        crates,
        items,
        crew,
        stray: stray_gids.len(),
        stray_gids,
    }
}

/// Compute floor coordinates for crates, benches, collector belt, repo lanes, and automation crew.
pub fn compute_factory_layout(scene: &FactoryScene) -> FactoryLayout {
    let crates: Vec<FactoryCrateSlot> = scene
        .crates
        .iter()
        .enumerate()
        .map(|(i, crate_pile)| {
            let y0 = TOP_MARGIN + (i as f32) * CRATE_STEP;
            FactoryCrateSlot {
                crate_pile: crate_pile.clone(),
                rect: FactoryRect::new(0.4, y0, 1.5, y0 + 1.1),
            }
        })
        .collect();

    let bench_count = scene.max_runs.max(scene.benches.len()).max(1);
    let benches: Vec<FactoryBenchSlot> = (0..bench_count)
        .map(|i| {
            let y = TOP_MARGIN + (i as f32) * BENCH_STEP;
            FactoryBenchSlot {
                bench: scene.benches.get(i).cloned(),
                rect: FactoryRect::new(2.8, y, 4.2, y + 1.0),
                worker: FactoryRect::new(2.3, y + 0.3, 2.7, y + 0.7),
            }
        })
        .collect();

    let is_busy = |repo: &FactoryRepo| scene.items.iter().any(|it| it.repo == repo.name);
    let mut ordered_repos: Vec<&FactoryRepo> = scene.repos.iter().filter(|r| is_busy(r)).collect();
    ordered_repos.extend(scene.repos.iter().filter(|r| !is_busy(r)));

    let mut y = TOP_MARGIN;
    let mut lanes = Vec::with_capacity(ordered_repos.len());
    for (i, repo) in ordered_repos.iter().enumerate() {
        let open = is_busy(repo);
        if !open && i > 0 && is_busy(ordered_repos[i - 1]) {
            y += 0.8;
        }
        let c = y + if open { 1.3 } else { SHUT_LANE_DEPTH * 0.5 };
        y += if open { OPEN_LANE_DEPTH } else { SHUT_LANE_DEPTH };
        if !open {
            lanes.push(FactoryLaneLayout {
                repo: (*repo).clone(),
                center_y: c,
                open: false,
                belt: FactoryRect::new(BELT_X, c - 0.12, 10.2, c + 0.12),
                rework: None,
                posts: None,
                pallet: None,
                shelf: None,
                dock: None,
            });
            continue;
        }
        let has_ms = scene
            .items
            .iter()
            .any(|it| it.repo == repo.name && it.at.is_milestone_spot());
        lanes.push(FactoryLaneLayout {
            repo: (*repo).clone(),
            center_y: c,
            open: true,
            belt: FactoryRect::new(BELT_X, c - 0.25, 8.85, c + 0.25),
            rework: Some(FactoryRect::new(5.4, c - 0.9, 7.7, c - 0.62)),
            posts: Some([
                FactoryRect::new(7.1, c - 0.52, 7.2, c - 0.42),
                FactoryRect::new(7.1, c + 0.42, 7.2, c + 0.52),
            ]),
            pallet: has_ms.then(|| FactoryRect::new(7.6, c + 0.5, 8.5, c + 1.1)),
            shelf: Some(FactoryRect::new(8.95, c - 0.6, 10.05, c + 0.6)),
            dock: Some(FactoryRect::new(
                10.3,
                c - 0.45,
                if repo.train { 12.4 } else { 11.9 },
                c + 0.45,
            )),
        });
    }

    let last_bench_rect = benches
        .last()
        .map(|b| b.rect)
        .unwrap_or(FactoryRect::new(2.8, TOP_MARGIN, 4.2, TOP_MARGIN + 1.0));
    let last_lane_c = lanes.last().map(|l| l.center_y).unwrap_or(0.0);
    let collector = FactoryRect::new(
        4.6,
        TOP_MARGIN - 0.2,
        BELT_X,
        (last_bench_rect.y0 + 0.5).max(last_lane_c) + 0.25,
    );

    let crates_bottom = crates.last().map(|c| c.rect.y1).unwrap_or(0.0);
    let crew_top = last_bench_rect.y1.max(crates_bottom) + 0.9;
    let crew: Vec<FactoryCrewSlot> = scene
        .crew
        .iter()
        .enumerate()
        .map(|(i, c)| FactoryCrewSlot {
            crew: c.clone(),
            rect: FactoryRect::square(2.6, crew_top + 0.6 + (i as f32) * 1.8, 0.22),
        })
        .collect();

    let crew_bottom = crew
        .iter()
        .map(|c| c.rect.y1 + 0.6)
        .fold(0.0_f32, f32::max);
    let bottom = collector.y1.max(y).max(crew_bottom);

    FactoryLayout {
        width: FLOOR_W,
        height: bottom + 0.3,
        crates,
        benches,
        collector,
        lanes,
        crew,
    }
}

/// Compute native art-pixel canvas dimensions and isometric projection.
pub fn compute_factory_projection(layout: &FactoryLayout) -> FactoryProjection {
    let origin_x = layout.height * (FACTORY_TILE_W * 0.5) + FACTORY_PAD;
    let origin_y = FACTORY_WALL_H + FACTORY_PAD;
    let width = ((layout.width + layout.height) * (FACTORY_TILE_W * 0.5) + 2.0 * FACTORY_PAD)
        .ceil()
        .max(1.0) as u32;
    let height = (origin_y
        + (layout.width + layout.height) * (FACTORY_TILE_H * 0.5)
        + FACTORY_PAD
        + 8.0)
        .ceil()
        .max(1.0) as u32;
    FactoryProjection {
        width,
        height,
        origin_x,
        origin_y,
    }
}

/// All floor footprints for overlap invariant checking.
pub fn factory_layout_footprints(layout: &FactoryLayout) -> Vec<(String, FactoryRect)> {
    let mut out = vec![("collector".to_string(), layout.collector)];
    for (i, c) in layout.crates.iter().enumerate() {
        out.push((format!("crates{i}"), c.rect));
    }
    for (i, b) in layout.benches.iter().enumerate() {
        out.push((format!("bench{i}"), b.rect));
        out.push((format!("worker{i}"), b.worker));
    }
    for lane in &layout.lanes {
        out.push((format!("{}.belt", lane.repo.name), lane.belt));
        if let Some(r) = lane.rework {
            out.push((format!("{}.rework", lane.repo.name), r));
        }
        if let Some(r) = lane.pallet {
            out.push((format!("{}.pallet", lane.repo.name), r));
        }
        if let Some(r) = lane.shelf {
            out.push((format!("{}.shelf", lane.repo.name), r));
        }
        if let Some(r) = lane.dock {
            out.push((format!("{}.dock", lane.repo.name), r));
        }
        if let Some([p0, p1]) = lane.posts {
            out.push((format!("{}.post0", lane.repo.name), p0));
            out.push((format!("{}.post1", lane.repo.name), p1));
        }
    }
    for c in &layout.crew {
        out.push((format!("crew.{}", c.crew.key.id()), c.rect));
    }
    out
}

/// Position of the k-th carton along a conveyor belt.
pub fn factory_queue_at(x: f32, center_y: f32, index: usize, step: f32, per_row: usize) -> FactoryPt {
    let per = per_row.max(1);
    FactoryPt::new(
        x + ((index % per) as f32) * step,
        center_y + if (index / per) % 2 == 1 { 0.12 } else { -0.05 },
    )
}

/// Hit-test art-pixel coordinates `(art_x, art_y)` against interactive factory objects.
/// Prefers smaller/more specific foreground objects when bounding boxes overlap.
pub fn hit_test_factory(
    hits: &[FactoryHitArea],
    art_x: f32,
    art_y: f32,
) -> Option<&FactoryHitArea> {
    let mut best: Option<&FactoryHitArea> = None;
    for hit in hits.iter().rev() {
        if !hit.bounds.contains(art_x, art_y) {
            continue;
        }
        match best {
            None => best = Some(hit),
            Some(prev) => {
                if hit.bounds.area() < prev.bounds.area() {
                    best = Some(hit);
                }
            }
        }
    }
    best
}

// ============================================================================
// Pixel-art sprites & rasterizer (mirrors web/src/views/factory/pixel.ts & Factory.tsx)
// ============================================================================

const WORKER_SPRITE: &[&str] = &[
    "......oooo......",
    "....ookkHHoo....",
    "...okkHHHHHHo...",
    "...oHHHHHHHHo...",
    "..ohhhhhhhhhho..",
    "...osssssssso...",
    "...ossessesso...",
    "...osSssssSso...",
    "....oSSSSSSo....",
    "......oSSo......",
    "...ooCCCCCCoo...",
    "..olCCCCCCCCco..",
    "..olrrrrrrrrco..",
    ".olCoCCCCCCocCo.",
    ".olCoCCCCCCocCo.",
    ".olCorrrrrrocCo.",
    ".ogg.oCCCCo.ggo.",
    ".ogg.occcco.ggo.",
    "..oo.oppppo.oo..",
    ".....oppppo.....",
    "....opPooPpo....",
    "....opPo.oPpo...",
    "....opPo.oPpo...",
    "...obbBo.obBbo..",
    "...obbbo.obbbo..",
    "...ooooo.ooooo..",
];

const WAVE_SPRITE_0: &[&str] = &[
    "......oooo......",
    "....ookkHHoooo..",
    "...okkHHHHHHogg.",
    "...oHHHHHHHHogg.",
    "..ohhhhhhhhhooo.",
    "...ossssssssoClo",
    "...ossessessoClo",
    "...osSssssSsoClo",
    "....oSSSSSSooClo",
    "......oSSo..oClo",
    "...ooCCCCCCooClo",
    "..olCCCCCCCCoClo",
    "..olrrrrrrrrco..",
    ".olCoCCCCCCo....",
    ".olCoCCCCCCo....",
    ".olCorrrrrro....",
    ".ogg.oCCCCoo....",
    ".ogg.occccoo....",
    "..oo.oppppo.....",
    ".....oppppo.....",
    "....opPooPpo....",
    "....opPo.oPpo...",
    "....opPo.oPpo...",
    "...obbBo.obBbo..",
    "...obbbo.obbbo..",
    "...ooooo.ooooo..",
];

const WAVE_SPRITE_1: &[&str] = &[
    "......oooo......",
    "....ookkHHoo.oo.",
    "...okkHHHHHHoogg",
    "...oHHHHHHHHoogg",
    "..ohhhhhhhhhhooo",
    "...ossssssssooCl",
    "...ossessessooCl",
    "...osSssssSsooCl",
    "....oSSSSSSo.oCl",
    "......oSSo...oCl",
    "...ooCCCCCCoooCl",
    "..olCCCCCCCCcoCl",
    "..olrrrrrrrrco..",
    ".olCoCCCCCCo....",
    ".olCoCCCCCCo....",
    ".olCorrrrrro....",
    ".ogg.oCCCCoo....",
    ".ogg.occccoo....",
    "..oo.oppppo.....",
    ".....oppppo.....",
    "....opPooPpo....",
    "....opPo.oPpo...",
    "....opPo.oPpo...",
    "...obbBo.obBbo..",
    "...obbbo.obbbo..",
    "...ooooo.ooooo..",
];

const ROBOT_SPRITE: &[&str] = &[
    ".......LL.......",
    "......oLLo......",
    ".......aa.......",
    "...oooooooooo...",
    "..okkBBBBBBBBo..",
    "..okvvvvvvvvBo..",
    "..oBvEEvvEEvBo..",
    "..oBvEEvvEEvBo..",
    "..oBvvvvvvvvBo..",
    "..oBBBBBBBBBbo..",
    ".oaoBBdddBBboao.",
    ".oaobBBBBBbboao.",
    "..o.obbbbbbo.o..",
    "...oooooooooo...",
    "..oTTTTTTTTTTo..",
    ".oTtTTtTTtTTtTo.",
    ".oTTTTTTTTTTTTo.",
    "..oooooooooooo..",
];

const WHEEL_SPRITE: &[&str] = &[
    ".oooo.",
    "oggggo",
    "ogwwgo",
    "ogwwgo",
    "oggggo",
    ".oooo.",
];

#[derive(Clone, Copy)]
enum PaintStyle {
    Solid(PixelColorToken),
    Hazard,
    WallLeft,
    WallRight,
    WindowGlass,
    RollerDoor,
    FloorTile(PixelColorToken),
    WoodTop,
    WoodLeft,
    WoodRight,
    BeltTop {
        along_x: bool,
        dir: i32,
        frame: i32,
        back: bool,
    },
}

impl PaintStyle {
    fn sample(self, x: i32, y: i32) -> PixelColorToken {
        match self {
            Self::Solid(tok) => tok,
            Self::Hazard => {
                if ((x + 2 * y) >> 2).rem_euclid(2) == 1 {
                    PixelColorToken::warning(400)
                } else {
                    PixelColorToken::grey(900)
                }
            }
            Self::WallLeft => {
                if x.rem_euclid(4) == 0 {
                    PixelColorToken::grey(600)
                } else {
                    PixelColorToken::grey(500)
                }
            }
            Self::WallRight => {
                if x.rem_euclid(4) == 0 {
                    PixelColorToken::grey(500)
                } else {
                    PixelColorToken::grey(400)
                }
            }
            Self::WindowGlass => {
                if x.rem_euclid(7) == 0 {
                    PixelColorToken::grey(600)
                } else if y.rem_euclid(5) == 0 {
                    PixelColorToken::info(100)
                } else {
                    PixelColorToken::info(200)
                }
            }
            Self::RollerDoor => {
                if y.rem_euclid(3) == 0 {
                    PixelColorToken::grey(600)
                } else {
                    PixelColorToken::grey(400)
                }
            }
            Self::FloorTile(base) => {
                if (x * 7 + y * 13).rem_euclid(29) == 0 {
                    PixelColorToken::grey(400)
                } else {
                    base
                }
            }
            Self::WoodTop => {
                if (x + 2 * y).rem_euclid(6) == 0 {
                    PixelColorToken::warning(600)
                } else {
                    PixelColorToken::warning(500)
                }
            }
            Self::WoodLeft => {
                if y.rem_euclid(4) == 0 {
                    PixelColorToken::warning(800)
                } else {
                    PixelColorToken::warning(700)
                }
            }
            Self::WoodRight => {
                if y.rem_euclid(4) == 0 {
                    PixelColorToken::warning(700)
                } else {
                    PixelColorToken::warning(600)
                }
            }
            Self::BeltTop {
                along_x,
                dir,
                frame,
                back,
            } => {
                let k = if along_x {
                    x + 2 * y - dir * frame * 2
                } else {
                    x - 2 * y + dir * frame * 2
                };
                let m = k.rem_euclid(12);
                if m < 2 {
                    if back {
                        PixelColorToken::danger(900)
                    } else {
                        PixelColorToken::grey(900)
                    }
                } else if m < 3 {
                    if back {
                        PixelColorToken::danger(500)
                    } else {
                        PixelColorToken::grey(600)
                    }
                } else if back {
                    PixelColorToken::danger(700)
                } else {
                    PixelColorToken::grey(800)
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Shade {
    top: PaintStyle,
    left: PaintStyle,
    right: PaintStyle,
    hi: Option<PixelColorToken>,
    edge: Option<PixelColorToken>,
    foot: Option<PixelColorToken>,
}

impl Shade {
    const fn flat(tok: PixelColorToken) -> Self {
        Self {
            top: PaintStyle::Solid(tok),
            left: PaintStyle::Solid(tok),
            right: PaintStyle::Solid(tok),
            hi: None,
            edge: None,
            foot: None,
        }
    }
}

const SHADE_STEEL: Shade = Shade {
    top: PaintStyle::Solid(PixelColorToken::grey(300)),
    left: PaintStyle::Solid(PixelColorToken::grey(600)),
    right: PaintStyle::Solid(PixelColorToken::grey(500)),
    hi: Some(PixelColorToken::grey(100)),
    edge: Some(PixelColorToken::grey(400)),
    foot: Some(PixelColorToken::grey(700)),
};

const SHADE_DARK: Shade = Shade {
    top: PaintStyle::Solid(PixelColorToken::grey(700)),
    left: PaintStyle::Solid(PixelColorToken::grey(800)),
    right: PaintStyle::Solid(PixelColorToken::grey(700)),
    hi: Some(PixelColorToken::grey(600)),
    edge: None,
    foot: None,
};

const SHADE_BOX: Shade = Shade {
    top: PaintStyle::Solid(PixelColorToken::warning(300)),
    left: PaintStyle::Solid(PixelColorToken::warning(600)),
    right: PaintStyle::Solid(PixelColorToken::warning(500)),
    hi: Some(PixelColorToken::warning(200)),
    edge: Some(PixelColorToken::warning(400)),
    foot: None,
};

const SHADE_WOOD: Shade = Shade {
    top: PaintStyle::WoodTop,
    left: PaintStyle::WoodLeft,
    right: PaintStyle::WoodRight,
    hi: Some(PixelColorToken::warning(300)),
    edge: Some(PixelColorToken::warning(500)),
    foot: Some(PixelColorToken::warning(900)),
};

struct PixelCanvas {
    w: usize,
    h: usize,
    buf: Vec<PixelColorToken>,
}

impl PixelCanvas {
    fn new(w: u32, h: u32, bg: PixelColorToken) -> Self {
        let w = w as usize;
        let h = h as usize;
        Self {
            w,
            h,
            buf: vec![bg; w * h],
        }
    }

    fn commit(&mut self, layer: PixelLayer, outline: Option<PixelColorToken>) {
        let w = self.w;
        let len = self.buf.len();
        if let Some(out_tok) = outline {
            for &idx in layer.px.keys() {
                let x = idx % w;
                let neighbors = [
                    (x > 0).then(|| idx - 1),
                    (x + 1 < w).then(|| idx + 1),
                    (idx >= w).then(|| idx - w),
                    (idx + w < len).then(|| idx + w),
                ];
                for nb in neighbors.into_iter().flatten() {
                    if !layer.px.contains_key(&nb) {
                        self.buf[nb] = out_tok;
                    }
                }
            }
        }
        for (idx, tok) in layer.px {
            self.buf[idx] = tok;
        }
    }
}

struct PixelLayer {
    w: usize,
    h: usize,
    px: HashMap<usize, PixelColorToken>,
}

impl PixelLayer {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            px: HashMap::new(),
        }
    }

    fn set(&mut self, x: i32, y: i32, paint: PaintStyle) {
        if x < 0 || y < 0 || (x as usize) >= self.w || (y as usize) >= self.h {
            return;
        }
        let idx = (y as usize) * self.w + (x as usize);
        self.px.insert(idx, paint.sample(x, y));
    }

    fn poly(&mut self, pts: &[FactoryPt], paint: PaintStyle) -> Vec<usize> {
        if pts.len() < 3 {
            return Vec::new();
        }
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for p in pts {
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
            min_y = min_y.min(p.y);
            max_y = max_y.max(p.y);
        }
        let y0 = (min_y.floor() as i32).max(0);
        let y1 = (max_y.ceil() as i32).min(self.h as i32);
        let x0 = (min_x.floor() as i32).max(0);
        let x1 = (max_x.ceil() as i32).min(self.w as i32);
        let mut out = Vec::new();
        for y in y0..y1 {
            let cy = (y as f32) + 0.5;
            for x in x0..x1 {
                let cx = (x as f32) + 0.5;
                let mut pos = false;
                let mut neg = false;
                for i in 0..pts.len() {
                    let a = pts[i];
                    let b = pts[(i + 1) % pts.len()];
                    let cross = (b.x - a.x) * (cy - a.y) - (b.y - a.y) * (cx - a.x);
                    if cross > 1e-6 {
                        pos = true;
                    } else if cross < -1e-6 {
                        neg = true;
                    }
                }
                if !(pos && neg) {
                    self.set(x, y, paint);
                    out.push((y as usize) * self.w + (x as usize));
                }
            }
        }
        out
    }

    fn sprite(
        &mut self,
        rows: &[&str],
        palette: &HashMap<char, PixelColorToken>,
        ax: f32,
        ay: f32,
    ) {
        let Some(first) = rows.first() else {
            return;
        };
        let sw = first.len() as i32;
        let sh = rows.len() as i32;
        let x0 = (ax - (sw as f32) * 0.5).round() as i32;
        let y0 = (ay - (sh as f32)).round() as i32;
        for (ry, row) in rows.iter().enumerate() {
            for (rx, ch) in row.chars().enumerate() {
                if ch != '.'
                    && let Some(&tok) = palette.get(&ch)
                {
                    self.set(x0 + (rx as i32), y0 + (ry as i32), PaintStyle::Solid(tok));
                }
            }
        }
    }

    fn sprite_fallen(
        &mut self,
        rows: &[&str],
        palette: &HashMap<char, PixelColorToken>,
        ax: f32,
        ay: f32,
    ) {
        let Some(first) = rows.first() else {
            return;
        };
        let orig_w = first.len();
        let orig_h = rows.len();
        let x0 = (ax - (orig_h as f32) * 0.5).round() as i32;
        let y0 = (ay - (orig_w as f32)).round() as i32;
        for (oy, row) in rows.iter().enumerate() {
            for (ox, ch) in row.chars().enumerate() {
                if ch != '.'
                    && let Some(&tok) = palette.get(&ch)
                {
                    let rx = (orig_h - 1 - oy) as i32;
                    let ry = ox as i32;
                    self.set(x0 + rx, y0 + ry, PaintStyle::Solid(tok));
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_box(
        &mut self,
        proj: &FactoryProjection,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        z: f32,
        h: f32,
        shade: Shade,
    ) {
        let z1 = z + h;
        let w = self.w;
        if h > 0.0 {
            let left = self.poly(
                &[
                    proj.project(x0, y1, z),
                    proj.project(x1, y1, z),
                    proj.project(x1, y1, z1),
                    proj.project(x0, y1, z1),
                ],
                shade.left,
            );
            let right = self.poly(
                &[
                    proj.project(x1, y0, z),
                    proj.project(x1, y1, z),
                    proj.project(x1, y1, z1),
                    proj.project(x1, y0, z1),
                ],
                shade.right,
            );
            let left_set: HashSet<usize> = left.iter().copied().collect();
            let mut sides: HashSet<usize> = left_set.clone();
            sides.extend(right.iter().copied());
            if let Some(foot) = shade.foot {
                for &i in &sides {
                    if !sides.contains(&(i + w)) {
                        self.px.insert(i, foot);
                    }
                }
            }
            if let Some(edge) = shade.edge {
                for &i in &right {
                    if i > 0 && left_set.contains(&(i - 1)) {
                        self.px.insert(i, edge);
                    }
                }
            }
        }
        let top = self.poly(
            &[
                proj.project(x0, y0, z1),
                proj.project(x1, y0, z1),
                proj.project(x1, y1, z1),
                proj.project(x0, y1, z1),
            ],
            shade.top,
        );
        if let Some(hi) = shade.hi {
            let top_set: HashSet<usize> = top.iter().copied().collect();
            for &i in &top {
                if !top_set.contains(&(i + w)) {
                    self.px.insert(i, hi);
                }
            }
        }
    }

    fn face(
        &mut self,
        proj: &FactoryProjection,
        a: (f32, f32),
        b: (f32, f32),
        z0: f32,
        z1: f32,
        paint: PaintStyle,
    ) {
        self.poly(
            &[
                proj.project(a.0, a.1, z0),
                proj.project(b.0, b.1, z0),
                proj.project(b.0, b.1, z1),
                proj.project(a.0, a.1, z1),
            ],
            paint,
        );
    }

    fn shadow(&mut self, proj: &FactoryProjection, r: FactoryRect) {
        let d = 0.18;
        self.poly(
            &[
                proj.project(r.x0, r.y0 + d, 0.0),
                proj.project(r.x1, r.y0 + d, 0.0),
                proj.project(r.x1, r.y1 + d, 0.0),
                proj.project(r.x0, r.y1 + d, 0.0),
            ],
            PaintStyle::Solid(PixelColorToken::grey(400)),
        );
    }

    fn carton(
        &mut self,
        proj: &FactoryProjection,
        gx: f32,
        gy: f32,
        z: f32,
        tape: PixelColorToken,
        sz: f32,
    ) {
        let half = sz * 0.5;
        let x0 = gx - half;
        let y0 = gy - half;
        let x1 = gx + half;
        let y1 = gy + half;
        let h = (sz * 25.0).round();
        self.draw_box(proj, x0, y0, x1, y1, z, h, SHADE_BOX);
        let top = z + h;
        self.poly(
            &[
                proj.project(gx - 0.035, y0, top),
                proj.project(gx + 0.035, y0, top),
                proj.project(gx + 0.035, y1, top),
                proj.project(gx - 0.035, y1, top),
            ],
            PaintStyle::Solid(tape),
        );
        self.face(
            proj,
            (gx - 0.035, y1),
            (gx + 0.035, y1),
            top - 5.0,
            top,
            PaintStyle::Solid(tape),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn belt(
        &mut self,
        proj: &FactoryProjection,
        r: FactoryRect,
        h: f32,
        back: bool,
        frame: usize,
    ) {
        let along_x = (r.x1 - r.x0) > (r.y1 - r.y0);
        let dir = if back { -1 } else { 1 };
        let shade = Shade {
            top: PaintStyle::BeltTop {
                along_x,
                dir,
                frame: frame as i32,
                back,
            },
            left: PaintStyle::Solid(if back {
                PixelColorToken::danger(600)
            } else {
                PixelColorToken::grey(500)
            }),
            right: PaintStyle::Solid(if back {
                PixelColorToken::danger(500)
            } else {
                PixelColorToken::grey(400)
            }),
            hi: None,
            edge: None,
            foot: None,
        };
        self.draw_box(proj, r.x0, r.y0, r.x1, r.y1, 0.0, h, shade);
        let stripe = PaintStyle::Solid(if back {
            PixelColorToken::danger(400)
        } else {
            PixelColorToken::warning(400)
        });
        if along_x {
            self.face(proj, (r.x0, r.y1), (r.x1, r.y1), h - 2.0, h, stripe);
        } else {
            self.face(
                proj,
                (r.x1, r.y0),
                (r.x1, r.y1),
                h - 2.0,
                h,
                PaintStyle::Solid(PixelColorToken::warning(400)),
            );
        }
    }
}

#[derive(Clone, Copy)]
struct Foot {
    rect: FactoryRect,
    layer: u8,
}

impl Foot {
    fn before(self, other: Self) -> bool {
        const EPS: f32 = 1e-5;
        if other.rect.x1 <= self.rect.x0 + EPS || other.rect.y1 <= self.rect.y0 + EPS {
            return false;
        }
        if self.rect.x1 <= other.rect.x0 + EPS || self.rect.y1 <= other.rect.y0 + EPS {
            return true;
        }
        if self.layer != other.layer {
            self.layer < other.layer
        } else {
            (self.rect.x0 + self.rect.y0 + self.rect.x1 + self.rect.y1)
                < (other.rect.x0 + other.rect.y0 + other.rect.x1 + other.rect.y1)
        }
    }
}

struct DrawCmd {
    foot: Foot,
    outline: Option<PixelColorToken>,
    draw: Box<dyn FnOnce(&mut PixelLayer)>,
}

fn order_draw_cmds(mut cmds: Vec<DrawCmd>) -> Vec<DrawCmd> {
    let mut out = Vec::with_capacity(cmds.len());
    while !cmds.is_empty() {
        let pick = cmds
            .iter()
            .enumerate()
            .find(|(idx, a)| {
                !cmds
                    .iter()
                    .enumerate()
                    .any(|(j, b)| j != *idx && b.foot.before(a.foot))
            })
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        out.push(cmds.remove(pick));
    }
    out
}

fn worker_palette(tool: &str, repo: &str) -> HashMap<char, PixelColorToken> {
    let mut p = HashMap::new();
    p.insert('o', PixelColorToken::grey(900));
    p.insert('s', PixelColorToken::warning(100));
    p.insert('S', PixelColorToken::warning(200));
    p.insert('e', PixelColorToken::grey(900));
    p.insert('r', PixelColorToken::grey(50));
    p.insert('g', PixelColorToken::grey(700));
    p.insert('p', PixelColorToken::info(800));
    p.insert('P', PixelColorToken::info(900));
    p.insert('b', PixelColorToken::grey(800));
    p.insert('B', PixelColorToken::grey(600));

    let (hat_h, hat_k, hat_d) = match tool {
        "claude" => (
            PixelColorToken::warning(400),
            PixelColorToken::warning(200),
            PixelColorToken::warning(600),
        ),
        "codex" => (
            PixelColorToken::info(400),
            PixelColorToken::info(200),
            PixelColorToken::info(600),
        ),
        _ => (
            PixelColorToken::grey(100),
            PixelColorToken::grey(50),
            PixelColorToken::grey(300),
        ),
    };
    p.insert('H', hat_h);
    p.insert('k', hat_k);
    p.insert('h', hat_d);

    let fam = repo_color_family(repo);
    p.insert('C', PixelColorToken::new(fam, 400));
    p.insert('c', PixelColorToken::new(fam, 600));
    p.insert('l', PixelColorToken::new(fam, 300));
    p
}

fn robot_palette(crew: &FactoryCrew, blink: bool) -> HashMap<char, PixelColorToken> {
    let col = if crew.status == FactoryCrewStatus::Off {
        PixelFamily::Grey
    } else {
        crew.key.color_family()
    };
    let lamp = match crew.status {
        FactoryCrewStatus::Run => {
            if blink {
                PixelColorToken::success(300)
            } else {
                PixelColorToken::success(500)
            }
        }
        FactoryCrewStatus::Skip => PixelColorToken::info(300),
        FactoryCrewStatus::Fail => PixelColorToken::danger(500),
        FactoryCrewStatus::Off => PixelColorToken::grey(700),
    };
    let mut p = HashMap::new();
    p.insert('o', PixelColorToken::grey(900));
    p.insert('L', lamp);
    p.insert('a', PixelColorToken::grey(700));
    p.insert('B', PixelColorToken::new(col, 400));
    p.insert('k', PixelColorToken::new(col, 200));
    p.insert('b', PixelColorToken::new(col, 600));
    p.insert('d', PixelColorToken::new(col, 700));
    p.insert('v', PixelColorToken::grey(900));
    p.insert(
        'E',
        if crew.status == FactoryCrewStatus::Off {
            PixelColorToken::grey(600)
        } else {
            PixelColorToken::info(200)
        },
    );
    p.insert('T', PixelColorToken::grey(700));
    p.insert('t', PixelColorToken::grey(500));
    p
}

fn wheel_palette() -> HashMap<char, PixelColorToken> {
    let mut p = HashMap::new();
    p.insert('o', PixelColorToken::grey(900));
    p.insert('g', PixelColorToken::grey(800));
    p.insert('w', PixelColorToken::grey(400));
    p
}

/// Rasterize the entire pixel-art factory scene for animation frame `anim_frame`.
pub fn rasterize_factory_frame(
    scene: &FactoryScene,
    layout: &FactoryLayout,
    proj: &FactoryProjection,
    anim_frame: usize,
) -> FactoryRasterFrame {
    let f = anim_frame % FACTORY_ANIM_FRAMES;
    let blink = (f % 4) < 2;
    let mut cmds: Vec<DrawCmd> = Vec::new();
    let mut labels: Vec<FactoryLabel> = Vec::new();
    let mut hits: Vec<FactoryHitArea> = Vec::new();
    let proj_copy = *proj;

    #[allow(clippy::too_many_arguments)]
    fn push_hit_area(
        hits: &mut Vec<FactoryHitArea>,
        proj_copy: FactoryProjection,
        foot: FactoryRect,
        height_px: f32,
        name: String,
        detail: String,
        target: FactoryTarget,
        is_blocked: bool,
    ) -> String {
        let id = name.clone();
        hits.push(FactoryHitArea {
            id: id.clone(),
            name,
            detail,
            foot,
            height_px,
            bounds: proj_copy.bbox(foot, height_px),
            target,
            is_blocked,
        });
        id
    }

    // 1. 입고장 (Crates)
    for slot in &layout.crates {
        let count = slot.crate_pile.count.min(6);
        let tag = slot.crate_pile.reason.tag_color();
        for i in 0..count {
            let j = i % 4;
            let x = slot.rect.x0 + 0.03 + ((j % 2) as f32) * 0.55;
            let y = slot.rect.y0 + 0.03 + ((j / 2) as f32) * 0.55;
            let z = if i >= 4 { 12.0 } else { 0.0 };
            let layer = if i >= 4 { 1 } else { 0 };
            cmds.push(DrawCmd {
                foot: Foot {
                    rect: FactoryRect::new(x, y, x + 0.5, y + 0.5),
                    layer,
                },
                outline: Some(PixelColorToken::grey(900)),
                draw: Box::new(move |l| {
                    l.draw_box(&proj_copy, x, y, x + 0.5, y + 0.5, z, 12.0, SHADE_WOOD);
                    l.face(
                        &proj_copy,
                        (x + 0.5, y + 0.15),
                        (x + 0.5, y + 0.35),
                        z + 4.0,
                        z + 8.0,
                        PaintStyle::Solid(tag),
                    );
                }),
            });
        }
        let reason_label = slot.crate_pile.reason.label();
        let text = format!("{reason_label} {}", slot.crate_pile.count);
        let hit_id = push_hit_area(&mut hits, proj_copy,
            slot.rect,
            24.0,
            format!("입고장 {text}"),
            format!("입고장 · {reason_label} {}건", slot.crate_pile.count),
            FactoryTarget::Tickets {
                title: format!("입고장 · {reason_label}"),
                gids: slot.crate_pile.gids.clone(),
            },
            false,
        );
        let pt = proj_copy.project(slot.rect.center_x(), slot.rect.y1, 0.0);
        labels.push(FactoryLabel {
            x: pt.x,
            y: pt.y,
            text,
            color: match slot.crate_pile.reason {
                FactoryCrateReason::Queued => PixelColorToken::grey(50),
                FactoryCrateReason::WaitingDep => PixelColorToken::warning(200),
                FactoryCrateReason::NeedsRepo | FactoryCrateReason::Unmapped => {
                    PixelColorToken::danger(200)
                }
            },
            hit_id: Some(hit_id),
            align_start: false,
        });
    }
    if layout.crates.is_empty() {
        let pt = proj_copy.project(1.0, 1.4, 0.0);
        labels.push(FactoryLabel {
            x: pt.x,
            y: pt.y,
            text: "입고장 · 비어 있음".to_string(),
            color: PixelColorToken::grey(300),
            hit_id: None,
            align_start: false,
        });
    }
    if scene.stray > 0 {
        let sx = layout.collector.x0;
        let sy = layout.collector.y0;
        let foot = FactoryRect::new(sx - 0.3, sy - 0.3, sx + 0.3, sy + 0.3);
        let hit_id = push_hit_area(&mut hits, proj_copy,
            foot,
            40.0,
            format!("미등록 레포 티켓 {}", scene.stray),
            format!("등록되지 않은 레포의 티켓 {}건", scene.stray),
            FactoryTarget::Tickets {
                title: "미등록 레포".to_string(),
                gids: scene.stray_gids.clone(),
            },
            false,
        );
        let pt = proj_copy.project(sx, sy, 30.0);
        labels.push(FactoryLabel {
            x: pt.x,
            y: pt.y,
            text: format!("미등록 레포 {}", scene.stray),
            color: PixelColorToken::danger(200),
            hit_id: Some(hit_id),
            align_start: false,
        });
    }

    // 2. 작업대 (Benches & Workers)
    {
        let pt = proj_copy.project(3.5, 0.3, 30.0);
        labels.push(FactoryLabel {
            x: pt.x,
            y: pt.y,
            text: format!("작업대 {}/{}", scene.benches.len(), scene.max_runs),
            color: PixelColorToken::grey(50),
            hit_id: None,
            align_start: false,
        });
    }
    for slot in &layout.benches {
        let r = slot.rect;
        let w = slot.worker;
        let bench = slot.bench.clone();
        let blocked = bench
            .as_ref()
            .is_some_and(|b| b.stage == FactoryBenchStage::Blocked);
        if let Some(b) = &bench {
            let wp = proj_copy.project(w.center_x(), w.center_y(), 0.0);
            let bob = if b.stage == FactoryBenchStage::InProgress && f % 2 == 1 {
                -1.0
            } else {
                0.0
            };
            let pal = worker_palette(&b.tool, &b.repo);
            let sprite = if blocked {
                if f.is_multiple_of(2) {
                    WAVE_SPRITE_0
                } else {
                    WAVE_SPRITE_1
                }
            } else {
                WORKER_SPRITE
            };
            cmds.push(DrawCmd {
                foot: Foot { rect: w, layer: 0 },
                outline: None,
                draw: Box::new(move |l| {
                    l.sprite(sprite, &pal, wp.x, wp.y + bob);
                }),
            });
        }
        let bench_repo = bench.as_ref().map(|b| b.repo.clone());
        let has_bench = bench.is_some();
        cmds.push(DrawCmd {
            foot: Foot { rect: r, layer: 0 },
            outline: Some(PixelColorToken::grey(900)),
            draw: Box::new(move |l| {
                l.draw_box(&proj_copy, r.x0, r.y0, r.x1, r.y1, 0.0, 12.0, SHADE_STEEL);
                l.face(
                    &proj_copy,
                    (r.x0 + 0.1, r.y1),
                    (r.x1 - 0.1, r.y1),
                    2.0,
                    10.0,
                    PaintStyle::Solid(PixelColorToken::grey(700)),
                );
                l.face(
                    &proj_copy,
                    (r.x0 + 0.45, r.y1),
                    (r.x1 - 0.45, r.y1),
                    5.0,
                    7.0,
                    PaintStyle::Solid(PixelColorToken::warning(400)),
                );
                l.draw_box(
                    &proj_copy,
                    r.x0 + 0.15,
                    r.y0 + 0.55,
                    r.x0 + 0.25,
                    r.y0 + 0.95,
                    12.0,
                    6.0,
                    SHADE_DARK,
                );
                if let Some(repo) = bench_repo {
                    let tape = PixelColorToken::new(repo_color_family(&repo), 500);
                    l.carton(&proj_copy, r.x0 + 0.85, r.y0 + 0.3, 12.0, tape, 0.36);
                }
                l.draw_box(
                    &proj_copy,
                    r.x1 - 0.12,
                    r.y0 + 0.06,
                    r.x1 - 0.06,
                    r.y0 + 0.12,
                    13.0,
                    15.0,
                    SHADE_DARK,
                );
                let lamp = if !has_bench {
                    PixelColorToken::grey(500)
                } else if blocked {
                    if blink {
                        PixelColorToken::danger(400)
                    } else {
                        PixelColorToken::danger(700)
                    }
                } else {
                    PixelColorToken::success(400)
                };
                let mut lamp_shade = Shade::flat(lamp);
                if has_bench && !(blocked && !blink) {
                    lamp_shade.hi = Some(PixelColorToken::grey(50));
                }
                l.draw_box(
                    &proj_copy,
                    r.x1 - 0.16,
                    r.y0 + 0.02,
                    r.x1 - 0.02,
                    r.y0 + 0.16,
                    28.0,
                    4.0,
                    lamp_shade,
                );
            }),
        });

        if let Some(b) = bench {
            let suffix = match b.stage {
                FactoryBenchStage::Blocked => " · 막힘",
                FactoryBenchStage::Dispatched => " · 투입됨",
                FactoryBenchStage::InProgress => "",
            };
            let text = if b.agent.is_empty() {
                format!("{}{suffix}", b.key)
            } else {
                format!("{} · {}{suffix}", b.key, b.agent)
            };
            let detail = format!("{} · {} ({})", b.key, b.name, b.stage.label());
            let hit_id = push_hit_area(&mut hits, proj_copy,
                FactoryRect::new(w.x0, r.y0, r.x1, r.y1),
                32.0,
                format!("작업대 {text}"),
                detail,
                FactoryTarget::Tickets {
                    title: format!("작업대 · {}", b.key),
                    gids: vec![b.gid.clone()],
                },
                blocked,
            );
            let pt = proj_copy.project(r.center_x(), r.y1 + 0.15, 0.0);
            labels.push(FactoryLabel {
                x: pt.x,
                y: pt.y,
                text,
                color: if blocked {
                    PixelColorToken::danger(200)
                } else {
                    PixelColorToken::grey(50)
                },
                hit_id: if blocked { None } else { Some(hit_id) },
                align_start: false,
            });
        }
    }

    // 3. Collector belt
    let collector_rect = layout.collector;
    cmds.push(DrawCmd {
        foot: Foot {
            rect: collector_rect,
            layer: 0,
        },
        outline: Some(PixelColorToken::grey(900)),
        draw: Box::new(move |l| {
            l.belt(&proj_copy, collector_rect, 6.0, false, f);
        }),
    });

    // 4. Per-repo conveyor lanes
    for lane in &layout.lanes {
        let tape = PixelColorToken::new(repo_color_family(&lane.repo.name), 500);
        let belt_r = lane.belt;
        if !lane.open {
            cmds.push(DrawCmd {
                foot: Foot {
                    rect: belt_r,
                    layer: 0,
                },
                outline: Some(PixelColorToken::grey(900)),
                draw: Box::new(move |l| {
                    l.belt(&proj_copy, belt_r, 3.0, false, f);
                }),
            });
            let short_name = if lane.repo.name.chars().count() > 16 {
                let prefix: String = lane.repo.name.chars().take(15).collect();
                format!("{prefix}…")
            } else {
                lane.repo.name.clone()
            };
            let pt = proj_copy.project(belt_r.x1 - 0.3, lane.center_y + 0.1, 0.0);
            labels.push(FactoryLabel {
                x: pt.x,
                y: pt.y,
                text: short_name,
                color: PixelColorToken::grey(300),
                hit_id: None,
                align_start: false,
            });
            continue;
        }

        cmds.push(DrawCmd {
            foot: Foot {
                rect: belt_r,
                layer: 0,
            },
            outline: Some(PixelColorToken::grey(900)),
            draw: Box::new(move |l| {
                l.belt(&proj_copy, belt_r, 6.0, false, f);
            }),
        });

        let lane_label = if lane.repo.agent.is_empty() {
            lane.repo.name.clone()
        } else {
            format!("{} · {}", lane.repo.name, lane.repo.agent)
        };
        let lp = proj_copy.project(belt_r.x0 + 0.4, lane.center_y + 0.65, 0.0);
        labels.push(FactoryLabel {
            x: lp.x,
            y: lp.y,
            text: lane_label,
            color: PixelColorToken::grey(50),
            hit_id: None,
            align_start: true,
        });

        let mine = |spots: &[FactorySpot]| -> Vec<&FactoryItem> {
            scene
                .items
                .iter()
                .filter(|it| it.repo == lane.repo.name && spots.contains(&it.at))
                .collect()
        };

        #[allow(clippy::too_many_arguments)]
        fn push_ride_cartons(
            proj_copy: FactoryProjection,
            repo_name: &str,
            tape: PixelColorToken,
            cmds: &mut Vec<DrawCmd>,
            labels: &mut Vec<FactoryLabel>,
            hits: &mut Vec<FactoryHitArea>,
            list: &[&FactoryItem],
            x: f32,
            gy: f32,
            z: f32,
            step: f32,
            color: PixelColorToken,
            label_fn: &dyn Fn(&FactoryItem) -> String,
        ) {
            for (k, it) in list.iter().take(3).enumerate() {
                let qp = factory_queue_at(x, gy, k, step, 3);
                let foot = FactoryRect::new(qp.x - 0.15, gy - 0.15, qp.x + 0.15, gy + 0.15);
                cmds.push(DrawCmd {
                    foot: Foot {
                        rect: foot,
                        layer: 1,
                    },
                    outline: Some(PixelColorToken::grey(900)),
                    draw: Box::new(move |l| {
                        l.carton(&proj_copy, qp.x, gy, z, tape, 0.3);
                    }),
                });
                if step == 0.0 && k > 0 {
                    continue;
                }
                let rest: Vec<&FactoryItem> = if step == 0.0 {
                    list.to_vec()
                } else if k == 2 {
                    list[2..].to_vec()
                } else {
                    vec![*it]
                };
                let more = if rest.len() > 1 {
                    format!(" +{}", rest.len() - 1)
                } else {
                    String::new()
                };
                let txt = format!("{}{more}", label_fn(it));
                let detail = if rest.len() > 1 {
                    format!("{repo_name} · {txt} ({}건)", rest.len())
                } else {
                    format!("{} · {} ({})", it.key, it.name, txt)
                };
                let is_blocked_spot = matches!(it.at, FactorySpot::Conflict | FactorySpot::Rework);
                let name = format!("{repo_name} {txt}");
                let hit_id = name.clone();
                hits.push(FactoryHitArea {
                    id: hit_id.clone(),
                    name,
                    detail,
                    foot,
                    height_px: z + 10.0,
                    bounds: proj_copy.bbox(foot, z + 10.0),
                    target: FactoryTarget::Tickets {
                        title: format!("{repo_name} · {txt}"),
                        gids: rest.iter().map(|x| x.gid.clone()).collect(),
                    },
                    is_blocked: is_blocked_spot,
                });
                let pt = proj_copy.project(qp.x, gy, z + 14.0 + ((k % 2) as f32) * 6.0);
                labels.push(FactoryLabel {
                    x: pt.x,
                    y: pt.y,
                    text: txt,
                    color,
                    hit_id: Some(hit_id),
                    align_start: false,
                });
            }
        }

        // Rework belt
        if let Some(rework_r) = lane.rework {
            cmds.push(DrawCmd {
                foot: Foot {
                    rect: rework_r,
                    layer: 0,
                },
                outline: Some(PixelColorToken::grey(900)),
                draw: Box::new(move |l| {
                    l.belt(&proj_copy, rework_r, 4.0, true, f);
                }),
            });
            let rework_items = mine(&[FactorySpot::Rework, FactorySpot::Conflict]);
            let max_rw = lane.repo.max_rework;
            push_ride_cartons(
                proj_copy,
                &lane.repo.name,
                tape,
                &mut cmds,
                &mut labels,
                &mut hits,
                &rework_items,
                rework_r.x0 + 0.5,
                rework_r.center_y(),
                4.0,
                0.7,
                PixelColorToken::danger(200),
                &|it| {
                    if it.at == FactorySpot::Conflict {
                        format!("{} 충돌", it.key)
                    } else if max_rw > 0 {
                        format!("{} {}/{}", it.key, it.round, max_rw)
                    } else {
                        format!("{} {}/∞", it.key, it.round)
                    }
                },
            );
        }

        // Agent done & PR open
        let done_items = mine(&[FactorySpot::AgentDone]);
        push_ride_cartons(
            proj_copy,
            &lane.repo.name,
            tape,
            &mut cmds,
            &mut labels,
            &mut hits,
            &done_items,
            belt_r.x0 + 0.3,
            lane.center_y,
            6.0,
            0.42,
            PixelColorToken::grey(200),
            &|it| format!("{} PR 준비", it.key),
        );

        let checking = mine(&[FactorySpot::PrOpen]);
        push_ride_cartons(
            proj_copy,
            &lane.repo.name,
            tape,
            &mut cmds,
            &mut labels,
            &mut hits,
            &checking,
            belt_r.x0 + 1.1,
            lane.center_y,
            6.0,
            0.36,
            PixelColorToken::grey(50),
            &|it| it.key.clone(),
        );

        // Inspection gate
        if let Some([p0, p1]) = lane.posts {
            let gate_count = lane.repo.gates.len();
            let lights: Vec<FactoryLight> = checking
                .first()
                .map(|it| it.lights.clone())
                .unwrap_or_default();
            cmds.push(DrawCmd {
                foot: Foot {
                    rect: FactoryRect::new(p0.x0, p0.y0, p1.x1, p1.y1),
                    layer: 1,
                },
                outline: Some(PixelColorToken::grey(900)),
                draw: Box::new(move |l| {
                    l.draw_box(&proj_copy, p0.x0, p0.y0, p0.x1, p0.y1, 0.0, 22.0, SHADE_DARK);
                    l.draw_box(&proj_copy, p1.x0, p1.y0, p1.x1, p1.y1, 0.0, 22.0, SHADE_DARK);
                    l.draw_box(
                        &proj_copy,
                        p0.x0 - 0.02,
                        p0.y0,
                        p1.x1 + 0.02,
                        p1.y1,
                        20.0,
                        6.0,
                        Shade {
                            top: PaintStyle::Solid(PixelColorToken::warning(400)),
                            left: PaintStyle::Solid(PixelColorToken::warning(600)),
                            right: PaintStyle::Solid(PixelColorToken::warning(500)),
                            hi: Some(PixelColorToken::warning(200)),
                            edge: None,
                            foot: None,
                        },
                    );
                    if gate_count > 0 {
                        for i in 0..gate_count {
                            let gy = p0.y0
                                + 0.1
                                + (((i as f32) + 0.5) * (p1.y1 - p0.y0 - 0.2))
                                    / (gate_count as f32);
                            let light = lights.get(i).copied().unwrap_or(FactoryLight::None);
                            l.face(
                                &proj_copy,
                                (p1.x1 + 0.02, gy - 0.05),
                                (p1.x1 + 0.02, gy + 0.05),
                                22.0,
                                25.0,
                                PaintStyle::Solid(light.color(blink)),
                            );
                        }
                    }
                }),
            });
            let gate_text = if lane.repo.gates.is_empty() {
                "검사 없음".to_string()
            } else {
                lane.repo.gates.join(" · ")
            };
            let gate_name = format!("{} 검수 게이트", lane.repo.name);
            let gate_foot = FactoryRect::new(p0.x0 - 0.1, p0.y0, p1.x1 + 0.1, p1.y1);
            let hit_id = gate_name.clone();
            hits.push(FactoryHitArea {
                id: hit_id.clone(),
                name: gate_name,
                detail: format!("{} 검수 게이트 · {gate_text}", lane.repo.name),
                foot: gate_foot,
                height_px: 30.0,
                bounds: proj_copy.bbox(gate_foot, 30.0),
                target: FactoryTarget::Gate {
                    repo: lane.repo.name.clone(),
                    gates: lane.repo.gates.clone(),
                    gids: checking.iter().map(|it| it.gid.clone()).collect(),
                },
                is_blocked: false,
            });
            let pt = proj_copy.project(p0.x1, lane.center_y, 40.0);
            labels.push(FactoryLabel {
                x: pt.x,
                y: pt.y,
                text: gate_text,
                color: if lane.repo.gates.is_empty() {
                    PixelColorToken::grey(300)
                } else {
                    PixelColorToken::success(300)
                },
                hit_id: Some(hit_id),
                align_start: false,
            });
        }

        // Reviewed & approving
        let reviewed_items = mine(&[FactorySpot::Reviewed]);
        push_ride_cartons(
            proj_copy,
            &lane.repo.name,
            tape,
            &mut cmds,
            &mut labels,
            &mut hits,
            &reviewed_items,
            7.5,
            lane.center_y,
            6.0,
            0.36,
            PixelColorToken::success(200),
            &|it| format!("{} 통과", it.key),
        );
        let approving_items = mine(&[FactorySpot::Approving]);
        push_ride_cartons(
            proj_copy,
            &lane.repo.name,
            tape,
            &mut cmds,
            &mut labels,
            &mut hits,
            &approving_items,
            8.55,
            lane.center_y,
            6.0,
            0.0,
            PixelColorToken::info(200),
            &|it| format!("{} 입고 중", it.key),
        );

        // Milestone pallet
        if let Some(pallet_r) = lane.pallet {
            let ms_items = mine(&[
                FactorySpot::Milestone,
                FactorySpot::MsHold,
                FactorySpot::Collecting,
            ]);
            let ms_tapes: Vec<PixelColorToken> = ms_items
                .iter()
                .take(6)
                .map(|it| match it.at {
                    FactorySpot::Milestone => PixelColorToken::success(500),
                    FactorySpot::MsHold => PixelColorToken::warning(500),
                    _ => PixelColorToken::info(500),
                })
                .collect();
            cmds.push(DrawCmd {
                foot: Foot {
                    rect: pallet_r,
                    layer: 0,
                },
                outline: Some(PixelColorToken::grey(900)),
                draw: Box::new(move |l| {
                    l.draw_box(
                        &proj_copy,
                        pallet_r.x0,
                        pallet_r.y0,
                        pallet_r.x1,
                        pallet_r.y1,
                        0.0,
                        4.0,
                        Shade {
                            top: PaintStyle::Solid(PixelColorToken::warning(600)),
                            left: PaintStyle::Solid(PixelColorToken::warning(800)),
                            right: PaintStyle::Solid(PixelColorToken::warning(700)),
                            hi: Some(PixelColorToken::warning(400)),
                            edge: None,
                            foot: None,
                        },
                    );
                    for (i, t_col) in ms_tapes.into_iter().enumerate() {
                        l.carton(
                            &proj_copy,
                            pallet_r.x0 + 0.22 + ((i % 3) as f32) * 0.24,
                            pallet_r.y0 + 0.17 + (((i / 3) % 2) as f32) * 0.28,
                            4.0,
                            t_col,
                            0.22,
                        );
                    }
                }),
            });
            let n_ms = ms_items
                .iter()
                .filter(|it| it.at == FactorySpot::Milestone)
                .count();
            let n_hold = ms_items
                .iter()
                .filter(|it| it.at == FactorySpot::MsHold)
                .count();
            let n_col = ms_items
                .iter()
                .filter(|it| it.at == FactorySpot::Collecting)
                .count();
            let mut parts = Vec::new();
            if n_ms > 0 {
                parts.push(format!("마일스톤 {n_ms}"));
            }
            if n_hold > 0 {
                parts.push(format!("완료 대기 {n_hold}"));
            }
            if n_col > 0 {
                parts.push(format!("수집 중 {n_col}"));
            }
            let txt = parts.join(" · ");
            let hit_id = push_hit_area(&mut hits, proj_copy,
                pallet_r,
                16.0,
                format!("{} 마일스톤 팔레트", lane.repo.name),
                format!("{} · {txt}", lane.repo.name),
                FactoryTarget::Tickets {
                    title: format!("{} · 마일스톤", lane.repo.name),
                    gids: ms_items.iter().map(|it| it.gid.clone()).collect(),
                },
                false,
            );
            let pt = proj_copy.project(pallet_r.center_x(), pallet_r.y1 + 0.1, 0.0);
            labels.push(FactoryLabel {
                x: pt.x,
                y: pt.y,
                text: txt,
                color: PixelColorToken::grey(50),
                hit_id: Some(hit_id),
                align_start: false,
            });
        }

        // Warehouse shelf
        if let Some(shelf_r) = lane.shelf {
            let staged = mine(&[FactorySpot::Staged]);
            let merged = mine(&[FactorySpot::Merged]);
            let staged_n = staged.len().min(4);
            let merged_n = merged.len().min(4);
            cmds.push(DrawCmd {
                foot: Foot {
                    rect: shelf_r,
                    layer: 0,
                },
                outline: Some(PixelColorToken::grey(900)),
                draw: Box::new(move |l| {
                    let post_shade = Shade {
                        top: PaintStyle::Solid(PixelColorToken::info(500)),
                        left: PaintStyle::Solid(PixelColorToken::info(700)),
                        right: PaintStyle::Solid(PixelColorToken::info(600)),
                        hi: None,
                        edge: None,
                        foot: None,
                    };
                    l.draw_box(
                        &proj_copy,
                        shelf_r.x0,
                        shelf_r.y0,
                        shelf_r.x0 + 0.06,
                        shelf_r.y0 + 0.06,
                        0.0,
                        30.0,
                        post_shade,
                    );
                    l.draw_box(
                        &proj_copy,
                        shelf_r.x1 - 0.06,
                        shelf_r.y0,
                        shelf_r.x1,
                        shelf_r.y0 + 0.06,
                        0.0,
                        30.0,
                        post_shade,
                    );
                    l.draw_box(
                        &proj_copy,
                        shelf_r.x0,
                        shelf_r.y0,
                        shelf_r.x1,
                        shelf_r.y1,
                        0.0,
                        2.0,
                        Shade {
                            top: PaintStyle::Solid(PixelColorToken::grey(400)),
                            left: PaintStyle::Solid(PixelColorToken::grey(600)),
                            right: PaintStyle::Solid(PixelColorToken::grey(500)),
                            hi: None,
                            edge: None,
                            foot: None,
                        },
                    );
                    l.draw_box(
                        &proj_copy,
                        shelf_r.x0,
                        shelf_r.y0,
                        shelf_r.x1,
                        shelf_r.y1,
                        15.0,
                        2.0,
                        Shade {
                            top: PaintStyle::Solid(PixelColorToken::grey(400)),
                            left: PaintStyle::Solid(PixelColorToken::info(700)),
                            right: PaintStyle::Solid(PixelColorToken::info(600)),
                            hi: Some(PixelColorToken::grey(200)),
                            edge: None,
                            foot: None,
                        },
                    );
                    for i in 0..staged_n {
                        l.carton(
                            &proj_copy,
                            shelf_r.x0 + 0.3 + ((i % 2) as f32) * 0.45,
                            shelf_r.y0 + 0.35 + ((i / 2) as f32) * 0.5,
                            2.0,
                            tape,
                            0.36,
                        );
                    }
                    for i in 0..merged_n {
                        l.carton(
                            &proj_copy,
                            shelf_r.x0 + 0.3 + ((i % 2) as f32) * 0.45,
                            shelf_r.y0 + 0.35 + ((i / 2) as f32) * 0.5,
                            17.0,
                            PixelColorToken::success(500),
                            0.36,
                        );
                    }
                    l.draw_box(
                        &proj_copy,
                        shelf_r.x0,
                        shelf_r.y1 - 0.06,
                        shelf_r.x0 + 0.06,
                        shelf_r.y1,
                        0.0,
                        30.0,
                        post_shade,
                    );
                    l.draw_box(
                        &proj_copy,
                        shelf_r.x1 - 0.06,
                        shelf_r.y1 - 0.06,
                        shelf_r.x1,
                        shelf_r.y1,
                        0.0,
                        30.0,
                        post_shade,
                    );
                }),
            });
            let shelf_text = if merged.is_empty() {
                format!("창고 {}", staged.len())
            } else {
                format!("창고 {} · 머지 {}", staged.len(), merged.len())
            };
            let mut shelf_gids: Vec<String> = staged.iter().map(|it| it.gid.clone()).collect();
            shelf_gids.extend(merged.iter().map(|it| it.gid.clone()));
            let hit_id = push_hit_area(&mut hits, proj_copy,
                shelf_r,
                32.0,
                format!("{} {shelf_text}", lane.repo.name),
                format!("{} · {shelf_text}", lane.repo.name),
                FactoryTarget::Tickets {
                    title: format!("{} · {shelf_text}", lane.repo.name),
                    gids: shelf_gids,
                },
                false,
            );
            let pt = proj_copy.project(shelf_r.center_x(), lane.center_y, 44.0);
            labels.push(FactoryLabel {
                x: pt.x,
                y: pt.y,
                text: shelf_text,
                color: PixelColorToken::grey(50),
                hit_id: Some(hit_id),
                align_start: false,
            });
        }

        // Shipping dock (train truck or quick van)
        if let Some(dock_r) = lane.dock {
            let deploying = mine(&[FactorySpot::Deploying]);
            let deploying_n = deploying.len().min(3);
            let is_train = lane.repo.train;
            let len = dock_r.x1 - dock_r.x0 - 0.5;
            let vh: f32 = if is_train { 22.0 } else { 15.0 };
            cmds.push(DrawCmd {
                foot: Foot {
                    rect: dock_r,
                    layer: 0,
                },
                outline: Some(PixelColorToken::grey(900)),
                draw: Box::new(move |l| {
                    let body_shade = if is_train {
                        Shade {
                            top: PaintStyle::Solid(PixelColorToken::grey(100)),
                            left: PaintStyle::Solid(PixelColorToken::grey(200)),
                            right: PaintStyle::Solid(PixelColorToken::grey(100)),
                            hi: Some(PixelColorToken::grey(50)),
                            edge: None,
                            foot: None,
                        }
                    } else {
                        Shade {
                            top: PaintStyle::Solid(PixelColorToken::warning(300)),
                            left: PaintStyle::Solid(PixelColorToken::warning(500)),
                            right: PaintStyle::Solid(PixelColorToken::warning(400)),
                            hi: Some(PixelColorToken::warning(200)),
                            edge: None,
                            foot: None,
                        }
                    };
                    l.draw_box(
                        &proj_copy,
                        dock_r.x0,
                        dock_r.y0,
                        dock_r.x0 + len,
                        dock_r.y1,
                        4.0,
                        vh,
                        body_shade,
                    );
                    l.face(
                        &proj_copy,
                        (dock_r.x0 + 0.08, dock_r.y1),
                        (dock_r.x0 + len - 0.08, dock_r.y1),
                        10.0,
                        13.0,
                        PaintStyle::Solid(if is_train {
                            PixelColorToken::primary(500)
                        } else {
                            PixelColorToken::warning(700)
                        }),
                    );
                    l.draw_box(
                        &proj_copy,
                        dock_r.x0 + len + 0.04,
                        dock_r.y0 + 0.05,
                        dock_r.x1,
                        dock_r.y1 - 0.05,
                        4.0,
                        vh - 6.0,
                        Shade {
                            top: PaintStyle::Solid(PixelColorToken::primary(400)),
                            left: PaintStyle::Solid(PixelColorToken::primary(700)),
                            right: PaintStyle::Solid(PixelColorToken::primary(600)),
                            hi: Some(PixelColorToken::primary(300)),
                            edge: None,
                            foot: None,
                        },
                    );
                    l.face(
                        &proj_copy,
                        (dock_r.x1, dock_r.y0 + 0.15),
                        (dock_r.x1, dock_r.y1 - 0.15),
                        vh - 10.0,
                        vh - 4.0,
                        PaintStyle::Solid(PixelColorToken::info(200)),
                    );
                    l.face(
                        &proj_copy,
                        (dock_r.x0 + len + 0.12, dock_r.y1 - 0.05),
                        (dock_r.x1 - 0.08, dock_r.y1 - 0.05),
                        vh - 10.0,
                        vh - 4.0,
                        PaintStyle::Solid(PixelColorToken::info(300)),
                    );
                    for i in 0..deploying_n {
                        l.carton(
                            &proj_copy,
                            dock_r.x0 + 0.25 + (i as f32) * 0.32,
                            dock_r.center_y(),
                            4.0 + vh,
                            tape,
                            0.28,
                        );
                    }
                }),
            });
            for wx in [dock_r.x0 + 0.25, dock_r.x0 + len - 0.2, dock_r.x1 - 0.2] {
                let wp = proj_copy.project(wx, dock_r.y1, 0.0);
                cmds.push(DrawCmd {
                    foot: Foot {
                        rect: FactoryRect::new(wx - 0.1, dock_r.y1 - 0.1, wx + 0.1, dock_r.y1 + 0.05),
                        layer: 1,
                    },
                    outline: None,
                    draw: Box::new(move |l| {
                        let pal = wheel_palette();
                        l.sprite(WHEEL_SPRITE, &pal, wp.x, wp.y + 1.0);
                    }),
                });
            }
            let dock_text = if !deploying.is_empty() {
                format!("출하 중 {}", deploying.len())
            } else if is_train {
                "트레인".to_string()
            } else {
                "퀵 배송".to_string()
            };
            let hit_id = push_hit_area(&mut hits, proj_copy,
                dock_r,
                vh + 4.0,
                format!(
                    "{} {}",
                    lane.repo.name,
                    if is_train { "트럭" } else { "퀵 배송" }
                ),
                format!("{} · {dock_text}", lane.repo.name),
                FactoryTarget::Truck {
                    repo: lane.repo.name.clone(),
                    train: is_train,
                    deploying_gids: deploying.iter().map(|it| it.gid.clone()).collect(),
                },
                false,
            );
            let pt = proj_copy.project(dock_r.center_x(), dock_r.y1 + 0.15, 0.0);
            labels.push(FactoryLabel {
                x: pt.x,
                y: pt.y,
                text: dock_text,
                color: if deploying.is_empty() {
                    PixelColorToken::grey(50)
                } else {
                    PixelColorToken::success(200)
                },
                hit_id: Some(hit_id),
                align_start: false,
            });
        }
    }

    // 5. Automation crew robots
    for slot in &layout.crew {
        let r = slot.rect;
        let sp = proj_copy.project(r.center_x(), r.center_y(), 0.0);
        let pal = robot_palette(&slot.crew, blink);
        let failed = slot.crew.status == FactoryCrewStatus::Fail;
        let bob = if slot.crew.status == FactoryCrewStatus::Run && f.is_multiple_of(4) {
            -1.0
        } else {
            0.0
        };
        cmds.push(DrawCmd {
            foot: Foot { rect: r, layer: 0 },
            outline: None,
            draw: Box::new(move |l| {
                if failed {
                    l.sprite_fallen(ROBOT_SPRITE, &pal, sp.x, sp.y + bob);
                } else {
                    l.sprite(ROBOT_SPRITE, &pal, sp.x, sp.y + bob);
                }
            }),
        });
        let text = format!("{} · {}", slot.crew.name, slot.crew.note);
        let hit_id = push_hit_area(&mut hits, proj_copy,
            r,
            24.0,
            format!("{text} 로봇"),
            format!("자동화 로봇 · {text}"),
            FactoryTarget::Robot {
                key: slot.crew.key,
                name: slot.crew.name.to_string(),
                note: slot.crew.note.clone(),
                status: slot.crew.status,
            },
            failed,
        );
        let pt = proj_copy.project(r.center_x(), r.center_y() + 0.4, 0.0);
        labels.push(FactoryLabel {
            x: pt.x,
            y: pt.y,
            text,
            color: match slot.crew.status {
                FactoryCrewStatus::Fail => PixelColorToken::danger(200),
                FactoryCrewStatus::Run => PixelColorToken::success(200),
                _ => PixelColorToken::grey(300),
            },
            hit_id: Some(hit_id),
            align_start: false,
        });
    }

    // 6. Paint shell, floor, shadows, then all objects in painter order
    let mut canvas = PixelCanvas::new(proj.width, proj.height, PixelColorToken::grey(900));
    let mut shell = PixelLayer::new(canvas.w, canvas.h);
    let w = layout.width;
    let h = layout.height;

    shell.face(&proj_copy, (0.0, 0.0), (0.0, h), 0.0, FACTORY_WALL_H, PaintStyle::WallLeft);
    shell.face(&proj_copy, (0.0, 0.0), (w, 0.0), 0.0, FACTORY_WALL_H, PaintStyle::WallRight);
    shell.face(
        &proj_copy,
        (0.0, 0.0),
        (w, 0.0),
        FACTORY_WALL_H - 3.0,
        FACTORY_WALL_H,
        PaintStyle::Solid(PixelColorToken::grey(700)),
    );
    shell.face(
        &proj_copy,
        (0.0, 0.0),
        (0.0, h),
        FACTORY_WALL_H - 3.0,
        FACTORY_WALL_H,
        PaintStyle::Solid(PixelColorToken::grey(800)),
    );

    // Back-wall windows
    let mut wx = 0.5_f32;
    while wx + 0.8 < FACTORY_BOARD_SPAN.0 {
        shell.face(
            &proj_copy,
            (wx, 0.0),
            (wx + 0.8, 0.0),
            FACTORY_WALL_H - 22.0,
            FACTORY_WALL_H - 9.0,
            PaintStyle::Solid(PixelColorToken::grey(700)),
        );
        shell.face(
            &proj_copy,
            (wx + 0.06, 0.0),
            (wx + 0.74, 0.0),
            FACTORY_WALL_H - 21.0,
            FACTORY_WALL_H - 10.0,
            PaintStyle::WindowGlass,
        );
        wx += 2.0;
    }

    // Roller door
    shell.face(&proj_copy, (0.0, 0.75), (0.0, 2.6), 0.0, 34.0, PaintStyle::RollerDoor);
    shell.face(&proj_copy, (0.0, 0.75), (0.0, 2.6), 0.0, 5.0, PaintStyle::Hazard);

    // Release schedule board on back wall
    shell.face(
        &proj_copy,
        (FACTORY_BOARD_SPAN.0, 0.0),
        (FACTORY_BOARD_SPAN.1, 0.0),
        12.0,
        54.0,
        PaintStyle::Solid(PixelColorToken::grey(700)),
    );
    shell.face(
        &proj_copy,
        (FACTORY_BOARD_SPAN.0 + 0.1, 0.0),
        (FACTORY_BOARD_SPAN.1 - 0.1, 0.0),
        14.0,
        52.0,
        PaintStyle::Solid(PixelColorToken::grey(900)),
    );
    shell.face(
        &proj_copy,
        (FACTORY_BOARD_SPAN.0 + 0.2, 0.0),
        (FACTORY_BOARD_SPAN.1 - 0.2, 0.0),
        16.0,
        17.0,
        PaintStyle::Solid(if scene.release.hold {
            PixelColorToken::danger(700)
        } else {
            PixelColorToken::success(700)
        }),
    );

    // Floor base & 2x2 tiles
    shell.poly(
        &[
            proj_copy.project(0.0, 0.0, 0.0),
            proj_copy.project(w, 0.0, 0.0),
            proj_copy.project(w, h, 0.0),
            proj_copy.project(0.0, h, 0.0),
        ],
        PaintStyle::Solid(PixelColorToken::grey(400)),
    );
    let mut tx = 0;
    while (tx as f32) < w {
        let mut ty = 0;
        while (ty as f32) < h {
            let base = if (tx + ty) % 4 != 0 {
                PixelColorToken::grey(300)
            } else {
                PixelColorToken::grey(200)
            };
            let fx = tx as f32;
            let fy = ty as f32;
            let x1 = w.min(fx + 2.0) - 0.06;
            let y1 = h.min(fy + 2.0) - 0.06;
            shell.poly(
                &[
                    proj_copy.project(fx + 0.06, fy + 0.06, 0.0),
                    proj_copy.project(x1, fy + 0.06, 0.0),
                    proj_copy.project(x1, y1, 0.0),
                    proj_copy.project(fx + 0.06, y1, 0.0),
                ],
                PaintStyle::FloorTile(base),
            );
            ty += 2;
        }
        tx += 2;
    }
    shell.face(
        &proj_copy,
        (0.0, h),
        (w, h),
        -8.0,
        0.0,
        PaintStyle::Solid(PixelColorToken::grey(600)),
    );
    shell.face(
        &proj_copy,
        (w, 0.0),
        (w, h),
        -8.0,
        0.0,
        PaintStyle::Solid(PixelColorToken::grey(500)),
    );
    canvas.commit(shell, None);

    // Floor markings & drop shadows
    let mut marks = PixelLayer::new(canvas.w, canvas.h);
    for lane in &layout.lanes {
        if let Some(dock) = lane.dock {
            marks.poly(
                &[
                    proj_copy.project(dock.x0 - 0.1, dock.y0 - 0.2, 0.0),
                    proj_copy.project(w - 0.05, dock.y0 - 0.2, 0.0),
                    proj_copy.project(w - 0.05, dock.y1 + 0.2, 0.0),
                    proj_copy.project(dock.x0 - 0.1, dock.y1 + 0.2, 0.0),
                ],
                PaintStyle::Hazard,
            );
        }
    }
    for cmd in &cmds {
        if cmd.foot.layer == 0 {
            marks.shadow(&proj_copy, cmd.foot.rect);
        }
    }
    canvas.commit(marks, None);

    // Objects in painter order
    for cmd in order_draw_cmds(cmds) {
        let mut obj_layer = PixelLayer::new(canvas.w, canvas.h);
        (cmd.draw)(&mut obj_layer);
        canvas.commit(obj_layer, cmd.outline);
    }

    FactoryRasterFrame {
        width: proj.width,
        height: proj.height,
        pixels: canvas.buf,
        labels,
        hits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{PrChecks, PullRequest, RepoAgent, RepoInfo, Run, StateMeta};
    use serde_json::json;

    fn sample_state() -> DashboardState {
        DashboardState {
            meta: StateMeta {
                settings: json!({
                    "max_active_runs": 3,
                    "release": {
                        "weekdays": [0, 1, 2, 3, 4],
                        "at": "16:00",
                        "window_min": 30
                    }
                }),
                next_release_at: "2026-12-30 16:00".to_string(),
                release_hold: false,
                ..Default::default()
            },
            repos: vec![
                RepoInfo {
                    name: "app".to_string(),
                    agent: RepoAgent {
                        tool: "claude".to_string(),
                        model: Some("sonnet".to_string()),
                    },
                    checks: vec!["lint".to_string(), "test".to_string()],
                    ci: true,
                    deploy: Some(json!({"train": true})),
                    max_rework: 3,
                    ..Default::default()
                },
                RepoInfo {
                    name: "idle-repo".to_string(),
                    agent: RepoAgent {
                        tool: "codex".to_string(),
                        model: None,
                    },
                    ..Default::default()
                },
            ],
            tickets: vec![
                Ticket {
                    gid: "t-q1".to_string(),
                    key: "TP-1".to_string(),
                    name: "Queued task".to_string(),
                    stage: "queued".to_string(),
                    ..Default::default()
                },
                Ticket {
                    gid: "t-run".to_string(),
                    key: "TP-2".to_string(),
                    name: "Working task".to_string(),
                    stage: "in_progress".to_string(),
                    ..Default::default()
                },
                Ticket {
                    gid: "t-blk".to_string(),
                    key: "TP-3".to_string(),
                    name: "Blocked task".to_string(),
                    stage: "blocked".to_string(),
                    ..Default::default()
                },
                Ticket {
                    gid: "t-pr".to_string(),
                    key: "TP-4".to_string(),
                    name: "Review PR".to_string(),
                    stage: "pr_open".to_string(),
                    ..Default::default()
                },
                Ticket {
                    gid: "t-ms".to_string(),
                    key: "TP-5".to_string(),
                    name: "Milestone item".to_string(),
                    stage: "milestone".to_string(),
                    ..Default::default()
                },
                Ticket {
                    gid: "t-st".to_string(),
                    key: "TP-6".to_string(),
                    name: "Staged item".to_string(),
                    stage: "staged".to_string(),
                    ..Default::default()
                },
                Ticket {
                    gid: "t-dep".to_string(),
                    key: "TP-7".to_string(),
                    name: "Deploying item".to_string(),
                    stage: "deploying".to_string(),
                    ..Default::default()
                },
            ],
            runs: vec![
                Run {
                    ticket_gid: "t-run".to_string(),
                    repo: "app".to_string(),
                    state: Some("active".to_string()),
                    created_at: "2026-12-29T01:00:00Z".to_string(),
                    ..Default::default()
                },
                Run {
                    ticket_gid: "t-blk".to_string(),
                    repo: "app".to_string(),
                    state: Some("active".to_string()),
                    created_at: "2026-12-29T02:00:00Z".to_string(),
                    ws_comment: Some("BLOCKED: need decision".to_string()),
                    ..Default::default()
                },
            ],
            prs: vec![
                PullRequest {
                    ticket_gid: "t-pr".to_string(),
                    repo: "app".to_string(),
                    number: 42,
                    checks: Some(PrChecks {
                        rows: vec![
                            CheckRow {
                                name: "lint".to_string(),
                                status: "pass".to_string(),
                                ..Default::default()
                            },
                            CheckRow {
                                name: "test".to_string(),
                                status: "running".to_string(),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                PullRequest {
                    ticket_gid: "t-ms".to_string(),
                    repo: "app".to_string(),
                    number: 43,
                    ..Default::default()
                },
                PullRequest {
                    ticket_gid: "t-st".to_string(),
                    repo: "app".to_string(),
                    number: 44,
                    ..Default::default()
                },
                PullRequest {
                    ticket_gid: "t-dep".to_string(),
                    repo: "app".to_string(),
                    number: 45,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn layout_footprints_do_not_overlap_and_busy_lanes_come_first() {
        let state = sample_state();
        let scene = build_factory_scene(&state, None, None);
        assert_eq!(scene.max_runs, 3);
        assert_eq!(scene.crates.len(), 1);
        assert_eq!(scene.benches.len(), 2);
        assert_eq!(scene.items.len(), 4);

        let layout = compute_factory_layout(&scene);
        assert_eq!(layout.benches.len(), 3);
        assert_eq!(layout.lanes.len(), 2);
        assert!(layout.lanes[0].open);
        assert_eq!(layout.lanes[0].repo.name, "app");
        assert!(layout.lanes[0].pallet.is_some());
        assert!(!layout.lanes[1].open);
        assert_eq!(layout.lanes[1].repo.name, "idle-repo");

        let feet = factory_layout_footprints(&layout);
        for i in 0..feet.len() {
            for j in (i + 1)..feet.len() {
                assert!(
                    !feet[i].1.overlaps(feet[j].1),
                    "footprints overlap: {} ({:?}) vs {} ({:?})",
                    feet[i].0,
                    feet[i].1,
                    feet[j].0,
                    feet[j].1
                );
            }
        }
    }

    #[test]
    fn repo_filter_scopes_scene_to_matching_repo() {
        let state = sample_state();
        let filtered = build_factory_scene(&state, None, Some("idle-repo"));
        assert_eq!(filtered.repos.len(), 1);
        assert_eq!(filtered.repos[0].name, "idle-repo");
        assert!(filtered.benches.is_empty());
        assert!(filtered.items.is_empty());

        let app_only = build_factory_scene(&state, None, Some("app"));
        assert_eq!(app_only.repos.len(), 1);
        assert_eq!(app_only.repos[0].name, "app");
        assert_eq!(app_only.benches.len(), 2);
        assert_eq!(app_only.items.len(), 4);
    }

    #[test]
    fn rasterizer_produces_valid_hits_animation_diff_and_hit_testing() {
        let state = sample_state();
        let scene = build_factory_scene(&state, None, None);
        let layout = compute_factory_layout(&scene);
        let proj = compute_factory_projection(&layout);

        let f0 = rasterize_factory_frame(&scene, &layout, &proj, 0);
        let f1 = rasterize_factory_frame(&scene, &layout, &proj, 1);

        assert_eq!(f0.pixels.len(), (proj.width * proj.height) as usize);
        assert_ne!(
            f0.pixels, f1.pixels,
            "consecutive animation frames should differ (moving belts / animated worker)"
        );

        // Hit-testing the center of a bench hit box returns a ticket target.
        let bench_hit = f0
            .hits
            .iter()
            .find(|h| h.name.contains("TP-3") && h.is_blocked)
            .expect("blocked bench hit should exist");
        let cx = bench_hit.bounds.x + bench_hit.bounds.w * 0.5;
        let cy = bench_hit.bounds.y + bench_hit.bounds.h * 0.5;
        let matched = hit_test_factory(&f0.hits, cx, cy).expect("should hit blocked bench");
        assert!(matched.bounds.contains(cx, cy));

        // Outside the canvas should return None.
        assert!(hit_test_factory(&f0.hits, -50.0, -50.0).is_none());

        // BGRA scaling produces exact expected byte count.
        let (sw, sh, bgra) = f0.to_bgra_scaled(2, |_| [10, 20, 30, 255]);
        assert_eq!(sw, proj.width * 2);
        assert_eq!(sh, proj.height * 2);
        assert_eq!(bgra.len(), (sw * sh * 4) as usize);
    }
}
