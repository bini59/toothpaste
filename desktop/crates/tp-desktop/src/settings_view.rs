use crate::shell::{DesktopShell, display_app_version};
use crate::start_update_view::render_server_update_card;
use crate::theme::{ThemePreference, TpPalette, TpTheme, palette_from_theme};
use crate::ui::{
    AgentPriorityTier, PillTone, SegmentedOption, agent_priority_chips, code_expiry_bar,
    copy_command_chip, format_relative_time, help_tooltip_badge, pill_badge, segmented_control,
    server_color_badge, text_secondary_size, toggle_switch, toggle_switch_disabled, unit_input_row,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, relative, rems,
};
use tp_core::{
    AGENT_MODE_POOL, AGENT_MODE_SINGLE, AGENT_ROLES, AgentAccounts, AgentConf, AgentLoginState,
    AgentModelsState, AgentPoolEntry, AgentPreviewResponse, AgentPreviewSource, AsanaStatus,
    ConfigChange, ConfigSaveFlow, ConfigState, DEFAULT_AGENT_FALLBACK_ORDER, DesktopPlatform,
    DesktopUpdateRelease, DownloadProgress, GitHubDevice, GitHubStatus, GlobalConf, LanStatus,
    McpServerList, ModeInfo, ModePreviewResponse, NotionAccounts, NotificationPriority,
    RequestSlot, RequestToken, ServerProfile, ServerUpdateInfo, SkillDetail, SkillEntry,
    SkillsInventory, ThemeList, TunnelStatus, agent_role_label, diff_json_object,
    format_config_value, format_timestamp_value, hideable_project_candidates,
    move_fallback_provider, role_supports_agent_pool, summarize_release_notes,
};

const RELEASES_FALLBACK_URL: &str = "https://github.com/bini59/toothpaste/releases";
const WEEKDAY_NAMES: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];
const SKILL_AGENTS: [(&str, &str); 3] = [
    ("codex", "Codex"),
    ("claude", "Claude Code"),
    ("agy", "Antigravity"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppUpdatePhase {
    #[default]
    Idle,
    Checking,
    Downloading,
    Installing,
    Restarting,
}

impl AppUpdatePhase {
    pub fn is_busy(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

#[derive(Debug, Clone)]
pub struct AppUpdateState {
    pub platform: DesktopPlatform,
    pub phase: AppUpdatePhase,
    pub latest: Option<DesktopUpdateRelease>,
    pub update_available: bool,
    pub progress: Option<DownloadProgress>,
    pub last_checked_at: Option<String>,
    pub error: Option<String>,
}

impl AppUpdateState {
    pub fn new() -> Self {
        Self {
            platform: DesktopPlatform::current(),
            phase: AppUpdatePhase::Idle,
            latest: None,
            update_available: false,
            progress: None,
            last_checked_at: None,
            error: None,
        }
    }
}

impl Default for AppUpdateState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GlobalSettingsSection {
    #[default]
    Agents,
    Skills,
    Mcp,
    Git,
    Asana,
    Notion,
    Release,
    Garden,
    Notifications,
    Theme,
    Advanced,
}

impl GlobalSettingsSection {
    pub const ALL: [Self; 11] = [
        Self::Agents,
        Self::Skills,
        Self::Mcp,
        Self::Git,
        Self::Asana,
        Self::Notion,
        Self::Release,
        Self::Garden,
        Self::Notifications,
        Self::Theme,
        Self::Advanced,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Agents => "agents",
            Self::Skills => "skills",
            Self::Mcp => "mcp",
            Self::Git => "git",
            Self::Asana => "asana",
            Self::Notion => "notion",
            Self::Release => "release",
            Self::Garden => "garden",
            Self::Notifications => "notifications",
            Self::Theme => "theme",
            Self::Advanced => "advanced",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Agents => "에이전트",
            Self::Skills => "스킬",
            Self::Mcp => "MCP",
            Self::Git => "Git · GitHub",
            Self::Asana => "Asana",
            Self::Notion => "Notion",
            Self::Release => "배포 열차",
            Self::Garden => "정원사",
            Self::Notifications => "알림",
            Self::Theme => "테마",
            Self::Advanced => "고급",
        }
    }
}

pub struct GlobalSettingsInputs {
    pub owner_name: Entity<InputState>,
    pub git_user: Entity<InputState>,
    pub branch_prefix: Entity<InputState>,
    pub worktree_root: Entity<InputState>,
    pub clone_root: Entity<InputState>,
    pub asana_tag: Entity<InputState>,
    pub milestone_tag: Entity<InputState>,
    pub max_active_runs: Entity<InputState>,
    pub agent_max_min: Entity<InputState>,
    pub agent_max_tool_calls: Entity<InputState>,
    pub agent_max_tokens: Entity<InputState>,
    pub stall_idle_min: Entity<InputState>,
    pub stall_tool_min: Entity<InputState>,
    pub stall_repeat_count: Entity<InputState>,
    pub agent_fallback_threshold: Entity<InputState>,
    pub agent_fallback_cooldown_min: Entity<InputState>,
    pub review_max_parallel: Entity<InputState>,
    pub review_max_rework_rounds: Entity<InputState>,
    pub check_timeout_min: Entity<InputState>,
    pub check_max_parallel: Entity<InputState>,
    pub release_at: Entity<InputState>,
    pub release_window_min: Entity<InputState>,
    pub release_timezone: Entity<InputState>,
    pub release_staging_branch: Entity<InputState>,
    pub release_main_branch: Entity<InputState>,
    pub deploy_timeout_min: Entity<InputState>,
    pub update_check_min: Entity<InputState>,
    pub agent_instructions: Entity<TextareaState>,
    pub cors_origin_add: Entity<InputState>,
    pub gh_issue_repo: Entity<InputState>,
    pub gh_issue_prefix: Entity<InputState>,
    pub login_secret: Entity<InputState>,
    pub asana_pat: Entity<InputState>,
    pub skill_name: Entity<InputState>,
    pub skill_content: Entity<TextareaState>,
    pub mcp_name: Entity<InputState>,
    pub mcp_json: Entity<TextareaState>,
    pub lan_org: Entity<InputState>,
    pub mode_admins: Entity<InputState>,
    pub start_owner_name: Entity<InputState>,
    pub hide_project_filter: Entity<InputState>,
}

impl GlobalSettingsInputs {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            owner_name: cx.new(|cx| InputState::new(window, cx).placeholder("예: the owner")),
            git_user: cx.new(|cx| InputState::new(window, cx).placeholder("git 사용자 이름")),
            branch_prefix: cx.new(|cx| InputState::new(window, cx).placeholder("tp/")),
            worktree_root: cx.new(|cx| InputState::new(window, cx).placeholder("~/tp-work/worktrees")),
            clone_root: cx.new(|cx| InputState::new(window, cx).placeholder("~/tp-work/repos")),
            asana_tag: cx.new(|cx| InputState::new(window, cx).placeholder("orca")),
            milestone_tag: cx.new(|cx| InputState::new(window, cx).placeholder("milestone")),
            max_active_runs: cx.new(|cx| InputState::new(window, cx).placeholder("1~10")),
            agent_max_min: cx.new(|cx| InputState::new(window, cx).placeholder("45")),
            agent_max_tool_calls: cx.new(|cx| InputState::new(window, cx).placeholder("0")),
            agent_max_tokens: cx.new(|cx| InputState::new(window, cx).placeholder("0")),
            stall_idle_min: cx.new(|cx| InputState::new(window, cx).placeholder("10")),
            stall_tool_min: cx.new(|cx| InputState::new(window, cx).placeholder("8")),
            stall_repeat_count: cx.new(|cx| InputState::new(window, cx).placeholder("4")),
            agent_fallback_threshold: cx.new(|cx| InputState::new(window, cx).placeholder("98")),
            agent_fallback_cooldown_min: cx.new(|cx| InputState::new(window, cx).placeholder("30")),
            review_max_parallel: cx.new(|cx| InputState::new(window, cx).placeholder("1~8")),
            review_max_rework_rounds: cx.new(|cx| InputState::new(window, cx).placeholder("0")),
            check_timeout_min: cx.new(|cx| InputState::new(window, cx).placeholder("15")),
            check_max_parallel: cx.new(|cx| InputState::new(window, cx).placeholder("2")),
            release_at: cx.new(|cx| InputState::new(window, cx).placeholder("10:00")),
            release_window_min: cx.new(|cx| InputState::new(window, cx).placeholder("60")),
            release_timezone: cx.new(|cx| InputState::new(window, cx).placeholder("Asia/Seoul")),
            release_staging_branch: cx.new(|cx| InputState::new(window, cx).placeholder("staging")),
            release_main_branch: cx.new(|cx| InputState::new(window, cx).placeholder("main")),
            deploy_timeout_min: cx.new(|cx| InputState::new(window, cx).placeholder("30")),
            update_check_min: cx.new(|cx| InputState::new(window, cx).placeholder("360")),
            agent_instructions: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("모든 에이전트 실행에 추가로 전달할 지침을 적으세요.")
            }),
            cors_origin_add: cx
                .new(|cx| InputState::new(window, cx).placeholder("https://app.example.com")),
            gh_issue_repo: cx.new(|cx| InputState::new(window, cx).placeholder("레포 이름")),
            gh_issue_prefix: cx.new(|cx| InputState::new(window, cx).placeholder("접두어 (예: TP)")),
            login_secret: cx.new(|cx| InputState::new(window, cx).placeholder("코드 또는 토큰 입력")),
            asana_pat: cx.new(|cx| InputState::new(window, cx).placeholder("Asana PAT 붙여넣기")),
            skill_name: cx.new(|cx| InputState::new(window, cx).placeholder("my-skill")),
            skill_content: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("---\nname: my-skill\ndescription: 설명\n---\n\n스킬 지침")
            }),
            mcp_name: cx.new(|cx| InputState::new(window, cx).placeholder("서버 이름")),
            mcp_json: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("{\n  \"url\": \"https://...\"\n}")
            }),
            lan_org: cx.new(|cx| InputState::new(window, cx).placeholder("your-org")),
            mode_admins: cx
                .new(|cx| InputState::new(window, cx).placeholder("비우면 연결된 GitHub 계정")),
            start_owner_name: cx.new(|cx| InputState::new(window, cx).placeholder("예: the owner")),
            hide_project_filter: cx
                .new(|cx| InputState::new(window, cx).placeholder("숨길 프로젝트 검색 (이름 또는 GID)...")),
        }
    }

    pub fn sync_from_global(&self, g: &GlobalConf, window: &mut Window, cx: &mut App) {
        self.owner_name
            .update(cx, |s, cx| s.set_value(g.owner_name.clone(), window, cx));
        let start_name = if g.owner_name == tp_core::DEFAULT_OWNER_NAME {
            String::new()
        } else {
            g.owner_name.clone()
        };
        self.start_owner_name
            .update(cx, |s, cx| s.set_value(start_name, window, cx));
        self.git_user
            .update(cx, |s, cx| s.set_value(g.git_user.clone(), window, cx));
        self.branch_prefix
            .update(cx, |s, cx| s.set_value(g.branch_prefix.clone(), window, cx));
        self.worktree_root
            .update(cx, |s, cx| s.set_value(g.worktree_root.clone(), window, cx));
        self.clone_root
            .update(cx, |s, cx| s.set_value(g.clone_root.clone(), window, cx));
        self.asana_tag
            .update(cx, |s, cx| s.set_value(g.asana_tag.clone(), window, cx));
        self.milestone_tag
            .update(cx, |s, cx| s.set_value(g.milestone_tag.clone(), window, cx));
        self.max_active_runs.update(cx, |s, cx| {
            s.set_value(g.max_active_runs.to_string(), window, cx)
        });
        self.agent_max_min.update(cx, |s, cx| {
            s.set_value(g.agent_max_min.to_string(), window, cx)
        });
        self.agent_max_tool_calls.update(cx, |s, cx| {
            s.set_value(g.agent_max_tool_calls.to_string(), window, cx)
        });
        self.agent_max_tokens.update(cx, |s, cx| {
            s.set_value(g.agent_max_tokens.to_string(), window, cx)
        });
        self.stall_idle_min.update(cx, |s, cx| {
            s.set_value(g.stall.idle_min.to_string(), window, cx)
        });
        self.stall_tool_min.update(cx, |s, cx| {
            s.set_value(g.stall.tool_min.to_string(), window, cx)
        });
        self.stall_repeat_count.update(cx, |s, cx| {
            s.set_value(g.stall.repeat_count.to_string(), window, cx)
        });
        self.agent_fallback_threshold.update(cx, |s, cx| {
            s.set_value(
                g.agent_fallback.utilization_threshold.to_string(),
                window,
                cx,
            )
        });
        self.agent_fallback_cooldown_min.update(cx, |s, cx| {
            s.set_value(g.agent_fallback.cooldown_minutes.to_string(), window, cx)
        });
        self.review_max_parallel.update(cx, |s, cx| {
            s.set_value(g.review.max_parallel.to_string(), window, cx)
        });
        self.review_max_rework_rounds.update(cx, |s, cx| {
            s.set_value(g.review.max_rework_rounds.to_string(), window, cx)
        });
        self.check_timeout_min.update(cx, |s, cx| {
            s.set_value(g.check.timeout_min.to_string(), window, cx)
        });
        self.check_max_parallel.update(cx, |s, cx| {
            s.set_value(g.check.max_parallel.to_string(), window, cx)
        });
        self.release_at
            .update(cx, |s, cx| s.set_value(g.release.at.clone(), window, cx));
        self.release_window_min.update(cx, |s, cx| {
            s.set_value(g.release.window_min.to_string(), window, cx)
        });
        self.release_timezone.update(cx, |s, cx| {
            s.set_value(g.release.timezone.clone(), window, cx)
        });
        self.release_staging_branch.update(cx, |s, cx| {
            s.set_value(g.release.staging_branch.clone(), window, cx)
        });
        self.release_main_branch.update(cx, |s, cx| {
            s.set_value(g.release.main_branch.clone(), window, cx)
        });
        self.deploy_timeout_min.update(cx, |s, cx| {
            s.set_value(g.deploy.deploy_timeout_min.to_string(), window, cx)
        });
        self.update_check_min.update(cx, |s, cx| {
            s.set_value(g.update.check_min.to_string(), window, cx)
        });
        self.agent_instructions.update(cx, |s, cx| {
            s.set_value(g.agent_instructions.clone(), window, cx)
        });
    }

    pub fn apply_to_global(&self, g: &mut GlobalConf, cx: &App) {
        g.owner_name = self.owner_name.read(cx).value().to_string();
        g.git_user = self.git_user.read(cx).value().to_string();
        g.branch_prefix = self.branch_prefix.read(cx).value().to_string();
        g.worktree_root = self.worktree_root.read(cx).value().to_string();
        g.clone_root = self.clone_root.read(cx).value().to_string();
        g.asana_tag = self.asana_tag.read(cx).value().to_string();
        g.milestone_tag = self.milestone_tag.read(cx).value().to_string();
        if let Ok(v) = self.max_active_runs.read(cx).value().trim().parse::<u32>() {
            g.max_active_runs = v;
        }
        if let Ok(v) = self.agent_max_min.read(cx).value().trim().parse::<u32>() {
            g.agent_max_min = v;
        }
        if let Ok(v) = self
            .agent_max_tool_calls
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        {
            g.agent_max_tool_calls = v;
        }
        if let Ok(v) = self.agent_max_tokens.read(cx).value().trim().parse::<u64>() {
            g.agent_max_tokens = v;
        }
        if let Ok(v) = self.stall_idle_min.read(cx).value().trim().parse::<u32>() {
            g.stall.idle_min = v;
        }
        if let Ok(v) = self.stall_tool_min.read(cx).value().trim().parse::<u32>() {
            g.stall.tool_min = v;
        }
        if let Ok(v) = self
            .stall_repeat_count
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        {
            g.stall.repeat_count = v;
        }
        if let Ok(v) = self
            .agent_fallback_threshold
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        {
            g.agent_fallback.utilization_threshold = v;
        }
        if let Ok(v) = self
            .agent_fallback_cooldown_min
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        {
            g.agent_fallback.cooldown_minutes = v;
        }
        if let Ok(v) = self
            .review_max_parallel
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        {
            g.review.max_parallel = v;
        }
        if let Ok(v) = self
            .review_max_rework_rounds
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        {
            g.review.max_rework_rounds = v;
        }
        if let Ok(v) = self.check_timeout_min.read(cx).value().trim().parse::<u32>() {
            g.check.timeout_min = v;
        }
        if let Ok(v) = self
            .check_max_parallel
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        {
            g.check.max_parallel = v;
        }
        g.release.at = self.release_at.read(cx).value().to_string();
        if let Ok(v) = self
            .release_window_min
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        {
            g.release.window_min = v;
        }
        g.release.timezone = self.release_timezone.read(cx).value().to_string();
        g.release.staging_branch = self.release_staging_branch.read(cx).value().to_string();
        g.release.main_branch = self.release_main_branch.read(cx).value().to_string();
        if let Ok(v) = self
            .deploy_timeout_min
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        {
            g.deploy.deploy_timeout_min = v;
        }
        if let Ok(v) = self.update_check_min.read(cx).value().trim().parse::<u32>() {
            g.update.check_min = v;
        }
        g.agent_instructions = self.agent_instructions.read(cx).value().to_string();
    }

    pub fn textarea_entities(&self) -> Vec<&Entity<TextareaState>> {
        vec![&self.agent_instructions]
    }

    pub fn validate_numeric_inputs(&self, cx: &App) -> Vec<String> {
        let mut errs = Vec::new();
        let check_u32 = |ent: &Entity<InputState>, label: &str, errs: &mut Vec<String>| {
            let v = ent.read(cx).value().trim().to_string();
            if v.parse::<u32>().is_err() {
                errs.push(format!("{label}: 0 이상의 정수를 입력해 주세요 (입력값: '{v}')"));
            }
        };
        let check_u64 = |ent: &Entity<InputState>, label: &str, errs: &mut Vec<String>| {
            let v = ent.read(cx).value().trim().to_string();
            if v.parse::<u64>().is_err() {
                errs.push(format!("{label}: 0 이상의 정수를 입력해 주세요 (입력값: '{v}')"));
            }
        };
        check_u32(&self.max_active_runs, "동시 실행 수", &mut errs);
        check_u32(&self.agent_max_min, "에이전트 최대 실행 (분)", &mut errs);
        check_u32(&self.agent_max_tool_calls, "에이전트 최대 툴콜 수", &mut errs);
        check_u64(&self.agent_max_tokens, "에이전트 최대 토큰 수", &mut errs);
        check_u32(&self.stall_idle_min, "정체 감지: 무활동 (분)", &mut errs);
        check_u32(&self.stall_tool_min, "정체 감지: 단일 도구 (분)", &mut errs);
        check_u32(&self.stall_repeat_count, "정체 감지: 반복 횟수", &mut errs);
        check_u32(&self.agent_fallback_threshold, "사전 회피 임계치 (%)", &mut errs);
        check_u32(&self.agent_fallback_cooldown_min, "기본 쿨다운 (분)", &mut errs);
        check_u32(&self.review_max_parallel, "동시 리뷰 PR 수", &mut errs);
        check_u32(&self.review_max_rework_rounds, "수정 왕복 한도", &mut errs);
        check_u32(&self.check_timeout_min, "검사 제한 시간 (분)", &mut errs);
        check_u32(&self.check_max_parallel, "동시 검사 PR 수", &mut errs);
        check_u32(&self.release_window_min, "배포 열차 창 (분)", &mut errs);
        check_u32(&self.deploy_timeout_min, "배포 확인 제한 시간 (분)", &mut errs);
        check_u32(&self.update_check_min, "업데이트 확인 주기 (분)", &mut errs);
        errs
    }

    pub fn global_input_entities(&self) -> Vec<&Entity<InputState>> {
        vec![
            &self.owner_name,
            &self.git_user,
            &self.branch_prefix,
            &self.worktree_root,
            &self.clone_root,
            &self.asana_tag,
            &self.milestone_tag,
            &self.max_active_runs,
            &self.agent_max_min,
            &self.agent_max_tool_calls,
            &self.agent_max_tokens,
            &self.stall_idle_min,
            &self.stall_tool_min,
            &self.stall_repeat_count,
            &self.agent_fallback_threshold,
            &self.agent_fallback_cooldown_min,
            &self.review_max_parallel,
            &self.review_max_rework_rounds,
            &self.check_timeout_min,
            &self.check_max_parallel,
            &self.release_at,
            &self.release_window_min,
            &self.release_timezone,
            &self.release_staging_branch,
            &self.release_main_branch,
            &self.deploy_timeout_min,
            &self.update_check_min,
            &self.cors_origin_add,
            &self.gh_issue_repo,
            &self.gh_issue_prefix,
            &self.login_secret,
            &self.asana_pat,
            &self.skill_name,
            &self.mcp_name,
            &self.lan_org,
            &self.mode_admins,
            &self.start_owner_name,
            &self.hide_project_filter,
        ]
    }
}

#[derive(Debug, Clone, Default)]
pub struct AgentPreviewState {
    pub slot: RequestSlot<()>,
    pub loading: bool,
    pub response: Option<AgentPreviewResponse>,
    pub error: Option<String>,
    pub selected_role: Option<String>,
}

impl AgentPreviewState {
    pub fn reset(&mut self) {
        self.slot.reset();
        self.loading = false;
        self.response = None;
        self.error = None;
        self.selected_role = None;
    }

    pub fn begin(&mut self) -> RequestToken {
        self.loading = true;
        self.error = None;
        self.slot.begin_with(())
    }

    pub fn finish(&mut self, token: RequestToken, res: Result<AgentPreviewResponse, String>) -> bool {
        if self.slot.finish(token).is_none() {
            return false;
        }
        self.loading = false;
        match res {
            Ok(data) => {
                self.response = Some(data);
                self.error = None;
            }
            Err(err) => {
                self.error = Some(err);
            }
        }
        true
    }
}

pub struct GlobalSettingsState {
    pub section: GlobalSettingsSection,
    pub config: Option<ConfigState>,
    pub loading: bool,
    pub error: Option<String>,
    pub draft: GlobalConf,
    pub inputs_synced: bool,
    pub save_flow: ConfigSaveFlow,
    pub agent_preview: AgentPreviewState,

    // Agent accounts & models
    pub accounts: Option<AgentAccounts>,
    pub accounts_loading: bool,
    pub accounts_error: Option<String>,
    pub agent_models: Option<AgentModelsState>,
    pub agent_models_loading: bool,
    pub active_login_tool: Option<String>,
    pub login_state: Option<AgentLoginState>,
    pub login_started_at: Option<std::time::Instant>,
    pub login_secret_kind: Option<String>,
    pub login_busy: bool,
    pub login_error: Option<String>,
    pub fallback_clear_busy: Option<String>,
    pub fallback_clear_error: Option<String>,
    pub fallback_clear_notice: Option<String>,

    // Skills
    pub skills_agent: String,
    pub skills_repo: Option<String>,
    pub skills_inv: Option<SkillsInventory>,
    pub skills_loading: bool,
    pub skills_error: Option<String>,
    pub skill_selected: Option<SkillEntry>,
    pub skill_detail: Option<SkillDetail>,
    pub pending_skill_content: Option<String>,
    pub skill_installing: bool,
    pub skill_busy: bool,
    pub skill_notice: Option<String>,

    // MCP
    pub mcp_tool: String,
    pub mcp_repo: String,
    pub mcp_claude_local: bool,
    pub mcp_list: Option<McpServerList>,
    pub mcp_loading: bool,
    pub mcp_error: Option<String>,
    pub mcp_editor_action: Option<String>,
    pub mcp_busy: bool,
    pub mcp_notice: Option<String>,

    // GitHub / Asana / Notion
    pub github: Option<GitHubStatus>,
    pub github_device: Option<GitHubDevice>,
    pub github_device_started_at: Option<std::time::Instant>,
    pub github_busy: bool,
    pub github_error: Option<String>,

    pub asana: Option<AsanaStatus>,
    pub asana_replacing: bool,
    pub asana_busy: bool,
    pub asana_error: Option<String>,

    pub notion_accounts: Option<NotionAccounts>,
    pub notion_loading: bool,
    pub notion_busy: bool,
    pub notion_error: Option<String>,

    // Server Update (shared with NavRoute::Update)
    pub server_update: Option<ServerUpdateInfo>,
    pub server_update_loading: bool,
    pub server_update_checking: bool,
    pub server_update_starting: bool,
    pub server_update_since: Option<u64>,
    pub server_update_job_id: Option<String>,
    pub server_update_log: Vec<String>,
    pub server_update_result: Option<String>,
    pub server_update_error: Option<String>,

    // LAN / Tunnel / Mode / Export
    pub lan_status: Option<LanStatus>,
    pub lan_org_synced: bool,
    pub lan_msg: Option<String>,
    pub lan_error: Option<String>,
    pub lan_busy: bool,
    pub tunnel: Option<TunnelStatus>,

    pub mode_info: Option<ModeInfo>,
    pub mode_preview: Option<ModePreviewResponse>,
    pub mode_since: Option<u64>,
    pub mode_log: Vec<String>,
    pub mode_result: Option<String>,
    pub mode_busy: bool,
    pub mode_error: Option<String>,

    pub export_notice: Option<String>,
    pub cors_error: Option<String>,
    pub start_name_saving: bool,
    pub start_name_error: Option<String>,

    // Server themes (GET /api/themes)
    pub themes: Option<ThemeList>,
    pub themes_loading: bool,
    pub themes_error: Option<String>,

    pub inputs: GlobalSettingsInputs,
}

impl GlobalSettingsState {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            section: GlobalSettingsSection::Agents,
            config: None,
            loading: false,
            error: None,
            draft: GlobalConf::default(),
            inputs_synced: false,
            save_flow: ConfigSaveFlow::default(),
            agent_preview: AgentPreviewState::default(),
            accounts: None,
            accounts_loading: false,
            accounts_error: None,
            agent_models: None,
            agent_models_loading: false,
            active_login_tool: None,
            login_state: None,
            login_started_at: None,
            login_secret_kind: None,
            login_busy: false,
            login_error: None,
            fallback_clear_busy: None,
            fallback_clear_error: None,
            fallback_clear_notice: None,
            skills_agent: "codex".to_string(),
            skills_repo: None,
            skills_inv: None,
            skills_loading: false,
            skills_error: None,
            skill_selected: None,
            skill_detail: None,
            pending_skill_content: None,
            skill_installing: false,
            skill_busy: false,
            skill_notice: None,
            mcp_tool: "codex".to_string(),
            mcp_repo: String::new(),
            mcp_claude_local: true,
            mcp_list: None,
            mcp_loading: false,
            mcp_error: None,
            mcp_editor_action: None,
            mcp_busy: false,
            mcp_notice: None,
            github: None,
            github_device: None,
            github_device_started_at: None,
            github_busy: false,
            github_error: None,
            asana: None,
            asana_replacing: false,
            asana_busy: false,
            asana_error: None,
            notion_accounts: None,
            notion_loading: false,
            notion_busy: false,
            notion_error: None,
            server_update: None,
            server_update_loading: false,
            server_update_checking: false,
            server_update_starting: false,
            server_update_since: None,
            server_update_job_id: None,
            server_update_log: Vec::new(),
            server_update_result: None,
            server_update_error: None,
            lan_status: None,
            lan_org_synced: false,
            lan_msg: None,
            lan_error: None,
            lan_busy: false,
            tunnel: None,
            mode_info: None,
            mode_preview: None,
            mode_since: None,
            mode_log: Vec::new(),
            mode_result: None,
            mode_busy: false,
            mode_error: None,
            export_notice: None,
            cors_error: None,
            start_name_saving: false,
            start_name_error: None,
            themes: None,
            themes_loading: false,
            themes_error: None,
            inputs: GlobalSettingsInputs::new(window, cx),
        }
    }

    pub fn reset_for_profile_switch(&mut self) {
        self.config = None;
        self.loading = false;
        self.error = None;
        self.draft = GlobalConf::default();
        self.inputs_synced = false;
        self.save_flow.reset();
        self.agent_preview.reset();
        self.accounts = None;
        self.accounts_loading = false;
        self.accounts_error = None;
        self.agent_models = None;
        self.agent_models_loading = false;
        self.active_login_tool = None;
        self.login_state = None;
        self.login_started_at = None;
        self.login_secret_kind = None;
        self.login_error = None;
        self.fallback_clear_busy = None;
        self.fallback_clear_error = None;
        self.fallback_clear_notice = None;
        self.skills_inv = None;
        self.skill_selected = None;
        self.skill_detail = None;
        self.skill_installing = false;
        self.mcp_list = None;
        self.mcp_editor_action = None;
        self.github = None;
        self.github_device = None;
        self.github_device_started_at = None;
        self.github_error = None;
        self.asana = None;
        self.asana_replacing = false;
        self.asana_error = None;
        self.notion_accounts = None;
        self.notion_error = None;
        self.server_update = None;
        self.server_update_since = None;
        self.server_update_job_id = None;
        self.server_update_log.clear();
        self.server_update_result = None;
        self.server_update_error = None;
        self.lan_status = None;
        self.lan_org_synced = false;
        self.lan_msg = None;
        self.lan_error = None;
        self.tunnel = None;
        self.mode_info = None;
        self.mode_preview = None;
        self.mode_since = None;
        self.mode_log.clear();
        self.mode_result = None;
        self.mode_error = None;
        self.export_notice = None;
        self.cors_error = None;
        self.themes = None;
        self.themes_loading = false;
        self.themes_error = None;
    }

    pub fn effective_draft(&self, cx: &App) -> GlobalConf {
        let mut d = self.draft.clone();
        if self.inputs_synced {
            self.inputs.apply_to_global(&mut d, cx);
        }
        d
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        let Some(cfg) = &self.config else {
            return false;
        };
        if self.inputs_synced && !self.inputs.validate_numeric_inputs(cx).is_empty() {
            return true;
        }
        let d = self.effective_draft(cx);
        let d_val = serde_json::to_value(&d).unwrap_or_default();
        let o_val = serde_json::to_value(&cfg.config.global).unwrap_or_default();
        diff_json_object(&d_val, &o_val)
            .as_object()
            .is_some_and(|m| !m.is_empty())
    }
}

// ---------------------------------------------------------------------------
// Reusable UI building blocks for settings views
// ---------------------------------------------------------------------------

pub fn section_card(
    title: impl Into<String>,
    desc: Option<String>,
    aside: Option<AnyElement>,
    palette: &TpPalette,
) -> gpui_kit::Div {
    let title_str = title.into();
    v_flex()
        .gap_3()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_5()
        .child(
            h_flex()
                .justify_between()
                .items_start()
                .gap_3()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_base()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(title_str),
                        )
                        .when_some(desc, |col, d| {
                            col.child(
                                div()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.text_muted)
                                    .child(d),
                            )
                        }),
                )
                .when_some(aside, |row, a| row.child(a)),
        )
}

pub fn setting_row(
    label: impl Into<String>,
    desc: Option<String>,
    control: AnyElement,
    palette: &TpPalette,
) -> gpui_kit::Div {
    setting_row_with_tip(label, desc, None, control, palette)
}

pub fn setting_row_with_tip(
    label: impl Into<String>,
    desc: Option<String>,
    tip: Option<(&'static str, &'static str)>,
    control: AnyElement,
    palette: &TpPalette,
) -> gpui_kit::Div {
    let label_str = label.into();
    h_flex()
        .w_full()
        .items_start()
        .justify_between()
        .gap_4()
        .pt_3()
        .border_t_1()
        .border_color(palette.border)
        .child(
            v_flex()
                .w(px(220.0))
                .flex_shrink_0()
                .gap_0p5()
                .child(
                    h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(label_str),
                        )
                        .when_some(tip, |row, (tip_id, tip_text)| {
                            row.child(help_tooltip_badge(tip_id, tip_text, palette))
                        }),
                )
                .when_some(desc, |col, d| {
                    col.child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child(d),
                    )
                }),
        )
        .child(div().flex_1().min_w_0().child(control))
}

#[allow(clippy::too_many_arguments)]
pub fn render_save_bar(
    id_prefix: &'static str,
    dirty: bool,
    save_flow: &ConfigSaveFlow,
    active_pending_changes: Option<&[ConfigChange]>,
    palette: &TpPalette,
    mono_family: &str,
    on_reset: impl Fn(&mut DesktopShell, &mut Window, &mut Context<DesktopShell>) + 'static,
    on_validate: impl Fn(&mut DesktopShell, &mut Window, &mut Context<DesktopShell>) + 'static,
    on_confirm_save: impl Fn(&mut DesktopShell, &mut Window, &mut Context<DesktopShell>) + 'static,
    on_cancel_confirm: impl Fn(&mut DesktopShell, &mut Window, &mut Context<DesktopShell>) + 'static,
    cx: &mut Context<DesktopShell>,
) -> Option<AnyElement> {
    let errors: &[String] = if dirty { &save_flow.errors } else { &[] };
    let notice = if !dirty || save_flow.notice_while_dirty {
        save_flow.notice.as_deref()
    } else {
        None
    };
    let changes = if dirty {
        active_pending_changes.filter(|c| !c.is_empty())
    } else {
        None
    };
    if !dirty && errors.is_empty() && notice.is_none() && changes.is_none() {
        return None;
    }
    let busy = save_flow.is_busy();
    let validating = save_flow.is_validating();
    let committing = save_flow.is_saving();
    let mono = mono_family.to_string();

    Some(
        v_flex()
            .flex_shrink_0()
            .gap_2p5()
            .border_t_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .px_6()
            .py_3p5()
            .when(!errors.is_empty(), |col| {
                col.child(
                    v_flex()
                        .gap_1()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.danger.s200)
                        .bg(palette.danger.s50)
                        .px_3()
                        .py_2()
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .font_semibold()
                                .text_color(palette.danger.s700)
                                .child("저장하지 않았어요. 아래를 고쳐 주세요."),
                        )
                        .children(errors.iter().map(|e| {
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.danger.s700)
                                .child(format!("• {e}"))
                        })),
                )
            })
            .when_some(
                if changes.is_none() { notice } else { None },
                |col, msg| {
                    col.child(
                        div()
                            .text_size(text_secondary_size())
                            .font_medium()
                            .text_color(palette.success.s700)
                            .child(msg.to_string()),
                    )
                },
            )
            .when_some(changes, |col, changes| {
                let mono = mono.clone();
                col.child(
                    v_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(format!("이 {}개 항목을 바꿀까요?", changes.len())),
                        )
                        .child(
                            v_flex()
                                .id(format!("{id_prefix}-diff-scroll"))
                                .max_h(px(260.0))
                                .overflow_y_scrollbar()
                                .gap_1p5()
                                .rounded_lg()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.grey.s50)
                                .p_3()
                                .children(changes.iter().map(|ch| {
                                    let old_val = format_config_value(&ch.old);
                                    let new_val = format_config_value(&ch.new);
                                    h_flex()
                                        .gap_2()
                                        .items_start()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .text_size(text_secondary_size())
                                                .text_color(palette.text_muted)
                                                .child(ch.scope.clone()),
                                        )
                                        .child(
                                            div()
                                                .font_family(mono.clone())
                                                .text_size(text_secondary_size())
                                                .font_semibold()
                                                .text_color(palette.text_main)
                                                .child(ch.key.clone()),
                                        )
                                        .child(
                                            div()
                                                .font_family(mono.clone())
                                                .text_size(text_secondary_size())
                                                .text_color(palette.danger.s700)
                                                .child(old_val),
                                        )
                                        .child(
                                            div()
                                                .text_size(text_secondary_size())
                                                .text_color(palette.text_muted)
                                                .child("→"),
                                        )
                                        .child(
                                            div()
                                                .font_family(mono.clone())
                                                .text_size(text_secondary_size())
                                                .text_color(palette.success.s700)
                                                .child(new_val),
                                        )
                                })),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    Button::new(format!("{id_prefix}-confirm-save"))
                                        .primary()
                                        .loading(committing)
                                        .disabled(busy)
                                        .label("저장")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            on_confirm_save(this, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new(format!("{id_prefix}-cancel-confirm"))
                                        .secondary()
                                        .disabled(busy)
                                        .label("취소")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            on_cancel_confirm(this, window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(dirty && changes.is_none(), |col| {
                col.child(
                    h_flex()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_3()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .items_center()
                                .child(pill_badge("저장되지 않은 변경", PillTone::Warning, palette, None))
                                .child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .text_color(palette.text_muted)
                                        .child("저장하면 다음 tick부터 적용돼요."),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    Button::new(format!("{id_prefix}-reset"))
                                        .secondary()
                                        .disabled(busy)
                                        .label("되돌리기")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            on_reset(this, window, cx);
                                        })),
                                )
                                .child(
                                    Button::new(format!("{id_prefix}-validate"))
                                        .primary()
                                        .loading(validating)
                                        .disabled(busy)
                                        .label("변경 확인 후 저장")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            on_validate(this, window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .into_any_element(),
    )
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else if bytes as f64 >= KB {
        format!("{:.0} KB", bytes as f64 / KB)
    } else {
        format!("{bytes} B")
    }
}

// ---------------------------------------------------------------------------
// Shared cards reused across Global Settings & Start
// ---------------------------------------------------------------------------

pub fn render_agent_accounts_card(
    shell: &DesktopShell,
    theme: &TpTheme,
    show_default_tool: bool,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let st = &shell.global_settings_state;
    let mut card = section_card(
        "활성 계정",
        Some("Claude · Codex · Antigravity CLI 연결 상태".to_string()),
        Some(
            Button::new("settings-accounts-refresh")
                .secondary()
                .icon(IconName::RefreshCw)
                .loading(st.accounts_loading)
                .label("다시 확인")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.refresh_agent_accounts(true, cx);
                }))
                .into_any_element(),
        ),
        palette,
    );

    if let Some(err) = &st.accounts_error {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(format!("계정 정보를 불러오지 못했어요: {err}")),
        );
    }

    if let Some(acc) = &st.accounts {
        let mut tool_names: Vec<&String> = acc.tools.keys().collect();
        tool_names.sort();
        for tool_name in tool_names {
            let Some(t) = acc.tools.get(tool_name) else {
                continue;
            };
            let tool = tool_name.clone();
            let display = if tool == "agy" {
                "Antigravity (agy)"
            } else {
                tool.as_str()
            };
            let (badge_label, badge_tone) = if t.logged_in {
                ("로그인됨", PillTone::Success)
            } else if t.installed {
                ("로그인 안 됨", PillTone::Warning)
            } else {
                ("설치 안 됨", PillTone::Danger)
            };
            let is_active_login = st.active_login_tool.as_deref() == Some(tool.as_str());
            let cli_ok = t.method.as_deref() == Some("cli");
            let mut status_row = h_flex()
                .gap_1p5()
                .items_center()
                .flex_wrap()
                .child(pill_badge(badge_label, badge_tone, palette, None));

            if let Some(m) = t.method.as_deref() {
                if tool == "claude" && cli_ok {
                    status_row = status_row.child(pill_badge(
                        "CLI 로그인 우선",
                        PillTone::Info,
                        palette,
                        None,
                    ));
                    if let Some(saved_kind) = t.saved.as_deref() {
                        let unused_label = if saved_kind == "api_key" {
                            "API 키 미사용"
                        } else {
                            "tp 토큰 미사용"
                        };
                        status_row = status_row.child(pill_badge(
                            unused_label,
                            PillTone::Neutral,
                            palette,
                            None,
                        ));
                    }
                } else if tool == "agy" && cli_ok {
                    status_row = status_row.child(pill_badge("OAuth", PillTone::Info, palette, None));
                } else if tool == "agy" && m == "api_key" && t.saved.is_none() {
                    status_row = status_row
                        .child(pill_badge("API 키", PillTone::Info, palette, None))
                        .child(pill_badge("GEMINI_API_KEY", PillTone::Neutral, palette, None));
                } else {
                    let m_label = match m {
                        "cli" => "CLI 로그인",
                        "oauth_token" => "OAuth",
                        "api_key" => "API 키",
                        other => other,
                    };
                    status_row = status_row.child(pill_badge(m_label, PillTone::Info, palette, None));
                }
            }
            if !t.account.is_empty() {
                status_row = status_row.child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_main)
                        .child(t.account.join(" · ")),
                );
            }

            let mut body = v_flex().gap_2().child(status_row);

            if t.installed && acc.admin {
                let can_logout = if tool == "codex" {
                    t.logged_in
                } else {
                    t.saved.is_some()
                };
                if !is_active_login {
                    let t_login = tool.clone();
                    let t_logout = tool.clone();
                    let t_tok = tool.clone();
                    let t_key = tool.clone();
                    let mut btns = h_flex().gap_2().flex_wrap();
                    if can_logout {
                        btns = btns.child(
                            Button::new(format!("agent-logout-{tool}"))
                                .secondary()
                                .disabled(st.login_busy)
                                .label("로그아웃")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.logout_agent_tool(&t_logout, cx);
                                })),
                        );
                    } else {
                        if !t.logged_in {
                            btns = btns.child(
                                Button::new(format!("agent-login-{tool}"))
                                    .primary()
                                    .disabled(st.login_busy)
                                    .label(if tool == "agy" {
                                        "Google 계정 로그인"
                                    } else {
                                        "로그인"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_agent_tool_login(&t_login, cx);
                                    })),
                            );
                        }
                        if tool == "claude" {
                            btns = btns.child(
                                Button::new(format!("agent-token-{tool}"))
                                    .secondary()
                                    .label("토큰 붙여넣기")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_agent_secret_form(&t_tok, "token", window, cx);
                                    })),
                            );
                        }
                        if tool == "claude" || tool == "agy" {
                            btns = btns.child(
                                Button::new(format!("agent-apikey-{tool}"))
                                    .secondary()
                                    .label("API 키")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_agent_secret_form(&t_key, "apikey", window, cx);
                                    })),
                            );
                        }
                    }
                    if tool == "agy" && cli_ok {
                        btns = btns.child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child("로그아웃:"),
                                )
                                .child(copy_command_chip(
                                    "agent-agy-logout-cmd",
                                    "agy /logout",
                                    theme,
                                )),
                        );
                    }
                    if tool == "agy" && t.method.as_deref() == Some("api_key") && t.saved.is_none() {
                        btns = btns.child(help_tooltip_badge(
                            "agent-agy-env-apikey-tip",
                            "실행 환경의 GEMINI_API_KEY를 사용 중이에요. 해제하려면 agy 설정에서 modelProvider를 지우세요.",
                            palette,
                        ));
                    }
                    body = body.child(btns);
                } else {
                    if let Some(ls) = &st.login_state {
                        if let Some(code) = ls.code.clone() {
                            let url = ls.url.clone().unwrap_or_default();
                            let code_copy = code.clone();
                            let t_cancel = tool.clone();
                            let total_secs = ls.expires_in.unwrap_or(900).max(1);
                            let elapsed = st
                                .login_started_at
                                .map_or(0, |started| started.elapsed().as_secs());
                            let remaining_secs = total_secs.saturating_sub(elapsed);
                            body = body.child(
                                v_flex()
                                    .gap_2()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(palette.border)
                                    .bg(palette.grey.s50)
                                    .p_3()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .font_family(theme.typography.mono_family.clone())
                                                    .text_lg()
                                                    .font_bold()
                                                    .text_color(palette.text_main)
                                                    .child(code),
                                            )
                                            .child(
                                                Button::new(format!("agent-code-copy-{tool}"))
                                                    .secondary()
                                                    .label("코드 복사")
                                                    .on_click(move |_, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                code_copy.clone(),
                                                            ),
                                                        );
                                                    }),
                                            )
                                            .when(!url.is_empty(), |row| {
                                                row.child(
                                                    Button::new(format!("agent-code-open-{tool}"))
                                                        .primary()
                                                        .icon(IconName::ExternalLink)
                                                        .label("인증 페이지 열기")
                                                        .on_click(move |_, _, cx| {
                                                            cx.open_url(&url);
                                                        }),
                                                )
                                            })
                                            .child(
                                                Button::new(format!("agent-login-cancel-{tool}"))
                                                    .secondary()
                                                    .label("취소")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.cancel_agent_tool_login(&t_cancel, cx);
                                                    })),
                                            ),
                                    )
                                    .child(code_expiry_bar(
                                        remaining_secs,
                                        total_secs,
                                        palette,
                                        &theme.typography.mono_family,
                                    )),
                            );
                        } else if let Some(url) = ls.url.clone() {
                            let t_sub = tool.clone();
                            let t_cancel = tool.clone();
                            body = body.child(
                                v_flex()
                                    .gap_2()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(palette.border)
                                    .bg(palette.grey.s50)
                                    .p_3()
                                    .child(
                                        h_flex().gap_2().items_center().child(
                                            Button::new(format!("agent-oauth-open-{tool}"))
                                                .primary()
                                                .icon(IconName::ExternalLink)
                                                .label("로그인 페이지 열기")
                                                .on_click(move |_, _, cx| {
                                                    cx.open_url(&url);
                                                }),
                                        ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .child(Input::new(&st.inputs.login_secret)),
                                            )
                                            .child(
                                                Button::new(format!("agent-code-submit-{tool}"))
                                                    .primary()
                                                    .loading(st.login_busy)
                                                    .label("확인")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.submit_agent_secret(
                                                            &t_sub, "code", cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                Button::new(format!("agent-oauth-cancel-{tool}"))
                                                    .secondary()
                                                    .label("취소")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.cancel_agent_tool_login(&t_cancel, cx);
                                                    })),
                                            ),
                                    ),
                            );
                        }
                    } else if let Some(kind) = st.login_secret_kind.clone() {
                        let t_sub = tool.clone();
                        let k_sub = kind.clone();
                        let is_claude_token = tool == "claude" && kind == "token";
                        body = body.child(
                            v_flex()
                                .gap_1p5()
                                .when(is_claude_token, |col| {
                                    col.child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(palette.text_muted)
                                                    .child("터미널 실행:"),
                                            )
                                            .child(copy_command_chip(
                                                "agent-claude-setup-token-cmd",
                                                "claude setup-token",
                                                theme,
                                            )),
                                    )
                                })
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .child(Input::new(&st.inputs.login_secret)),
                                        )
                                        .child(
                                            Button::new(format!("agent-secret-save-{tool}"))
                                                .primary()
                                                .loading(st.login_busy)
                                                .label("저장")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.submit_agent_secret(&t_sub, &k_sub, cx);
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("agent-secret-cancel-{tool}"))
                                                .secondary()
                                                .label("취소")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.global_settings_state.active_login_tool =
                                                        None;
                                                    this.global_settings_state.login_secret_kind =
                                                        None;
                                                    this.global_settings_state.login_error = None;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        );
                    }
                    if let Some(err) = &st.login_error {
                        body = body.child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.danger.s700)
                                .child(err.clone()),
                        );
                    }
                }
            }
            card = card.child(setting_row(display, t.version.clone(), body.into_any_element(), palette));
        }
    } else if st.accounts_loading {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("에이전트 계정을 확인하는 중…"),
        );
    }

    if show_default_tool && let Some(cfg) = &st.config {
        let current = st.draft.agent.clone();
        let agents = cfg.agents.clone();
        let work_pool_len = st
            .draft
            .work_agent_conf()
            .filter(|c| c.is_pool_mode())
            .map_or(0, |c| c.pool.len());
        card = card.child(setting_row_with_tip(
            "기본 도구",
            None,
            Some((
                "global-default-tool-tip",
                "역할별 설정에서 도구를 비우면 이 기본 도구를 사용해요.",
            )),
            v_flex()
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .children(agents.into_iter().map(|a| {
                            let selected = current == a;
                            let val = a.clone();
                            let btn = Button::new(format!("global-default-agent-{a}")).label(a);
                            let btn = if selected {
                                btn.primary()
                            } else {
                                btn.secondary()
                            };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                this.global_settings_state.draft.agent = val.clone();
                                cx.notify();
                            }))
                        })),
                )
                .child(agent_priority_chips(
                    "global-default",
                    work_pool_len,
                    AgentPriorityTier::Global,
                    Some("오른쪽 단계에 설정이 있으면 왼쪽 전역 설정보다 우선 적용돼요."),
                    palette,
                ))
                .into_any_element(),
            palette,
        ));
    }

    card.into_any_element()
}

pub fn render_github_connect_card(
    shell: &DesktopShell,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let st = &shell.global_settings_state;
    let connected = st.github.as_ref().is_some_and(|g| g.connected);
    let aside = if connected {
        Button::new("gh-disconnect")
            .secondary()
            .disabled(st.github_busy)
            .label("연결 해제")
            .on_click(cx.listener(|this, _, _, cx| {
                this.disconnect_github_account(cx);
            }))
            .into_any_element()
    } else {
        Button::new("gh-connect")
            .primary()
            .loading(st.github_busy)
            .label(if st.github_device.is_some() {
                "새 코드 받기"
            } else {
                "GitHub 연결"
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.start_github_device_connect(cx);
            }))
            .into_any_element()
    };

    let mut card = section_card(
        "GitHub 연결",
        Some("PR · 검사 · 머지 · git push 인증".to_string()),
        Some(aside),
        palette,
    );

    let status_row = match &st.github {
        None => div()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child("확인하는 중…")
            .into_any_element(),
        Some(gh) if gh.connected => h_flex()
            .gap_1p5()
            .items_center()
            .flex_wrap()
            .child(pill_badge("연결됨", PillTone::Success, palette, None))
            .child(pill_badge("OAuth", PillTone::Info, palette, None))
            .when_some(gh.login.clone(), |row, login| {
                row.child(
                    div()
                        .font_family(theme.typography.mono_family.clone())
                        .text_sm()
                        .text_color(palette.text_main)
                        .child(login),
                )
            })
            .when_some(gh.scopes.clone().filter(|s| !s.is_empty()), |row, scopes| {
                row.child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child(format!("scope: {}", scopes.join(", "))),
                )
            })
            .into_any_element(),
        Some(_) => h_flex()
            .gap_2()
            .items_center()
            .child(pill_badge("연결 안 됨", PillTone::Neutral, palette, None))
            .child(help_tooltip_badge(
                "gh-disconnected-tip",
                "GitHub OAuth를 연결하기 전에는 PR·검사·머지 단계가 실행되지 않아요.",
                palette,
            ))
            .into_any_element(),
    };
    card = card.child(status_row);

    if let Some(dev) = &st.github_device {
        let code_copy = dev.user_code.clone();
        let verify_url = dev.verification_uri.clone();
        let total_secs = dev.expires_in.max(1);
        let elapsed = st
            .github_device_started_at
            .map_or(0, |started| started.elapsed().as_secs());
        let remaining_secs = total_secs.saturating_sub(elapsed);
        card = card.child(
            v_flex()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_3()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .font_family(theme.typography.mono_family.clone())
                                .text_lg()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child(dev.user_code.clone()),
                        )
                        .child(
                            Button::new("gh-device-copy")
                                .secondary()
                                .label("코드 복사")
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        code_copy.clone(),
                                    ));
                                }),
                        )
                        .child(
                            Button::new("gh-device-open")
                                .primary()
                                .icon(IconName::ExternalLink)
                                .label("GitHub에서 입력")
                                .on_click(move |_, _, cx| {
                                    cx.open_url(&verify_url);
                                }),
                        ),
                )
                .child(code_expiry_bar(
                    remaining_secs,
                    total_secs,
                    palette,
                    &theme.typography.mono_family,
                )),
        );
    }

    if let Some(err) = st
        .github_error
        .clone()
        .or_else(|| st.github.as_ref().and_then(|g| g.error.clone()))
    {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err),
        );
    }

    card.into_any_element()
}

pub fn render_asana_connect_card(
    shell: &DesktopShell,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let st = &shell.global_settings_state;
    let enabled = st.asana.as_ref().and_then(|a| a.enabled).unwrap_or(true);
    let connected = st.asana.as_ref().is_some_and(|a| a.connected);

    let aside = st.asana.as_ref().map(|_| {
        h_flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(toggle_switch_disabled(
                "asana-toggle-enabled",
                enabled,
                st.asana_busy,
                if enabled { "Asana 사용" } else { "Asana 꺼짐" },
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.set_asana_enabled(!enabled, cx);
                }),
            ))
            .when(enabled && connected && !st.asana_replacing, |row| {
                row.child(
                    Button::new("asana-replace")
                        .secondary()
                        .label("교체")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.global_settings_state.asana_replacing = true;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("asana-disconnect")
                        .secondary()
                        .disabled(st.asana_busy)
                        .label("연결 해제")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.disconnect_asana_account(cx);
                        })),
                )
            })
            .into_any_element()
    });

    let mut card = section_card(
        "Asana 연결",
        None,
        aside,
        palette,
    );

    match &st.asana {
        None => {
            card = card.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("확인하는 중…"),
            );
        }
        Some(_) if !enabled => {
            card = card.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(pill_badge("사용 안 함", PillTone::Neutral, palette, None))
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child("Asana 동기화를 중지했어요."),
                    ),
            );
        }
        Some(a) if a.connected => {
            let ws_name = a.active_workspace().and_then(|gid| {
                a.workspaces
                    .as_ref()
                    .and_then(|list| list.iter().find(|w| w.gid == gid))
                    .map(|w| w.name.clone())
                    .or_else(|| Some(gid.to_string()))
            });
            card = card.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(pill_badge("연결됨", PillTone::Success, palette, None))
                    .when_some(a.name.clone(), |row, n| {
                        row.child(div().text_sm().text_color(palette.text_main).child(n))
                    })
                    .when_some(a.email.clone(), |row, em| {
                        row.child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child(em),
                        )
                    })
                    .when_some(ws_name, |row, w| {
                        row.child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child(format!("워크스페이스: {w}")),
                        )
                    }),
            );
            if let Some(workspaces) = &a.workspaces
                && workspaces.len() > 1
            {
                let cur_ws = a.workspace.clone().unwrap_or_default();
                card = card.child(setting_row(
                    "워크스페이스",
                    Some("Asana 티켓을 동기화할 워크스페이스를 선택하세요.".to_string()),
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .children(workspaces.iter().map(|w| {
                            let selected = cur_ws == w.gid;
                            let gid = w.gid.clone();
                            let btn = Button::new(format!("asana-ws-{}", w.gid))
                                .label(w.name.clone());
                            let btn = if selected { btn.primary() } else { btn.secondary() };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                this.select_asana_workspace(&gid, cx);
                            }))
                        }))
                        .into_any_element(),
                    palette,
                ));
            }
        }
        Some(_) => {
            card = card.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(pill_badge("연결 안 됨", PillTone::Neutral, palette, None))
                    .child(pill_badge("PAT 필요", PillTone::Warning, palette, None)),
            );
        }
    }

    if enabled && (!connected || st.asana_replacing) && st.asana.is_some() {
        card = card.child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(div().flex_1().min_w(px(180.0)).child(Input::new(&st.inputs.asana_pat)))
                .child(
                    Button::new("asana-pat-save")
                        .primary()
                        .loading(st.asana_busy)
                        .label("저장")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.save_asana_pat(cx);
                        })),
                )
                .when(st.asana_replacing, |row| {
                    row.child(
                        Button::new("asana-pat-cancel")
                            .secondary()
                            .label("취소")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.global_settings_state.asana_replacing = false;
                                cx.notify();
                            })),
                    )
                })
                .child(
                    Button::new("asana-pat-help")
                        .ghost()
                        .small()
                        .icon(IconName::ExternalLink)
                        .label("PAT 발급")
                        .on_click(|_, _, cx| {
                            cx.open_url("https://app.asana.com/0/my-apps");
                        }),
                ),
        );
    }

    if let Some(err) = st
        .asana_error
        .clone()
        .or_else(|| st.asana.as_ref().and_then(|a| a.error.clone()))
    {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err),
        );
    }

    card.into_any_element()
}

pub fn render_skills_panel(
    shell: &DesktopShell,
    repo: Option<&str>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let st = &shell.global_settings_state;
    let repo_owned = repo.map(ToOwned::to_owned);
    let r_refresh = repo_owned.clone();

    let mut card = section_card(
        "스킬",
        Some(if let Some(r) = repo {
            format!("{r} 레포의 에이전트 스킬을 조회·설치·토글해요.")
        } else {
            "전역 에이전트 스킬(SKILL.md)을 조회·설치·활성/비활성화해요.".to_string()
        }),
        Some(
            h_flex()
                .gap_2()
                .child(
                    Button::new("skills-refresh")
                        .secondary()
                        .icon(IconName::RefreshCw)
                        .loading(st.skills_loading)
                        .label("새로고침")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let agent = this.global_settings_state.skills_agent.clone();
                            this.load_skills(&agent, r_refresh.as_deref(), cx);
                        })),
                )
                .child(
                    Button::new("skills-install-toggle")
                        .primary()
                        .icon(IconName::Plus)
                        .label("스킬 설치")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.global_settings_state.skill_installing =
                                !this.global_settings_state.skill_installing;
                            this.global_settings_state.skill_selected = None;
                            this.global_settings_state.skill_detail = None;
                            this.global_settings_state
                                .inputs
                                .skill_name
                                .update(cx, |s, cx| s.set_value("", window, cx));
                            this.global_settings_state
                                .inputs
                                .skill_content
                                .update(cx, |s, cx| s.set_value("", window, cx));
                            cx.notify();
                        })),
                )
                .into_any_element(),
        ),
        palette,
    );

    card = card.child(
        h_flex().gap_2().flex_wrap().children(SKILL_AGENTS.iter().map(
            |(agent_id, label)| {
                let selected = st.skills_agent == *agent_id;
                let aid = (*agent_id).to_string();
                let r_pick = repo_owned.clone();
                let btn = Button::new(format!("skills-agent-{agent_id}"))
                    .label(*label);
                let btn = if selected { btn.primary() } else { btn.secondary() };
                btn.on_click(cx.listener(move |this, _, _, cx| {
                    this.global_settings_state.skills_agent = aid.clone();
                    this.global_settings_state.skill_selected = None;
                    this.global_settings_state.skill_detail = None;
                    this.load_skills(&aid, r_pick.as_deref(), cx);
                }))
            },
        )),
    );

    if let Some(err) = &st.skills_error {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err.clone()),
        );
    }
    if let Some(msg) = &st.skill_notice {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.success.s700)
                .child(msg.clone()),
        );
    }

    if st.skill_installing {
        let loc_id = st
            .skills_inv
            .as_ref()
            .and_then(|inv| inv.locations.first())
            .map(|l| l.id.clone())
            .unwrap_or_else(|| "user".to_string());
        let r_inst = repo_owned.clone();
        card = card.child(
            v_flex()
                .gap_2p5()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_4()
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .text_color(palette.text_main)
                        .child("새 스킬 설치 (SKILL.md)"),
                )
                .child(Input::new(&st.inputs.skill_name))
                .child(Textarea::new(&st.inputs.skill_content).h(px(140.0)))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("skills-install-submit")
                                .primary()
                                .loading(st.skill_busy)
                                .label("설치")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.install_skill_from_form(&loc_id, r_inst.as_deref(), cx);
                                })),
                        )
                        .child(
                            Button::new("skills-install-cancel")
                                .secondary()
                                .label("취소")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.global_settings_state.skill_installing = false;
                                    cx.notify();
                                })),
                        ),
                ),
        );
    }

    if let Some(inv) = &st.skills_inv {
        if inv.skills.is_empty() {
            card = card.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("등록된 스킬이 없어요."),
            );
        } else {
            card = card.child(v_flex().gap_1p5().children(inv.skills.iter().enumerate().map(
                |(idx, sk)| {
                    let sk_open = sk.clone();
                    let r_open = repo_owned.clone();
                    let is_sel = st.skill_selected.as_ref() == Some(sk);
                    h_flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(if is_sel {
                            palette.primary
                        } else {
                            palette.border
                        })
                        .bg(palette.grey.s50)
                        .px_3()
                        .py_2()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .font_family(theme.typography.mono_family.clone())
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(sk.name.clone()),
                                )
                                .child(pill_badge(
                                    if sk.enabled { "활성" } else { "비활성" },
                                    if sk.enabled {
                                        PillTone::Success
                                    } else {
                                        PillTone::Neutral
                                    },
                                    palette,
                                    None,
                                ))
                                .child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .text_color(palette.text_muted)
                                        .child(sk.location.clone()),
                                ),
                        )
                        .child(
                            Button::new(format!("skill-open-{idx}"))
                                .secondary()
                                .label("열기")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_skill_detail(
                                        sk_open.clone(),
                                        r_open.as_deref(),
                                        cx,
                                    );
                                })),
                        )
                },
            )));
        }
    }

    if let (Some(sk), Some(detail)) = (&st.skill_selected, &st.skill_detail) {
        let sk_toggle = sk.clone();
        let sk_del = sk.clone();
        let sk_save = sk.clone();
        let rev_meta = detail.revision.clone();
        let rev_content = detail.content_revision.clone();
        let r1 = repo_owned.clone();
        let r2 = repo_owned.clone();
        let r3 = repo_owned.clone();
        card = card.child(
            v_flex()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_4()
                .child(
                    h_flex()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .font_family(theme.typography.mono_family.clone())
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(detail.path.clone()),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(toggle_switch_disabled(
                                    "skill-detail-toggle",
                                    sk.enabled,
                                    st.skill_busy || rev_meta.is_none(),
                                    if sk.enabled { "활성" } else { "비활성" },
                                    palette,
                                    cx.listener(move |this, _, _, cx| {
                                        this.mutate_selected_skill(
                                            &sk_toggle,
                                            r1.as_deref(),
                                            "toggle",
                                            rev_meta.clone(),
                                            None,
                                            cx,
                                        );
                                    }),
                                ))
                                .child(
                                    Button::new("skill-detail-delete")
                                        .secondary()
                                        .disabled(st.skill_busy || detail.revision.is_none())
                                        .label("삭제")
                                        .on_click(cx.listener({
                                            let rev_del = detail.revision.clone();
                                            move |this, _, _, cx| {
                                                this.mutate_selected_skill(
                                                    &sk_del,
                                                    r2.as_deref(),
                                                    "delete",
                                                    rev_del.clone(),
                                                    None,
                                                    cx,
                                                );
                                            }
                                        })),
                                ),
                        ),
                )
                .child(Textarea::new(&st.inputs.skill_content).h(px(160.0)))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("skill-detail-save")
                                .primary()
                                .loading(st.skill_busy)
                                .label("내용 저장")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let content = this
                                        .global_settings_state
                                        .inputs
                                        .skill_content
                                        .read(cx)
                                        .value()
                                        .to_string();
                                    this.mutate_selected_skill(
                                        &sk_save,
                                        r3.as_deref(),
                                        "save",
                                        Some(rev_content.clone()),
                                        Some(content),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("skill-detail-close")
                                .secondary()
                                .label("닫기")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.global_settings_state.skill_selected = None;
                                    this.global_settings_state.skill_detail = None;
                                    cx.notify();
                                })),
                        ),
                ),
        );
    }

    card.into_any_element()
}

// ---------------------------------------------------------------------------
// Desktop App Update Card (embedded in Global Settings -> 고급)
// ---------------------------------------------------------------------------

pub fn render_app_update_card(
    shell: &DesktopShell,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = theme.palette;
    let state = &shell.update_state;
    let is_busy = state.phase.is_busy();
    let current_ver_label = display_app_version();

    let (status_label, status_tone) = match state.phase {
        AppUpdatePhase::Checking => ("업데이트 확인 중…".to_string(), PillTone::Info),
        AppUpdatePhase::Downloading => ("다운로드 중…".to_string(), PillTone::Info),
        AppUpdatePhase::Installing => ("무결성 검증 및 설치 준비 중…".to_string(), PillTone::Info),
        AppUpdatePhase::Restarting => ("앱 재실행 중…".to_string(), PillTone::Info),
        AppUpdatePhase::Idle => {
            if state.update_available {
                let tag = state
                    .latest
                    .as_ref()
                    .map(|r| r.tag_name.as_str())
                    .unwrap_or("새 버전");
                (format!("새 버전 {tag}"), PillTone::Primary)
            } else if state.latest.is_some() {
                ("최신 버전".to_string(), PillTone::Success)
            } else if state.last_checked_at.is_some() {
                ("지원 에셋 없음".to_string(), PillTone::Neutral)
            } else {
                ("미확인".to_string(), PillTone::Neutral)
            }
        }
    };

    let latest_ver_text = match &state.latest {
        Some(rel) => rel.tag_name.clone(),
        None if state.phase == AppUpdatePhase::Checking => "확인 중…".to_string(),
        None if state.last_checked_at.is_some() => "해당 플랫폼 릴리즈 없음".to_string(),
        None => "확인 전".to_string(),
    };
    let latest_sub_text = match &state.latest {
        Some(rel) => {
            let published = rel
                .published_at
                .as_deref()
                .map(format_relative_time)
                .filter(|s| !s.is_empty());
            match published {
                Some(ts) => format!("{} · {}", rel.asset.name, ts),
                None => rel.asset.name.clone(),
            }
        }
        None => state
            .last_checked_at
            .as_deref()
            .map(|ts| format!("마지막 확인: {}", format_relative_time(ts)))
            .unwrap_or_else(|| "GitHub Releases에서 최신 데스크톱 빌드를 확인합니다.".to_string()),
    };

    let notes_summary = state
        .latest
        .as_ref()
        .map(|rel| summarize_release_notes(&rel.notes, 8, 600))
        .filter(|s| !s.is_empty());
    let release_url = state
        .latest
        .as_ref()
        .map(|rel| rel.html_url.clone())
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| RELEASES_FALLBACK_URL.to_string());

    let progress_section = if matches!(
        state.phase,
        AppUpdatePhase::Downloading | AppUpdatePhase::Installing | AppUpdatePhase::Restarting
    ) {
        let (label, fraction) = match state.phase {
            AppUpdatePhase::Downloading => {
                if let Some(p) = state.progress {
                    let frac = p.fraction().unwrap_or(0.0);
                    let desc = match (p.percent(), p.total_bytes) {
                        (Some(pct), Some(total)) => format!(
                            "다운로드 중… {pct}% ({} / {})",
                            format_bytes(p.downloaded_bytes),
                            format_bytes(total)
                        ),
                        _ => format!("다운로드 중… {}", format_bytes(p.downloaded_bytes)),
                    };
                    (desc, frac)
                } else {
                    ("다운로드 준비 중…".to_string(), 0.0)
                }
            }
            AppUpdatePhase::Installing => ("SHA-256 무결성 검증 및 교체 준비 중…".to_string(), 1.0),
            AppUpdatePhase::Restarting => ("앱을 다시 실행하고 있어요…".to_string(), 1.0),
            _ => (String::new(), 0.0),
        };
        Some(
            v_flex()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.info.s200)
                .bg(palette.info.s50)
                .px_3p5()
                .py_3()
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .font_medium()
                        .text_color(palette.info.s900)
                        .child(label),
                )
                .child(
                    div()
                        .w_full()
                        .h(rems(0.5))
                        .rounded_full()
                        .bg(palette.info.s200)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction.clamp(0.0, 1.0)))
                                .rounded_full()
                                .bg(palette.primary),
                        ),
                ),
        )
    } else {
        None
    };

    let can_install = state.update_available
        && state.latest.is_some()
        && state.platform != DesktopPlatform::Unsupported
        && !is_busy;

    v_flex()
        .gap_4()
        .rounded_xl()
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_5()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_base()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("데스크톱 앱 업데이트"),
                        )
                        .child(pill_badge(status_label, status_tone, &palette, None)),
                )
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child(state.platform.label()),
                ),
        )
        .child(
            h_flex()
                .gap_3()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.grey.s50)
                        .px_3()
                        .py_2p5()
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child("현재 앱 버전"),
                        )
                        .child(
                            div()
                                .font_family(theme.typography.mono_family.clone())
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(current_ver_label),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.grey.s50)
                        .px_3()
                        .py_2p5()
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child("최신 버전"),
                        )
                        .child(
                            div()
                                .font_family(theme.typography.mono_family.clone())
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(latest_ver_text),
                        )
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .truncate()
                                .child(latest_sub_text),
                        ),
                ),
        )
        .when_some(notes_summary, |card, summary| {
            let url = release_url.clone();
            card.child(
                v_flex()
                    .gap_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.grey.s50)
                    .p_3()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(text_secondary_size())
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child("릴리즈 노트 요약"),
                            )
                            .child(
                                Button::new("settings-update-open-notes")
                                    .ghost()
                                    .small()
                                    .icon(IconName::ExternalLink)
                                    .label("전체 보기")
                                    .on_click(move |_, _, cx| {
                                        cx.open_url(&url);
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child(summary),
                    ),
            )
        })
        .when_some(progress_section, |card, prog| card.child(prog))
        .when_some(state.error.clone(), |card, err| {
            let fallback_url = release_url.clone();
            card.child(
                v_flex()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .px_3()
                    .py_2p5()
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.danger.s900)
                            .child(err),
                    )
                    .child(
                        h_flex().child(
                            Button::new("settings-update-manual-download")
                                .secondary()
                                .icon(IconName::ExternalLink)
                                .label("GitHub Releases 열기")
                                .on_click(move |_, _, cx| {
                                    cx.open_url(&fallback_url);
                                }),
                        ),
                    ),
            )
        })
        .child(
            h_flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Button::new("settings-check-update")
                        .secondary()
                        .disabled(is_busy)
                        .icon(IconName::RefreshCw)
                        .label(if state.phase == AppUpdatePhase::Checking {
                            "확인 중…"
                        } else {
                            "업데이트 확인"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.check_for_app_update(cx);
                        })),
                )
                .when(state.update_available, |row| {
                    row.child(
                        Button::new("settings-install-update")
                            .primary()
                            .disabled(!can_install)
                            .label(match state.phase {
                                AppUpdatePhase::Downloading => "다운로드 중…",
                                AppUpdatePhase::Installing => "검증 및 적용 중…",
                                AppUpdatePhase::Restarting => "재실행 중…",
                                _ => "다운로드 및 업데이트",
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.start_app_update_download(cx);
                            })),
                    )
                }),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Global Settings View
// ---------------------------------------------------------------------------

fn fallback_provider_label(provider: &str) -> &str {
    if provider == "agy" {
        "Antigravity (agy)"
    } else {
        provider
    }
}

fn render_agent_fallback_card(
    shell: &DesktopShell,
    cfg: &ConfigState,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let st = &shell.global_settings_state;
    let fb = &st.draft.agent_fallback;
    let enabled = fb.enabled;
    let order: Vec<String> = if fb.order.is_empty() {
        DEFAULT_AGENT_FALLBACK_ORDER
            .iter()
            .map(|s| (*s).to_string())
            .collect()
    } else {
        fb.order.clone()
    };
    let order_len = order.len();

    let mut active_cooldowns: Vec<_> = cfg
        .agent_fallback
        .as_ref()
        .map(|s| s.cooldowns.values().cloned().collect())
        .unwrap_or_default();
    active_cooldowns.sort_by(|a, b| a.provider.cmp(&b.provider));

    let mut card = section_card(
        "한도 도달 시 다른 제공사로 자동 폴백",
        None,
        None,
        palette,
    );

    card = card.child(setting_row_with_tip(
        "자동 폴백 활성화",
        None,
        Some((
            "fallback-enabled-tip",
            "주 제공사가 쿨다운 중이거나 사용량이 임계치에 도달하면 아래 우선순위의 다음 제공사로 자동 전환해요.",
        )),
        toggle_switch(
            "global-agent-fallback-toggle",
            enabled,
            if enabled { "켜짐" } else { "꺼짐" },
            palette,
            cx.listener(move |this, _, _, cx| {
                this.global_settings_state.draft.agent_fallback.enabled = !enabled;
                cx.notify();
            }),
        ),
        palette,
    ));

    let order_list = v_flex().gap_2().children(order.into_iter().enumerate().map(
        |(idx, provider)| {
            let (badge_label, badge_tone) = match &st.accounts {
                None => ("확인 중…", PillTone::Neutral),
                Some(accs) => match accs.tools.get(&provider) {
                    Some(acc) if acc.logged_in => ("로그인됨", PillTone::Success),
                    Some(acc) if acc.installed => ("로그인 안 됨", PillTone::Warning),
                    _ => ("설치 안 됨", PillTone::Danger),
                },
            };
            let label = fallback_provider_label(&provider).to_string();
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .px_3()
                .py_2()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .font_semibold()
                                .text_color(palette.text_muted)
                                .child(format!("{}.", idx + 1)),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(label),
                        )
                        .child(pill_badge(badge_label, badge_tone, palette, None)),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new(format!("fallback-order-up-{provider}"))
                                .secondary()
                                .small()
                                .label("↑")
                                .disabled(idx == 0)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let ord = &mut this.global_settings_state.draft.agent_fallback.order;
                                    if ord.is_empty() {
                                        *ord = DEFAULT_AGENT_FALLBACK_ORDER
                                            .iter()
                                            .map(|s| (*s).to_string())
                                            .collect();
                                    }
                                    if move_fallback_provider(ord, idx, -1) {
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::new(format!("fallback-order-down-{provider}"))
                                .secondary()
                                .small()
                                .label("↓")
                                .disabled(idx + 1 >= order_len)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let ord = &mut this.global_settings_state.draft.agent_fallback.order;
                                    if ord.is_empty() {
                                        *ord = DEFAULT_AGENT_FALLBACK_ORDER
                                            .iter()
                                            .map(|s| (*s).to_string())
                                            .collect();
                                    }
                                    if move_fallback_provider(ord, idx, 1) {
                                        cx.notify();
                                    }
                                })),
                        ),
                )
        },
    ));

    card = card.child(setting_row_with_tip(
        "폴백 우선순위 순서",
        None,
        Some((
            "fallback-order-tip",
            "위에서 아래 순서대로 로그인된 제공사를 선택해요.",
        )),
        order_list.into_any_element(),
        palette,
    ));

    card = card.child(setting_row_with_tip(
        "사전 회피 임계치",
        None,
        Some((
            "fallback-threshold-tip",
            "캐시된 5시간·7일 사용량이 이 값 이상이면 실행 전 미리 다음 제공사로 전환해요.",
        )),
        unit_input_row(
            Input::new(&st.inputs.agent_fallback_threshold).into_any_element(),
            100.0,
            "%",
            Some("50–100 · 기본 98"),
            palette,
        ),
        palette,
    ));

    card = card.child(setting_row_with_tip(
        "기본 쿨다운",
        None,
        Some((
            "fallback-cooldown-tip",
            "한도 초과 시 리셋 시각을 알 수 없을 때 이 시간 동안 해당 제공사를 건너뛰어요.",
        )),
        unit_input_row(
            Input::new(&st.inputs.agent_fallback_cooldown_min).into_any_element(),
            100.0,
            "분",
            Some("5–720 · 기본 30"),
            palette,
        ),
        palette,
    ));

    let clear_busy = st.fallback_clear_busy.as_deref();
    let any_clear_busy = clear_busy.is_some();
    let mut cooldown_box = v_flex().gap_2();
    if active_cooldowns.is_empty() {
        cooldown_box = cooldown_box.child(
            div()
                .text_sm()
                .text_color(palette.text_muted)
                .child("현재 쿨다운 중인 제공사가 없어요."),
        );
    } else {
        for cd in active_cooldowns {
            let provider_key = cd.provider.clone();
            let is_this_busy = clear_busy == Some(provider_key.as_str());
            let label = fallback_provider_label(&cd.provider).to_string();
            let until_val = serde_json::Value::String(cd.until.clone());
            let until_fmt = format_timestamp_value(Some(&until_val));
            cooldown_box = cooldown_box.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.warning.s200)
                    .bg(palette.warning.s50)
                    .px_3()
                    .py_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(palette.text_main)
                                            .child(label),
                                    )
                                    .child(pill_badge("쿨다운 중", PillTone::Warning, palette, None)),
                            )
                            .child(
                                div()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.text_muted)
                                    .child(format!(
                                        "해제 예정: {} · 사유: {}",
                                        until_fmt, cd.reason
                                    )),
                            ),
                    )
                    .child(
                        Button::new(format!("fallback-clear-{provider_key}"))
                            .secondary()
                            .small()
                            .label("해제")
                            .loading(is_this_busy)
                            .disabled(any_clear_busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.clear_agent_fallback_cooldown(Some(provider_key.clone()), cx);
                            })),
                    ),
            );
        }
        cooldown_box = cooldown_box.child(
            h_flex().justify_end().child(
                Button::new("fallback-clear-all")
                    .secondary()
                    .small()
                    .label("전체 해제")
                    .loading(clear_busy == Some("__all__"))
                    .disabled(any_clear_busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.clear_agent_fallback_cooldown(None, cx);
                    })),
            ),
        );
    }

    if let Some(err) = &st.fallback_clear_error {
        cooldown_box = cooldown_box.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.danger.s200)
                .bg(palette.danger.s50)
                .px_3()
                .py_2()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err.clone()),
        );
    }
    if let Some(notice) = &st.fallback_clear_notice {
        cooldown_box = cooldown_box.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.success.s700)
                .child(notice.clone()),
        );
    }

    card = card.child(setting_row_with_tip(
        "활성 쿨다운 상태",
        None,
        Some((
            "fallback-active-cooldown-tip",
            "한도 도달로 건너뛰고 있는 제공사와 해제 예정 시각이에요. 필요하면 수동으로 바로 해제할 수 있어요.",
        )),
        cooldown_box.into_any_element(),
        palette,
    ));

    card.into_any_element()
}

fn switch_role_agent_mode(conf: &mut AgentConf, mode: &str, default_agent: &str) {
    if mode == AGENT_MODE_POOL {
        conf.mode = Some(AGENT_MODE_POOL.to_string());
        if conf.pool.is_empty() {
            let tool = conf
                .tool
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| default_agent.trim());
            if !tool.is_empty() {
                conf.pool.push(AgentPoolEntry {
                    tool: tool.to_string(),
                    model: conf
                        .model
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    effort: conf
                        .effort
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    ultracode: (tool == "claude").then_some(conf.ultracode).flatten().filter(|&v| v),
                });
            }
        }
    } else if conf.pool.is_empty() {
        conf.mode = None;
    } else {
        conf.mode = Some(AGENT_MODE_SINGLE.to_string());
    }
}

fn append_default_pool_entry(
    conf: &mut AgentConf,
    allowed_agents: &[String],
    default_agent: &str,
) {
    let used_tools: std::collections::HashSet<&str> =
        conf.pool.iter().map(|e| e.tool.trim()).collect();
    let tool = allowed_agents
        .iter()
        .map(String::as_str)
        .find(|t| !used_tools.contains(t))
        .or_else(|| {
            let d = default_agent.trim();
            (!d.is_empty()).then_some(d)
        })
        .or_else(|| allowed_agents.first().map(String::as_str))
        .unwrap_or("")
        .to_string();
    conf.pool.push(AgentPoolEntry {
        tool,
        model: None,
        effort: None,
        ultracode: None,
    });
}

fn set_pool_entry_tool(entry: &mut AgentPoolEntry, tool: String) {
    entry.tool = tool;
    entry.model = None;
    entry.effort = None;
    entry.ultracode = None;
}

fn set_pool_entry_model(entry: &mut AgentPoolEntry, model: Option<String>, valid_efforts: &[String]) {
    entry.model = model;
    if let Some(cur_ef) = entry.effort.as_deref()
        && !valid_efforts.is_empty()
        && !valid_efforts.iter().any(|v| v == cur_ef)
    {
        entry.effort = None;
    }
}

fn toggle_pool_entry_ultracode(entry: &mut AgentPoolEntry) {
    if entry.tool.trim() != "claude" {
        entry.ultracode = None;
        return;
    }
    entry.ultracode = if entry.ultracode.unwrap_or(false) {
        None
    } else {
        Some(true)
    };
}

fn remove_pool_entry(conf: &mut AgentConf, idx: usize) {
    if idx < conf.pool.len() {
        conf.pool.remove(idx);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_role_agent_pool_editor(
    role: &'static str,
    role_conf: &AgentConf,
    default_agent: &str,
    st_agent_models: Option<&AgentModelsState>,
    cfg: &ConfigState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> gpui_kit::Div {
    let dup_indices: std::collections::HashSet<usize> =
        role_conf.duplicate_pool_indices().into_iter().collect();
    let pool_len = role_conf.pool.len();
    let allowed_agents = cfg.agents.clone();
    let def_agent = default_agent.to_string();

    let mut box_el = v_flex()
        .gap_3()
        .pt_3()
        .border_t_1()
        .border_color(palette.border)
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(format!("모델 풀 항목 ({pool_len}개)")),
                        )
                        .child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child("가중치 없는 균등 랜덤"),
                        ),
                )
                .child(
                    Button::new(format!("role-{role}-pool-add"))
                        .secondary()
                        .small()
                        .icon(IconName::Plus)
                        .label("모델 추가")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let entry = this
                                .global_settings_state
                                .draft
                                .agents
                                .entry(role.to_string())
                                .or_default();
                            entry.mode = Some(AGENT_MODE_POOL.to_string());
                            append_default_pool_entry(entry, &allowed_agents, &def_agent);
                            cx.notify();
                        })),
                ),
        );

    if role_conf.pool.is_empty() {
        box_el = box_el.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.danger.s200)
                .bg(palette.danger.s50)
                .px_3()
                .py_2p5()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child("랜덤 풀에는 최소 1개 이상의 모델을 추가해야 저장할 수 있어요."),
        );
    } else if !dup_indices.is_empty() {
        box_el = box_el.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.warning.s200)
                .bg(palette.warning.s50)
                .px_3()
                .py_2()
                .text_size(text_secondary_size())
                .text_color(palette.warning.s800)
                .child(
                    "중복된 (도구, 모델, 노력도, ultracode) 조합이 있어요. 중복 항목을 수정하거나 삭제해 주세요.",
                ),
        );
    }

    for (idx, item) in role_conf.pool.iter().enumerate() {
        let is_dup = dup_indices.contains(&idx);
        let item_tool = item.tool.trim().to_string();
        let is_claude = item_tool == "claude";
        let item_model = item.model.clone().unwrap_or_default();
        let item_effort = item.effort.clone().unwrap_or_default();
        let item_ultra = is_claude && item.ultracode.unwrap_or(false);
        let models = st_agent_models
            .and_then(|m| m.agent_models.get(&item_tool))
            .cloned()
            .unwrap_or_default();
        let efforts = st_agent_models
            .map(|m| m.efforts_for(&item_tool, item.model.as_deref(), &cfg.agent_efforts))
            .unwrap_or_else(|| cfg.agent_efforts.get(&item_tool).cloned().unwrap_or_default());
        let model_in_catalog = item_model.is_empty() || models.iter().any(|m| m.id == item_model);
        let effort_in_catalog = item_effort.is_empty() || efforts.contains(&item_effort);

        let mut item_card = v_flex()
            .gap_2p5()
            .rounded_lg()
            .border_1()
            .border_color(if is_dup {
                palette.warning.s300
            } else {
                palette.border
            })
            .bg(if is_dup {
                palette.warning.s50
            } else {
                palette.grey.s50
            })
            .p_3()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(pill_badge(
                                format!("#{}", idx + 1),
                                PillTone::Neutral,
                                palette,
                                None,
                            ))
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(palette.text_main)
                                    .child(item.summary_label()),
                            )
                            .when(is_dup, |row| {
                                row.child(pill_badge("중복", PillTone::Warning, palette, None))
                            }),
                    )
                    .child(
                        Button::new(format!("role-{role}-pool-rm-{idx}"))
                            .secondary()
                            .small()
                            .icon(IconName::Delete)
                            .label("삭제")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(entry) =
                                    this.global_settings_state.draft.agents.get_mut(role)
                                {
                                    remove_pool_entry(entry, idx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            // Tool row
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .w(px(72.0))
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child("도구"),
                    )
                    .children(cfg.agents.iter().map(|a| {
                        let selected = item_tool == *a;
                        let tool_val = a.clone();
                        let btn = Button::new(format!("role-{role}-pool-{idx}-tool-{a}"))
                            .small()
                            .label(a.clone());
                        let btn = if selected {
                            btn.primary()
                        } else {
                            btn.secondary()
                        };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(conf) =
                                this.global_settings_state.draft.agents.get_mut(role)
                                && let Some(p) = conf.pool.get_mut(idx)
                            {
                                set_pool_entry_tool(p, tool_val.clone());
                            }
                            cx.notify();
                        }))
                    })),
            );

        // Model row
        if !models.is_empty() || !item_model.is_empty() {
            let default_efforts = cfg
                .agent_efforts
                .get(&item_tool)
                .cloned()
                .unwrap_or_default();
            let mut model_row = h_flex()
                .gap_2()
                .items_start()
                .child(
                    div()
                        .w(px(72.0))
                        .pt_1()
                        .flex_shrink_0()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child("모델"),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .gap_1p5()
                        .flex_wrap()
                        .child({
                            let btn = Button::new(format!("role-{role}-pool-{idx}-model-def"))
                                .small()
                                .label("기본값");
                            let btn = if item_model.is_empty() {
                                btn.primary()
                            } else {
                                btn.secondary()
                            };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(conf) =
                                    this.global_settings_state.draft.agents.get_mut(role)
                                    && let Some(p) = conf.pool.get_mut(idx)
                                {
                                    set_pool_entry_model(p, None, &default_efforts);
                                }
                                cx.notify();
                            }))
                        })
                        .children(models.iter().enumerate().map(|(mi, m)| {
                            let selected = item_model == m.id;
                            let mid = m.id.clone();
                            let valid_efforts = if m.efforts.is_empty() {
                                cfg.agent_efforts
                                    .get(&item_tool)
                                    .cloned()
                                    .unwrap_or_default()
                            } else {
                                m.efforts.clone()
                            };
                            let btn = Button::new(format!("role-{role}-pool-{idx}-model-{mi}"))
                                .small()
                                .label(m.name.clone());
                            let btn = if selected {
                                btn.primary()
                            } else {
                                btn.secondary()
                            };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(conf) =
                                    this.global_settings_state.draft.agents.get_mut(role)
                                    && let Some(p) = conf.pool.get_mut(idx)
                                {
                                    set_pool_entry_model(p, Some(mid.clone()), &valid_efforts);
                                }
                                cx.notify();
                            }))
                        })),
                );
            if !model_in_catalog {
                model_row = model_row.child(pill_badge(
                    format!("현재값: {item_model}"),
                    PillTone::Info,
                    palette,
                    None,
                ));
            }
            item_card = item_card.child(model_row);
        }

        // Effort row
        if !efforts.is_empty() || !item_effort.is_empty() {
            let mut effort_row = h_flex()
                .gap_2()
                .items_start()
                .child(
                    div()
                        .w(px(72.0))
                        .pt_1()
                        .flex_shrink_0()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child("노력도"),
                )
                .child(
                    h_flex()
                        .flex_1()
                        .gap_1p5()
                        .flex_wrap()
                        .child({
                            let btn = Button::new(format!("role-{role}-pool-{idx}-effort-def"))
                                .small()
                                .label("기본값");
                            let btn = if item_effort.is_empty() {
                                btn.primary()
                            } else {
                                btn.secondary()
                            };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(conf) =
                                    this.global_settings_state.draft.agents.get_mut(role)
                                    && let Some(p) = conf.pool.get_mut(idx)
                                {
                                    p.effort = None;
                                }
                                cx.notify();
                            }))
                        })
                        .children(efforts.iter().map(|ef| {
                            let selected = item_effort == *ef;
                            let ef_val = ef.clone();
                            let btn = Button::new(format!("role-{role}-pool-{idx}-effort-{ef}"))
                                .small()
                                .label(ef.clone());
                            let btn = if selected {
                                btn.primary()
                            } else {
                                btn.secondary()
                            };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(conf) =
                                    this.global_settings_state.draft.agents.get_mut(role)
                                    && let Some(p) = conf.pool.get_mut(idx)
                                {
                                    p.effort = Some(ef_val.clone());
                                }
                                cx.notify();
                            }))
                        })),
                );
            if !effort_in_catalog {
                effort_row = effort_row.child(pill_badge(
                    format!("현재값: {item_effort}"),
                    PillTone::Info,
                    palette,
                    None,
                ));
            }
            item_card = item_card.child(effort_row);
        }

        // Claude-only ultracode toggle
        if is_claude {
            item_card = item_card.child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(px(72.0))
                            .flex_shrink_0()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child("ultracode"),
                    )
                    .child(toggle_switch(
                        format!("role-{role}-pool-{idx}-ultra"),
                        item_ultra,
                        if item_ultra { "켜짐" } else { "꺼짐" },
                        palette,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(conf) =
                                this.global_settings_state.draft.agents.get_mut(role)
                                && let Some(p) = conf.pool.get_mut(idx)
                            {
                                toggle_pool_entry_ultracode(p);
                            }
                            cx.notify();
                        }),
                    )),
            );
        }

        box_el = box_el.child(item_card);
    }

    box_el
}

fn apply_role_agent_mode_change(
    agents: &mut std::collections::HashMap<String, AgentConf>,
    orig_agents: &std::collections::HashMap<String, AgentConf>,
    role: &str,
    next_mode: &str,
    default_agent: &str,
) {
    let cur_mode = agents
        .get(role)
        .map(AgentConf::effective_mode)
        .unwrap_or(AGENT_MODE_SINGLE);
    if cur_mode == next_mode {
        return;
    }
    let orig_had_key = orig_agents.contains_key(role);
    let orig_explicit_single = orig_agents
        .get(role)
        .and_then(|c| c.mode.as_deref())
        .map(str::trim)
        == Some(AGENT_MODE_SINGLE);
    let entry = agents.entry(role.to_string()).or_default();
    switch_role_agent_mode(entry, next_mode, default_agent);
    if next_mode == AGENT_MODE_SINGLE && entry.pool.is_empty() && orig_explicit_single {
        entry.mode = Some(AGENT_MODE_SINGLE.to_string());
    }
    if entry.is_empty() && !orig_had_key {
        agents.remove(role);
    }
}

pub fn render_agent_preview_card(
    id_prefix: &'static str,
    state: &AgentPreviewState,
    is_repo: bool,
    global_work_pool_len: usize,
    has_repo_override: bool,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let action_label = if state.response.is_some() {
        "미리보기 갱신"
    } else {
        "미리보기 실행"
    };
    let mut card = section_card(
        "적용 설정 미리보기",
        None,
        Some(
            Button::new(format!("{id_prefix}-run"))
                .secondary()
                .icon(IconName::RefreshCw)
                .loading(state.loading)
                .label(action_label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_repo {
                        this.preview_repo_agents(cx);
                    } else {
                        this.preview_global_agents(cx);
                    }
                }))
                .into_any_element(),
        ),
        palette,
    );

    if !is_repo {
        card = card.child(agent_priority_chips(
            id_prefix,
            global_work_pool_len,
            AgentPriorityTier::Global,
            Some("투입은 레포별 설정이 비어 있을 때, 대화는 대화별 설정이 비어 있을 때 전역 설정이 적용돼요."),
            palette,
        ));
    }

    if !is_repo {
        let selected = state.selected_role.as_deref();
        let all_btn = Button::new(format!("{id_prefix}-role-all")).small().label("전체");
        let all_btn = if selected.is_none() {
            all_btn.primary()
        } else {
            all_btn.secondary()
        };
        let role_buttons = h_flex()
            .gap_1p5()
            .flex_wrap()
            .child(all_btn.on_click(cx.listener(|this, _, _, cx| {
                this.global_settings_state.agent_preview.selected_role = None;
                cx.notify();
            })))
            .children(AGENT_ROLES.iter().map(|role| {
                let is_sel = selected == Some(*role);
                let role_key = (*role).to_string();
                let btn = Button::new(format!("{id_prefix}-role-{role}"))
                    .small()
                    .label(agent_role_label(role));
                let btn = if is_sel { btn.primary() } else { btn.secondary() };
                btn.on_click(cx.listener(move |this, _, _, cx| {
                    this.global_settings_state.agent_preview.selected_role = Some(role_key.clone());
                    cx.notify();
                }))
            }));
        card = card.child(role_buttons);
    }

    if let Some(err) = &state.error {
        card = card.child(
            div()
                .rounded_md()
                .border_1()
                .border_color(palette.danger.s200)
                .bg(palette.danger.s50)
                .px_3()
                .py_2()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err.clone()),
        );
    }

    match &state.response {
        None if state.loading => {
            card = card.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("미리보기 불러오는 중…"),
            );
        }
        None if state.error.is_none() => {
            card = card.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("미리보기 실행을 누르면 현재 초안 기준으로 적용될 도구·모델·추론 강도를 확인해요."),
            );
        }
        None => {}
        Some(preview) => {
            let roles_to_show: Vec<&'static str> = if is_repo {
                vec!["work"]
            } else if let Some(sel) = state.selected_role.as_deref() {
                AGENT_ROLES.iter().copied().filter(|r| *r == sel).collect()
            } else {
                AGENT_ROLES.to_vec()
            };
            let mut grid = h_flex().flex_wrap().gap_3().items_stretch();
            for role in roles_to_show {
                let Some(row) = preview.role(role) else {
                    continue;
                };
                let is_pool = row.is_pool();
                let overridden_work_pool =
                    is_repo && role == "work" && !is_pool && global_work_pool_len > 0 && has_repo_override;
                let mut box_el = v_flex()
                    .flex_1()
                    .min_w(px(210.0))
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.grey.s50)
                    .p_3();

                if !is_repo || is_pool {
                    let mut header = h_flex().gap_2().items_center().flex_wrap();
                    if !is_repo {
                        header = header.child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(agent_role_label(role)),
                        );
                    }
                    if is_repo && is_pool {
                        header = header.child(pill_badge("전역 투입 카드 따름", PillTone::Info, palette, None));
                    }
                    if is_pool {
                        header = header.child(pill_badge(
                            format!("랜덤 풀 · {}개", row.pool.len()),
                            if is_repo { PillTone::Neutral } else { PillTone::Info },
                            palette,
                            None,
                        ));
                    }
                    box_el = box_el.child(header);
                }

                if is_pool {
                    let hint = if role == "review" {
                        "리뷰마다 균등 랜덤 선택"
                    } else {
                        "작업마다 균등 랜덤 선택"
                    };
                    box_el = box_el
                        .child(div().text_xs().text_color(palette.text_muted).child(hint))
                        .child(v_flex().gap_1p5().children(row.pool.iter().map(|item| {
                            v_flex()
                                .gap_0p5()
                                .rounded_md()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.surface)
                                .px_2p5()
                                .py_1p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(item.label.clone()),
                                )
                                .when_some(item.effort_source.and_then(|s| s.hint()), |col, h| {
                                    col.child(div().text_xs().text_color(palette.text_muted).child(h))
                                })
                        })));
                } else {
                    if overridden_work_pool {
                        box_el = box_el.child(
                            div()
                                .rounded_md()
                                .border_1()
                                .border_color(palette.warning.s200)
                                .bg(palette.warning.s50)
                                .px_2p5()
                                .py_1p5()
                                .text_xs()
                                .text_color(palette.warning.s800)
                                .child(format!(
                                    "레포 설정 우선 · 전역 투입 랜덤 풀({global_work_pool_len}개)을 덮어써요"
                                )),
                        );
                    }
                    let mut fields: Vec<(&'static str, AgentPreviewSource, String)> = vec![
                        ("도구", row.sources.tool, row.values.tool.clone()),
                        (
                            "모델",
                            row.sources.model,
                            row.values.model.clone().unwrap_or_default(),
                        ),
                        (
                            "추론 강도",
                            row.sources.effort,
                            row.values.effort.clone().unwrap_or_default(),
                        ),
                    ];
                    if row.values.tool == "claude" {
                        fields.push((
                            "ultracode",
                            row.sources.ultracode,
                            if row.values.ultracode { "켬" } else { "끔" }.to_string(),
                        ));
                    }
                    box_el = box_el.child(v_flex().gap_1p5().children(fields.into_iter().map(
                        |(label, source, value)| {
                            h_flex()
                                .justify_between()
                                .items_start()
                                .gap_3()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .flex_shrink_0()
                                        .child(label),
                                )
                                .child(if source == AgentPreviewSource::Cli {
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_main)
                                        .child("CLI 설정 따름")
                                        .into_any_element()
                                } else {
                                    v_flex()
                                        .items_end()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(palette.text_main)
                                                .child(value),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(palette.text_muted)
                                                .child(source.label_for_role(role)),
                                        )
                                        .into_any_element()
                                })
                        },
                    )));
                }
                grid = grid.child(box_el);
            }
            card = card.child(grid);
        }
    }

    card.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_role_agent_picker(
    role: &'static str,
    title: &'static str,
    desc: &'static str,
    shell: &DesktopShell,
    cfg: &ConfigState,
    palette: &TpPalette,
    extra_rows: Vec<gpui_kit::Div>,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let st = &shell.global_settings_state;
    let role_conf = st.draft.agents.get(role).cloned().unwrap_or_default();
    let supports_pool = role_supports_agent_pool(role);
    let is_pool_mode = supports_pool && role_conf.is_pool_mode();
    let pool_len = role_conf.pool.len();
    let has_dup_pool = is_pool_mode && !role_conf.duplicate_pool_indices().is_empty();

    let aside = if is_pool_mode {
        let tone = if pool_len == 0 || has_dup_pool {
            PillTone::Warning
        } else {
            PillTone::Info
        };
        let label = if pool_len == 0 {
            "풀 비어 있음".to_string()
        } else if has_dup_pool {
            format!("균등 랜덤 ({pool_len}개 · 중복 있음)")
        } else {
            format!("균등 랜덤 ({pool_len}개)")
        };
        Some(pill_badge(label, tone, palette, None).into_any_element())
    } else {
        None
    };

    let mut card = section_card(title, Some(desc.to_string()), aside, palette);

    if supports_pool {
        let mode_key = if is_pool_mode {
            AGENT_MODE_POOL
        } else {
            AGENT_MODE_SINGLE
        };
        let default_agent = st.draft.agent.clone();
        let mode_hint = if is_pool_mode {
            if role == "work" {
                "작업 투입 시 풀에서 균등 랜덤으로 하나를 뽑고, 리워크·막힘 답장·충돌 해결까지 같은 모델로 이어가요. 레포 오버라이드가 있으면 레포 설정이 우선해요."
            } else {
                "리뷰 실행마다 풀에서 균등 랜덤으로 하나를 뽑아요."
            }
        } else if pool_len > 0 {
            "단일 모델 모드예요. 저장해 둔 풀 목록은 그대로 보존돼요."
        } else {
            "단일 모델로 실행해요. '랜덤 풀'로 전환하면 여러 모델을 균등 랜덤으로 섞어 쓸 수 있어요."
        };
        let shell_weak = cx.entity().downgrade();
        card = card.child(setting_row(
            "선택 모드",
            None,
            v_flex()
                .gap_1p5()
                .child(segmented_control(
                    format!("role-{role}-mode"),
                    &[
                        SegmentedOption::new(AGENT_MODE_SINGLE, "단일 모델"),
                        SegmentedOption::new(AGENT_MODE_POOL, "랜덤 풀"),
                    ],
                    &mode_key,
                    palette,
                    move |next_mode, _, _, cx| {
                        let _ = shell_weak.update(cx, |this, cx| {
                            let orig_agents = this
                                .global_settings_state
                                .config
                                .as_ref()
                                .map(|c| &c.config.global.agents);
                            if let Some(orig) = orig_agents {
                                apply_role_agent_mode_change(
                                    &mut this.global_settings_state.draft.agents,
                                    orig,
                                    role,
                                    next_mode,
                                    &default_agent,
                                );
                            } else {
                                let entry = this
                                    .global_settings_state
                                    .draft
                                    .agents
                                    .entry(role.to_string())
                                    .or_default();
                                switch_role_agent_mode(entry, next_mode, &default_agent);
                            }
                            cx.notify();
                        });
                    },
                ))
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(mode_hint),
                )
                .when(!is_pool_mode && pool_len > 0, |col| {
                    let preserved_invalid = !role_conf.validate_for_role(role, &cfg.agents).is_empty();
                    col.child(
                        div()
                            .rounded_md()
                            .border_1()
                            .border_color(if preserved_invalid {
                                palette.warning.s300
                            } else {
                                palette.info.s200
                            })
                            .bg(if preserved_invalid {
                                palette.warning.s50
                            } else {
                                palette.info.s50
                            })
                            .px_2p5()
                            .py_1p5()
                            .text_xs()
                            .text_color(if preserved_invalid {
                                palette.warning.s800
                            } else {
                                palette.info.s800
                            })
                            .child(if preserved_invalid {
                                format!(
                                    "보존된 랜덤 풀 {pool_len}개에 수정이 필요한 항목(중복 등)이 있어요. '랜덤 풀'로 전환해 확인하거나 수정해 주세요."
                                )
                            } else {
                                format!(
                                    "보존된 랜덤 풀 {pool_len}개가 있어요. 다시 '랜덤 풀'로 전환하면 그대로 쓸 수 있어요."
                                )
                            }),
                    )
                })
                .into_any_element(),
            palette,
        ));
    }

    if is_pool_mode {
        card = card.child(render_role_agent_pool_editor(
            role,
            &role_conf,
            &st.draft.agent,
            st.agent_models.as_ref(),
            cfg,
            palette,
            cx,
        ));
    } else {
        let effective_tool = role_conf
            .tool
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| st.draft.agent.clone());
        let models = st
            .agent_models
            .as_ref()
            .and_then(|m| m.agent_models.get(&effective_tool))
            .cloned()
            .unwrap_or_default();
        let efforts = st
            .agent_models
            .as_ref()
            .map(|m| m.efforts_for(&effective_tool, role_conf.model.as_deref(), &cfg.agent_efforts))
            .unwrap_or_else(|| {
                cfg.agent_efforts
                    .get(&effective_tool)
                    .cloned()
                    .unwrap_or_default()
            });

        // Tool selector (inherit or explicit)
        let cur_tool = role_conf.tool.clone().unwrap_or_default();
        card = card.child(setting_row(
            "도구",
            Some(format!("비우면 기본 도구({})를 따라요.", st.draft.agent)),
            h_flex()
                .gap_1p5()
                .flex_wrap()
                .child({
                    let btn = Button::new(format!("role-{role}-tool-inherit"))
                        .label("기본 도구 따름");
                    let btn = if cur_tool.is_empty() {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        let entry = this
                            .global_settings_state
                            .draft
                            .agents
                            .entry(role.to_string())
                            .or_default();
                        entry.tool = None;
                        entry.model = None;
                        entry.effort = None;
                        cx.notify();
                    }))
                })
                .children(cfg.agents.iter().map(|a| {
                    let selected = cur_tool == *a;
                    let tool_val = a.clone();
                    let btn = Button::new(format!("role-{role}-tool-{a}"))
                        .label(a.clone());
                    let btn = if selected { btn.primary() } else { btn.secondary() };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        let entry = this
                            .global_settings_state
                            .draft
                            .agents
                            .entry(role.to_string())
                            .or_default();
                        entry.tool = Some(tool_val.clone());
                        entry.model = None;
                        entry.effort = None;
                        cx.notify();
                    }))
                }))
                .into_any_element(),
            palette,
        ));

        // Model selector
        if !models.is_empty() {
            let cur_model = role_conf.model.clone().unwrap_or_default();
            card = card.child(setting_row(
                "모델",
                None,
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .child({
                        let default_efforts = cfg
                            .agent_efforts
                            .get(&effective_tool)
                            .cloned()
                            .unwrap_or_default();
                        let btn = Button::new(format!("role-{role}-model-default"))
                            .label("기본값");
                        let btn = if cur_model.is_empty() {
                            btn.primary()
                        } else {
                            btn.secondary()
                        };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            let entry = this
                                .global_settings_state
                                .draft
                                .agents
                                .entry(role.to_string())
                                .or_default();
                            entry.model = None;
                            if let Some(cur_ef) = entry.effort.as_deref()
                                && !default_efforts.is_empty()
                                && !default_efforts.iter().any(|v| v == cur_ef)
                            {
                                entry.effort = None;
                            }
                            cx.notify();
                        }))
                    })
                    .children(models.iter().enumerate().map(|(i, m)| {
                        let selected = cur_model == m.id;
                        let mid = m.id.clone();
                        let valid_efforts = if m.efforts.is_empty() {
                            cfg.agent_efforts
                                .get(&effective_tool)
                                .cloned()
                                .unwrap_or_default()
                        } else {
                            m.efforts.clone()
                        };
                        let btn = Button::new(format!("role-{role}-model-{i}"))
                            .label(m.name.clone());
                        let btn = if selected { btn.primary() } else { btn.secondary() };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            let entry = this
                                .global_settings_state
                                .draft
                                .agents
                                .entry(role.to_string())
                                .or_default();
                            entry.model = Some(mid.clone());
                            if let Some(cur_ef) = entry.effort.as_deref()
                                && !valid_efforts.is_empty()
                                && !valid_efforts.iter().any(|v| v == cur_ef)
                            {
                                entry.effort = None;
                            }
                            cx.notify();
                        }))
                    }))
                    .into_any_element(),
                palette,
            ));
        }

        // Effort selector
        if !efforts.is_empty() {
            let cur_effort = role_conf.effort.clone().unwrap_or_default();
            card = card.child(setting_row(
                "노력도 (effort)",
                None,
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .child({
                        let btn = Button::new(format!("role-{role}-effort-default"))
                            .label("기본값");
                        let btn = if cur_effort.is_empty() {
                            btn.primary()
                        } else {
                            btn.secondary()
                        };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            let entry = this
                                .global_settings_state
                                .draft
                                .agents
                                .entry(role.to_string())
                                .or_default();
                            entry.effort = None;
                            cx.notify();
                        }))
                    })
                    .children(efforts.iter().map(|ef| {
                        let selected = cur_effort == *ef;
                        let ef_val = ef.clone();
                        let btn = Button::new(format!("role-{role}-effort-{ef}"))
                            .label(ef.clone());
                        let btn = if selected { btn.primary() } else { btn.secondary() };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            let entry = this
                                .global_settings_state
                                .draft
                                .agents
                                .entry(role.to_string())
                                .or_default();
                            entry.effort = Some(ef_val.clone());
                            cx.notify();
                        }))
                    }))
                    .into_any_element(),
                palette,
            ));
        }
    }

    for row in extra_rows {
        card = card.child(row);
    }

    card.into_any_element()
}

pub fn render_settings_view(
    shell: &DesktopShell,
    profile: Option<&ServerProfile>,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let st = &shell.global_settings_state;
    let dirty = st.is_dirty(cx);

    let left_nav = v_flex()
        .id("global-settings-left-nav")
        .w(px(190.0))
        .h_full()
        .min_h_0()
        .flex_shrink_0()
        .overflow_y_scrollbar()
        .border_r_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_3()
        .gap_1()
        .child(
            div()
                .px_2p5()
                .pb_1p5()
                .text_size(text_secondary_size())
                .font_semibold()
                .text_color(palette.text_muted)
                .child("전역 설정"),
        )
        .children(GlobalSettingsSection::ALL.iter().map(|&sec| {
            let active = st.section == sec;
            h_flex()
                .id(format!("global-sec-{}", sec.id()))
                .w_full()
                .items_center()
                .justify_between()
                .rounded_md()
                .px_2p5()
                .py_1p5()
                .cursor_pointer()
                .bg(if active {
                    palette.primary_scale.s100
                } else {
                    gpui_kit::transparent_black()
                })
                .text_color(if active {
                    palette.primary_scale.s800
                } else {
                    palette.text_main
                })
                .text_sm()
                .font_medium()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_global_settings_section(sec, cx);
                }))
                .child(sec.label())
        }));

    let section_body: AnyElement = match (&st.config, st.section) {
        (_, GlobalSettingsSection::Theme) => {
            // App Theme works even before config loads
            let pref = shell.theme_preference;
            let selected_theme_id = shell.selected_theme_id.clone();
            let active_custom_id = selected_theme_id
                .as_deref()
                .filter(|id| !matches!(*id, "auto" | "light" | "dark"))
                .map(str::to_string);
            let custom_themes: Vec<tp_core::ThemeEntry> = st
                .themes
                .as_ref()
                .map(|l| l.custom_themes().cloned().collect())
                .unwrap_or_default();
            let warning_items: Vec<String> = st
                .themes
                .as_ref()
                .map(|l| {
                    l.warning_themes()
                        .flat_map(|t| t.warnings.iter().map(move |w| format!("{}: {}", t.file, w)))
                        .collect()
                })
                .unwrap_or_default();
            let user_dir = st
                .themes
                .as_ref()
                .map(|l| l.user_dir.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "~/tp-work/themes".to_string());
            let missing_selected_custom = active_custom_id.as_ref().filter(|id| {
                st.themes
                    .as_ref()
                    .is_some_and(|l| l.find_usable(id).is_none())
            });
            let active_builtin_opt: Option<ThemePreference> = if active_custom_id.is_some() {
                None
            } else {
                Some(pref)
            };
            let reload_btn = {
                let shell_weak = cx.entity().downgrade();
                Button::new("reload-server-themes")
                    .label(if st.themes_loading {
                        "불러오는 중..."
                    } else {
                        "다시 불러오기"
                    })
                    .icon(IconName::Redo)
                    .small()
                    .outline()
                    .disabled(st.themes_loading)
                    .on_click(move |_, _, cx| {
                        let _ = shell_weak.update(cx, |this, cx| {
                            this.load_server_themes(cx);
                        });
                    })
                    .into_any_element()
            };
            let server_theme = st.draft.theme.clone();
            v_flex()
                .gap_4()
                .child(
                    section_card(
                        "데스크톱 앱 테마",
                        Some("이 데스크톱 앱의 색 테마를 즉시 바꾸고 로컬에 저장해요.".to_string()),
                        Some(reload_btn),
                        palette,
                    )
                    .child(setting_row(
                        "앱 테마",
                        Some("시스템 설정을 따르거나 라이트/다크로 고정해요.".to_string()),
                        {
                            let shell_weak = cx.entity().downgrade();
                            segmented_control(
                                "app-theme",
                                &[
                                    SegmentedOption::new(Some(ThemePreference::System), "시스템"),
                                    SegmentedOption::new(Some(ThemePreference::Light), "라이트"),
                                    SegmentedOption::new(Some(ThemePreference::Dark), "다크"),
                                ],
                                &active_builtin_opt,
                                palette,
                                move |tp, _, window, cx| {
                                    if let Some(pref) = tp {
                                        let _ = shell_weak.update(cx, |this, cx| {
                                            this.set_theme_preference(pref, window, cx);
                                        });
                                    }
                                },
                            )
                        },
                        palette,
                    ))
                    .when_some(missing_selected_custom, |card, missing_id| {
                        card.child(
                            div()
                                .rounded_lg()
                                .border_1()
                                .border_color(palette.warning.s200)
                                .bg(palette.warning.s50)
                                .px_3()
                                .py_2()
                                .text_xs()
                                .text_color(palette.warning.s800)
                                .child(format!(
                                    "선택한 커스텀 테마('{missing_id}')를 이 서버에서 찾을 수 없어 기본 테마로 표시하고 있어요."
                                )),
                        )
                    })
                    .child(
                        v_flex()
                            .gap_2()
                            .border_t_1()
                            .border_color(palette.border)
                            .pt_3()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_medium()
                                            .text_color(palette.text_main)
                                            .child("서버 커스텀 테마"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(palette.text_muted)
                                            .child(user_dir),
                                    ),
                            )
                            .when(st.themes_loading && st.themes.is_none(), |col| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child("서버 테마 목록을 불러오는 중이에요..."),
                                )
                            })
                            .when(
                                !st.themes_loading && custom_themes.is_empty(),
                                |col| {
                                    col.child(
                                        div()
                                            .text_xs()
                                            .text_color(palette.text_muted)
                                            .child("서버에 등록된 커스텀 테마가 없어요. 위 폴더에 JSON 파일을 추가한 뒤 다시 불러와 보세요."),
                                    )
                                },
                            )
                            .when(!custom_themes.is_empty(), |col| {
                                col.child(
                                    h_flex().flex_wrap().gap_2().children(
                                        custom_themes.iter().enumerate().map(|(idx, entry)| {
                                            let preview = palette_from_theme(entry);
                                            let is_selected =
                                                active_custom_id.as_deref() == Some(entry.id.as_str());
                                            let theme_id = entry.id.clone();
                                            let display_name = if entry.name.trim().is_empty() {
                                                entry.id.clone()
                                            } else {
                                                entry.name.clone()
                                            };
                                            let base_label = if entry.is_dark_base() {
                                                "다크 기반"
                                            } else {
                                                "라이트 기반"
                                            };
                                            let shell_weak = cx.entity().downgrade();
                                            v_flex()
                                                .id(("app-custom-theme", idx))
                                                .w(px(210.0))
                                                .gap_2()
                                                .rounded_lg()
                                                .border_1()
                                                .border_color(if is_selected {
                                                    palette.primary
                                                } else {
                                                    palette.border
                                                })
                                                .bg(if is_selected {
                                                    palette.primary_scale.s50
                                                } else {
                                                    palette.grey.s50
                                                })
                                                .p_3()
                                                .cursor_pointer()
                                                .on_click(move |_, window, cx| {
                                                    let tid = theme_id.clone();
                                                    let _ = shell_weak.update(cx, |this, cx| {
                                                        this.set_custom_theme(&tid, window, cx);
                                                    });
                                                })
                                                .child(
                                                    h_flex()
                                                        .gap_1()
                                                        .items_center()
                                                        .rounded_md()
                                                        .border_1()
                                                        .border_color(preview.border)
                                                        .bg(preview.background)
                                                        .p_2()
                                                        .child(
                                                            div()
                                                                .h(px(14.0))
                                                                .w(px(26.0))
                                                                .rounded_sm()
                                                                .bg(preview.surface)
                                                                .border_1()
                                                                .border_color(preview.border),
                                                        )
                                                        .child(
                                                            div()
                                                                .h(px(14.0))
                                                                .w(px(14.0))
                                                                .rounded_full()
                                                                .bg(preview.primary),
                                                        )
                                                        .child(
                                                            div()
                                                                .h(px(14.0))
                                                                .w(px(14.0))
                                                                .rounded_full()
                                                                .bg(preview.accent),
                                                        )
                                                        .child(
                                                            div()
                                                                .h(px(14.0))
                                                                .w(px(14.0))
                                                                .rounded_full()
                                                                .bg(preview.text_main),
                                                        ),
                                                )
                                                .child(
                                                    h_flex()
                                                        .justify_between()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .flex_1()
                                                                .truncate()
                                                                .text_sm()
                                                                .font_medium()
                                                                .text_color(palette.text_main)
                                                                .child(display_name),
                                                        )
                                                        .when(is_selected, |r| {
                                                            r.child(pill_badge(
                                                                "적용 중",
                                                                PillTone::Primary,
                                                                palette,
                                                                None,
                                                            ))
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(palette.text_muted)
                                                        .truncate()
                                                        .child(format!("{base_label} · {}", entry.file)),
                                                )
                                        }),
                                    ),
                                )
                            })
                            .when_some(st.themes_error.as_ref(), |col, err| {
                                col.child(
                                    div()
                                        .rounded_lg()
                                        .border_1()
                                        .border_color(palette.warning.s200)
                                        .bg(palette.warning.s50)
                                        .px_3()
                                        .py_2()
                                        .text_xs()
                                        .text_color(palette.warning.s800)
                                        .child(format!("테마 목록을 불러오지 못했어요: {err}")),
                                )
                            })
                            .when(!warning_items.is_empty(), |col| {
                                col.child(
                                    v_flex()
                                        .gap_1()
                                        .rounded_lg()
                                        .border_1()
                                        .border_color(palette.warning.s200)
                                        .bg(palette.warning.s50)
                                        .px_3()
                                        .py_2()
                                        .children(warning_items.iter().map(|w| {
                                            div()
                                                .text_xs()
                                                .text_color(palette.warning.s800)
                                                .child(format!("• {w}"))
                                        })),
                                )
                            }),
                    ),
                )
                .when(st.config.is_some(), |col| {
                    let server_theme_builtin: Option<&str> = match server_theme.as_str() {
                        "light" => Some("light"),
                        "dark" => Some("dark"),
                        "" | "auto" => Some("auto"),
                        _ => None,
                    };
                    let custom_for_srv = custom_themes.clone();
                    col.child(
                        section_card(
                            "서버 웹 대시보드 테마",
                            Some("서버 전역 설정(global.theme)으로 저장돼요.".to_string()),
                            None,
                            palette,
                        )
                        .child(setting_row(
                            "기본 테마",
                            None,
                            {
                                let shell_weak = cx.entity().downgrade();
                                segmented_control(
                                    "srv-theme",
                                    &[
                                        SegmentedOption::new(Some("auto"), "auto (시스템)"),
                                        SegmentedOption::new(Some("light"), "light"),
                                        SegmentedOption::new(Some("dark"), "dark"),
                                    ],
                                    &server_theme_builtin,
                                    palette,
                                    move |id, _, _, cx| {
                                        if let Some(theme_id) = id {
                                            let _ = shell_weak.update(cx, |this, cx| {
                                                this.global_settings_state.draft.theme =
                                                    theme_id.to_string();
                                                cx.notify();
                                            });
                                        }
                                    },
                                )
                            },
                            palette,
                        ))
                        .when(!custom_for_srv.is_empty(), |card| {
                            card.child(setting_row(
                                "커스텀 테마",
                                Some("서버에서 제공하는 테마를 기본값으로 지정할 수 있어요.".to_string()),
                                h_flex().flex_wrap().gap_1p5().children(
                                    custom_for_srv.iter().enumerate().map(|(idx, entry)| {
                                        let is_active = server_theme == entry.id;
                                        let tid = entry.id.clone();
                                        let label = if entry.name.trim().is_empty() {
                                            entry.id.clone()
                                        } else {
                                            entry.name.clone()
                                        };
                                        let shell_weak = cx.entity().downgrade();
                                        div()
                                            .id(("srv-custom-theme", idx))
                                            .rounded_md()
                                            .border_1()
                                            .border_color(if is_active {
                                                palette.primary
                                            } else {
                                                palette.border
                                            })
                                            .bg(if is_active {
                                                palette.primary_scale.s50
                                            } else {
                                                palette.surface
                                            })
                                            .px_2p5()
                                            .py_1()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(if is_active {
                                                palette.primary_scale.s800
                                            } else {
                                                palette.text_main
                                            })
                                            .cursor_pointer()
                                            .on_click(move |_, _, cx| {
                                                let next = tid.clone();
                                                let _ = shell_weak.update(cx, |this, cx| {
                                                    this.global_settings_state.draft.theme = next;
                                                    cx.notify();
                                                });
                                            })
                                            .child(label)
                                    }),
                                )
                                .into_any_element(),
                                palette,
                            ))
                        }),
                    )
                })
                .into_any_element()
        }
        (_, GlobalSettingsSection::Notifications) => {
            let tray_on = shell.minimize_to_tray;
            let always_show_tray_on = shell.always_show_tray_icon;
            let native_notif_on = shell.native_notifications_enabled;
            let cur = st
                .draft
                .notifications
                .as_ref()
                .and_then(|n| n.push_min_priority)
                .unwrap_or(NotificationPriority::Action);
            let tray_label = if cfg!(target_os = "macos") {
                "창 닫기 시 메뉴바에 상주"
            } else {
                "창 닫기 시 시스템 트레이에 상주"
            };
            let tray_desc = if cfg!(target_os = "macos") {
                "창을 닫아도 앱을 종료하지 않고 상단 메뉴바에서 백그라운드 알림을 계속 받아요. (기본 켜짐)"
            } else {
                "창을 닫아도 앱을 종료하지 않고 시스템 트레이에서 백그라운드 알림을 계속 받아요. (기본 켜짐)"
            };
            let always_show_tray_label = if cfg!(target_os = "macos") {
                "메뉴바 아이콘 항상 표시"
            } else {
                "트레이 아이콘 항상 표시"
            };
            let always_show_tray_desc = if cfg!(target_os = "macos") {
                "창이 열려 있을 때도 상단 메뉴바에 상태 요약·빠른 이동 아이콘을 항상 표시해요. 꺼두면 창을 닫아 상주할 때만 나타나요."
            } else {
                "창이 열려 있을 때도 시스템 트레이에 상태 요약·빠른 이동 아이콘을 항상 표시해요. 꺼두면 창을 닫아 상주할 때만 나타나요."
            };
            v_flex()
                .gap_4()
                .child(
                    section_card(
                        "데스크톱 앱 알림 · 트레이 상주",
                        Some("이 기기의 데스크톱 앱에만 즉시 적용되는 설정이에요.".to_string()),
                        None,
                        palette,
                    )
                    .child(setting_row(
                        "OS 네이티브 알림",
                        Some(
                            "연결된 모든 서버에서 최소 중요도(push_min_priority) 이상인 새 알림과 미읽음 채팅이 오면 OS 알림을 띄우고, 클릭 시 해당 서버·화면으로 바로 이동해요."
                                .to_string(),
                        ),
                        toggle_switch(
                            "desktop-native-notifications",
                            native_notif_on,
                            if native_notif_on { "켜짐" } else { "꺼짐" },
                            palette,
                            cx.listener(move |this, _, _, cx| {
                                this.set_native_notifications_enabled(!native_notif_on, cx);
                            }),
                        ),
                        palette,
                    ))
                    .child(setting_row(
                        always_show_tray_label,
                        Some(always_show_tray_desc.to_string()),
                        toggle_switch(
                            "desktop-always-show-tray-icon",
                            always_show_tray_on,
                            if always_show_tray_on { "켜짐" } else { "꺼짐" },
                            palette,
                            cx.listener(move |this, _, _, cx| {
                                this.set_always_show_tray_icon(!always_show_tray_on, cx);
                            }),
                        ),
                        palette,
                    ))
                    .child(setting_row(
                        tray_label,
                        Some(tray_desc.to_string()),
                        toggle_switch(
                            "desktop-minimize-to-tray",
                            tray_on,
                            if tray_on { "켜짐" } else { "꺼짐" },
                            palette,
                            cx.listener(move |this, _, _, cx| {
                                this.set_minimize_to_tray(!tray_on, cx);
                            }),
                        ),
                        palette,
                    )),
                )
                .when(st.config.is_some(), |col| {
                    col.child(
                        section_card(
                            "서버 알림 기준",
                            Some("활성 서버에서 알림을 띄울 최소 중요도를 정해요. 수신함 목록과 배지 기준은 바뀌지 않아요.".to_string()),
                            None,
                            palette,
                        )
                        .child(setting_row(
                            "최소 중요도",
                            Some("기본값은 조치 필요 이상이에요.".to_string()),
                            {
                                let shell_weak = cx.entity().downgrade();
                                segmented_control(
                                    "notif-prio",
                                    &[
                                        SegmentedOption::new(
                                            NotificationPriority::Info,
                                            "모든 알림 (정보 이상)",
                                        ),
                                        SegmentedOption::new(
                                            NotificationPriority::Action,
                                            "조치 필요 이상",
                                        ),
                                        SegmentedOption::new(NotificationPriority::Urgent, "긴급만"),
                                    ],
                                    &cur,
                                    palette,
                                    move |p, _, _, cx| {
                                        let _ = shell_weak.update(cx, |this, cx| {
                                            this.global_settings_state.draft.notifications =
                                                Some(tp_core::NotificationsGlobalConf {
                                                    push_min_priority: Some(p),
                                                });
                                            cx.notify();
                                        });
                                    },
                                )
                            },
                            palette,
                        )),
                    )
                })
                .into_any_element()
        }
        (None, _) => v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_2()
                    .rounded_xl()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .p_6()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child(if st.loading {
                                "서버 설정을 불러오는 중…".to_string()
                            } else if let Some(err) = &st.error {
                                err.clone()
                            } else {
                                "서버에 연결되면 전역 설정을 편집할 수 있어요.".to_string()
                            }),
                    )
                    .child(
                        h_flex().gap_2().child(
                            Button::new("settings-reload-cfg")
                                .secondary()
                                .icon(IconName::RefreshCw)
                                .label("다시 불러오기")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.load_global_config(cx);
                                })),
                        ),
                    ),
            )
            .child(render_app_update_card(shell, theme, cx))
            .into_any_element(),
        (Some(cfg), GlobalSettingsSection::Agents) => {
            let asana_write = st.draft.agent_asana_write;
            v_flex()
                .gap_4()
                .child(render_agent_accounts_card(shell, theme, true, cx))
                .child(render_agent_fallback_card(shell, cfg, theme, cx))
                .child(
                    section_card(
                        "에이전트 추가 지침",
                        Some("모든 티켓·리뷰·검사 에이전트 프롬프트에 추가되는 전역 지침이에요.".to_string()),
                        None,
                        palette,
                    )
                    .child(Textarea::new(&st.inputs.agent_instructions).h(px(110.0))),
                )
                .child(render_role_agent_picker(
                    "work",
                    "투입",
                    "티켓 작업 에이전트: 새 티켓, 리뷰 수정, 충돌 해결, 답장 뒤 재실행.",
                    shell,
                    cfg,
                    palette,
                    vec![
                        setting_row(
                            "동시 실행 수",
                            None,
                            unit_input_row(
                                Input::new(&st.inputs.max_active_runs).into_any_element(),
                                100.0,
                                "개",
                                Some("1–10"),
                                palette,
                            ),
                            palette,
                        ),
                        setting_row_with_tip(
                            "최대 실행 시간",
                            None,
                            Some((
                                "agent-max-min-tip",
                                "이 시간을 넘기면 작업을 멈추고 막힘으로 보내요.",
                            )),
                            unit_input_row(
                                Input::new(&st.inputs.agent_max_min).into_any_element(),
                                100.0,
                                "분",
                                Some("0 = 제한 없음"),
                                palette,
                            ),
                            palette,
                        ),
                        setting_row_with_tip(
                            "최대 툴콜 수",
                            None,
                            Some((
                                "agent-max-tool-calls-tip",
                                "누적 툴콜이 이 값을 넘기면 멈추고 막힘으로 보내요.",
                            )),
                            unit_input_row(
                                Input::new(&st.inputs.agent_max_tool_calls).into_any_element(),
                                120.0,
                                "회",
                                Some("0 = 제한 없음"),
                                palette,
                            ),
                            palette,
                        ),
                        setting_row_with_tip(
                            "최대 토큰 수",
                            None,
                            Some((
                                "agent-max-tokens-tip",
                                "누적 토큰이 이 값을 넘기면 멈추고 막힘으로 보내요.",
                            )),
                            unit_input_row(
                                Input::new(&st.inputs.agent_max_tokens).into_any_element(),
                                140.0,
                                "",
                                Some("0 = 제한 없음"),
                                palette,
                            ),
                            palette,
                        ),
                        setting_row_with_tip(
                            "에이전트 정체 감지 알림",
                            None,
                            Some((
                                "stall-enabled-tip",
                                "무활동·단일 도구 지연·반복 명령/오류를 감지해 알림과 경고 배지로 알려요 (자동 종료 안 함).",
                            )),
                            toggle_switch(
                                "global-stall-enabled-toggle",
                                st.draft.stall.enabled,
                                if st.draft.stall.enabled { "켜짐" } else { "꺼짐" },
                                palette,
                                cx.listener(|this, _, _, cx| {
                                    this.global_settings_state.draft.stall.enabled =
                                        !this.global_settings_state.draft.stall.enabled;
                                    cx.notify();
                                }),
                            ),
                            palette,
                        ),
                        setting_row_with_tip(
                            "정체 감지: 무활동",
                            None,
                            Some((
                                "stall-idle-min-tip",
                                "새 에이전트 활동이 이 시간 동안 없으면 알림을 보내요.",
                            )),
                            unit_input_row(
                                Input::new(&st.inputs.stall_idle_min).into_any_element(),
                                100.0,
                                "분",
                                Some("0 = 비활성"),
                                palette,
                            ),
                            palette,
                        ),
                        setting_row_with_tip(
                            "정체 감지: 단일 도구",
                            None,
                            Some((
                                "stall-tool-min-tip",
                                "실행 중인 단일 도구가 이 시간을 넘기면 알림을 보내요.",
                            )),
                            unit_input_row(
                                Input::new(&st.inputs.stall_tool_min).into_any_element(),
                                100.0,
                                "분",
                                Some("0 = 비활성"),
                                palette,
                            ),
                            palette,
                        ),
                        setting_row_with_tip(
                            "정체 감지: 반복 횟수",
                            None,
                            Some((
                                "stall-repeat-count-tip",
                                "동일 명령 연속 반복 또는 동일 오류 반복 임계치예요.",
                            )),
                            unit_input_row(
                                Input::new(&st.inputs.stall_repeat_count).into_any_element(),
                                100.0,
                                "회",
                                Some("0 = 비활성"),
                                palette,
                            ),
                            palette,
                        ),
                        setting_row_with_tip(
                            "Asana 쓰기 허용",
                            None,
                            Some((
                                "asana-write-tip",
                                "끄면 채팅·티켓 에이전트가 Asana를 읽기 전용으로만 써요.",
                            )),
                            toggle_switch(
                                "global-asana-write-toggle",
                                asana_write,
                                if asana_write { "허용됨" } else { "읽기 전용" },
                                palette,
                                cx.listener(move |this, _, _, cx| {
                                    this.global_settings_state.draft.agent_asana_write = !asana_write;
                                    cx.notify();
                                }),
                            ),
                            palette,
                        ),
                    ],
                    cx,
                ))
                .child(render_role_agent_picker(
                    "review",
                    "리뷰",
                    "AI PR 리뷰 자동화가 쓰는 에이전트예요.",
                    shell,
                    cfg,
                    palette,
                    vec![
                        setting_row(
                            "동시 리뷰 PR 수",
                            None,
                            unit_input_row(
                                Input::new(&st.inputs.review_max_parallel).into_any_element(),
                                100.0,
                                "개",
                                Some("1–8"),
                                palette,
                            ),
                            palette,
                        ),
                        setting_row_with_tip(
                            "수정 왕복 한도",
                            None,
                            Some((
                                "review-max-rework-tip",
                                "레포별로 덮어쓸 수 있어요.",
                            )),
                            unit_input_row(
                                Input::new(&st.inputs.review_max_rework_rounds).into_any_element(),
                                100.0,
                                "회",
                                Some("0 = 제한 없음"),
                                palette,
                            ),
                            palette,
                        ),
                    ],
                    cx,
                ))
                .child(render_role_agent_picker(
                    "check",
                    "검사",
                    "배포 diff 요약, worktree 정리 판정, 정원사 등에 쓰는 에이전트와 tp check 설정이에요.",
                    shell,
                    cfg,
                    palette,
                    vec![
                        setting_row(
                            "검사 제한 시간",
                            None,
                            unit_input_row(
                                Input::new(&st.inputs.check_timeout_min).into_any_element(),
                                100.0,
                                "분",
                                None,
                                palette,
                            ),
                            palette,
                        ),
                        setting_row(
                            "동시 검사 PR 수",
                            None,
                            unit_input_row(
                                Input::new(&st.inputs.check_max_parallel).into_any_element(),
                                100.0,
                                "개",
                                None,
                                palette,
                            ),
                            palette,
                        ),
                    ],
                    cx,
                ))
                .child(render_role_agent_picker(
                    "chat",
                    "대화",
                    "프로젝트 채팅과 /btw 임시 대화의 기본 에이전트예요. 각 대화창에서 별도로 바꿀 수도 있어요.",
                    shell,
                    cfg,
                    palette,
                    Vec::new(),
                    cx,
                ))
                .child(render_agent_preview_card(
                    "global-agent-preview",
                    &st.agent_preview,
                    false,
                    st.draft
                        .work_agent_conf()
                        .filter(|c| c.is_pool_mode())
                        .map_or(0, |c| c.pool.len()),
                    false,
                    palette,
                    cx,
                ))
                .into_any_element()
        }
        (Some(_), GlobalSettingsSection::Skills) => render_skills_panel(shell, None, theme, cx),
        (Some(cfg), GlobalSettingsSection::Mcp) => {
            let mut repos: Vec<String> = cfg
                .config
                .repo
                .iter()
                .filter(|(_, r)| r.path.as_deref().is_some_and(|p| !p.is_empty()))
                .map(|(k, _)| k.clone())
                .collect();
            repos.sort();

            let mut card = section_card(
                "MCP 서버",
                Some("CLI 설정 파일에 바로 저장해요. 전역 서버는 다음 실행부터 적용돼요.".to_string()),
                Some(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("mcp-refresh")
                                .secondary()
                                .icon(IconName::RefreshCw)
                                .loading(st.mcp_loading)
                                .label("새로고침")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.load_mcp_servers(cx);
                                })),
                        )
                        .child(
                            Button::new("mcp-add-btn")
                                .primary()
                                .icon(IconName::Plus)
                                .label("서버 추가")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.global_settings_state.mcp_editor_action =
                                        Some("add".to_string());
                                    this.global_settings_state
                                        .inputs
                                        .mcp_name
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                    this.global_settings_state
                                        .inputs
                                        .mcp_json
                                        .update(cx, |s, cx| {
                                            s.set_value("{\n  \"url\": \"\"\n}", window, cx)
                                        });
                                    cx.notify();
                                })),
                        )
                        .into_any_element(),
                ),
                palette,
            );

            card = card.child(setting_row(
                "CLI",
                None,
                h_flex()
                    .gap_2()
                    .children(SKILL_AGENTS.iter().map(|(tid, label)| {
                        let selected = st.mcp_tool == *tid;
                        let val = (*tid).to_string();
                        let btn = Button::new(format!("mcp-tool-{tid}")).label(*label);
                        let btn = if selected { btn.primary() } else { btn.secondary() };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            this.global_settings_state.mcp_tool = val.clone();
                            this.global_settings_state.mcp_editor_action = None;
                            this.load_mcp_servers(cx);
                        }))
                    }))
                    .into_any_element(),
                palette,
            ));

            card = card.child(setting_row(
                "설정 범위",
                None,
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .child({
                        let btn = Button::new("mcp-scope-global").label("전역");
                        let btn = if st.mcp_repo.is_empty() {
                            btn.primary()
                        } else {
                            btn.secondary()
                        };
                        btn.on_click(cx.listener(|this, _, _, cx| {
                            this.global_settings_state.mcp_repo.clear();
                            this.load_mcp_servers(cx);
                        }))
                    })
                    .children(repos.into_iter().map(|r| {
                        let selected = st.mcp_repo == r;
                        let val = r.clone();
                        let btn = Button::new(format!("mcp-scope-{r}")).label(r);
                        let btn = if selected { btn.primary() } else { btn.secondary() };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            this.global_settings_state.mcp_repo = val.clone();
                            this.load_mcp_servers(cx);
                        }))
                    }))
                    .into_any_element(),
                palette,
            ));

            if let Some(err) = &st.mcp_error {
                card = card.child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.danger.s700)
                        .child(err.clone()),
                );
            }
            if let Some(msg) = &st.mcp_notice {
                card = card.child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.success.s700)
                        .child(msg.clone()),
                );
            }

            if let Some(action) = &st.mcp_editor_action {
                let act = action.clone();
                card = card.child(
                    v_flex()
                        .gap_2()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.grey.s50)
                        .p_4()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(if act == "add" {
                                    "MCP 서버 추가"
                                } else {
                                    "MCP 서버 수정"
                                }),
                        )
                        .child(Input::new(&st.inputs.mcp_name))
                        .child(Textarea::new(&st.inputs.mcp_json).h(px(120.0)))
                        .child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("mcp-submit")
                                        .primary()
                                        .loading(st.mcp_busy)
                                        .label("저장")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.submit_mcp_editor(&act, cx);
                                        })),
                                )
                                .child(
                                    Button::new("mcp-cancel")
                                        .secondary()
                                        .label("취소")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.global_settings_state.mcp_editor_action = None;
                                            cx.notify();
                                        })),
                                ),
                        ),
                );
            }

            if let Some(list) = &st.mcp_list {
                card = card.child(
                    div()
                        .font_family(theme.typography.mono_family.clone())
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(list.path.clone()),
                );
                if list.servers.is_empty() {
                    card = card.child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child("등록된 MCP 서버가 없어요."),
                    );
                } else {
                    card = card.child(v_flex().gap_1p5().children(list.servers.iter().enumerate().map(
                        |(i, srv)| {
                            let name_edit = srv.name.clone();
                            let name_del = srv.name.clone();
                            h_flex()
                                .flex_wrap()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .rounded_lg()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.grey.s50)
                                .px_3()
                                .py_2()
                                .child(
                                    h_flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_semibold()
                                                .text_color(palette.text_main)
                                                .child(srv.name.clone()),
                                        )
                                        .when_some(srv.transport.clone(), |row, t| {
                                            row.child(pill_badge(t, PillTone::Neutral, palette, None))
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .flex_wrap()
                                        .gap_2()
                                        .child(
                                            Button::new(format!("mcp-edit-{i}"))
                                                .secondary()
                                                .label("수정")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.global_settings_state.mcp_editor_action =
                                                        Some("edit".to_string());
                                                    this.global_settings_state
                                                        .inputs
                                                        .mcp_name
                                                        .update(cx, |s, cx| {
                                                            s.set_value(name_edit.clone(), window, cx)
                                                        });
                                                    this.global_settings_state
                                                        .inputs
                                                        .mcp_json
                                                        .update(cx, |s, cx| {
                                                            s.set_value("{}", window, cx)
                                                        });
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new(format!("mcp-del-{i}"))
                                                .secondary()
                                                .label("삭제")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.remove_mcp_server(&name_del, cx);
                                                })),
                                        ),
                                )
                        },
                    )));
                }
            }
            card.into_any_element()
        }
        (Some(_), GlobalSettingsSection::Git) => {
            let mut gh_issues: Vec<(String, String)> = st
                .draft
                .github_issues
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            gh_issues.sort_by(|a, b| a.0.cmp(&b.0));

            v_flex()
                .gap_4()
                .child(render_github_connect_card(shell, theme, cx))
                .child(
                    section_card(
                        "경로 · git",
                        Some("워크트리·클론 경로와 브랜치 접두어를 설정해요.".to_string()),
                        None,
                        palette,
                    )
                    .child(setting_row(
                        "git 사용자",
                        None,
                        Input::new(&st.inputs.git_user).into_any_element(),
                        palette,
                    ))
                    .child(setting_row(
                        "브랜치 접두어",
                        Some("예: tp/ → tp/crsc-349".to_string()),
                        Input::new(&st.inputs.branch_prefix).into_any_element(),
                        palette,
                    ))
                    .child(setting_row(
                        "워크트리 위치",
                        Some("<위치>/<레포>/<티켓>".to_string()),
                        Input::new(&st.inputs.worktree_root).into_any_element(),
                        palette,
                    ))
                    .child(setting_row(
                        "클론 위치",
                        Some("<위치>/<레포>".to_string()),
                        Input::new(&st.inputs.clone_root).into_any_element(),
                        palette,
                    )),
                )
                .child(
                    section_card(
                        "GitHub 이슈",
                        Some("여기 넣은 레포는 열린 이슈 전체를 티켓으로 가져와요.".to_string()),
                        None,
                        palette,
                    )
                    .children(gh_issues.into_iter().enumerate().map(|(i, (repo, prefix))| {
                        let r_del = repo.clone();
                        setting_row(
                            repo,
                            Some(format!("티켓 {}-<이슈 번호>", if prefix.is_empty() { "?" } else { &prefix })),
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .font_family(theme.typography.mono_family.clone())
                                        .text_sm()
                                        .text_color(palette.text_main)
                                        .child(if prefix.is_empty() {
                                            "(접두어 없음)".to_string()
                                        } else {
                                            prefix
                                        }),
                                )
                                .child(
                                    Button::new(format!("gh-issue-del-{i}"))
                                        .secondary()
                                        .label("삭제")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.global_settings_state
                                                .draft
                                                .github_issues
                                                .remove(&r_del);
                                            cx.notify();
                                        })),
                                )
                                .into_any_element(),
                            palette,
                        )
                    }))
                    .child(setting_row(
                        "레포 추가",
                        None,
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&st.inputs.gh_issue_repo)))
                            .child(div().w(px(120.0)).child(Input::new(&st.inputs.gh_issue_prefix)))
                            .child(
                                Button::new("gh-issue-add")
                                    .secondary()
                                    .icon(IconName::Plus)
                                    .label("추가")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let repo = this
                                            .global_settings_state
                                            .inputs
                                            .gh_issue_repo
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        let prefix = this
                                            .global_settings_state
                                            .inputs
                                            .gh_issue_prefix
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if !repo.is_empty() {
                                            this.global_settings_state
                                                .draft
                                                .github_issues
                                                .insert(repo, prefix);
                                            this.global_settings_state
                                                .inputs
                                                .gh_issue_repo
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.global_settings_state
                                                .inputs
                                                .gh_issue_prefix
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            cx.notify();
                                        }
                                    })),
                            )
                            .into_any_element(),
                        palette,
                    )),
                )
                .into_any_element()
        }
        (Some(cfg), GlobalSettingsSection::Asana) => {
            let mut hidden: Vec<(String, String)> = st
                .draft
                .hidden_projects
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            hidden.sort_by(|(ga, na), (gb, nb)| {
                na.to_lowercase()
                    .cmp(&nb.to_lowercase())
                    .then_with(|| ga.cmp(gb))
            });
            let hide_query = st.inputs.hide_project_filter.read(cx).value().to_string();
            let total_hideable = hideable_project_candidates(&cfg.projects, &st.draft.hidden_projects, "").len();
            let available_to_hide = hideable_project_candidates(
                &cfg.projects,
                &st.draft.hidden_projects,
                &hide_query,
            );

            v_flex()
                .gap_4()
                .child(render_asana_connect_card(shell, theme, cx))
                .child(
                    section_card(
                        "태그",
                        Some("어떤 Asana 티켓을 가져올지 정해요.".to_string()),
                        None,
                        palette,
                    )
                    .child(setting_row(
                        "Asana 태그",
                        Some("이 태그가 붙은 티켓만 투입해요.".to_string()),
                        Input::new(&st.inputs.asana_tag).into_any_element(),
                        palette,
                    ))
                    .child(setting_row(
                        "마일스톤 태그",
                        Some("부모 태스크에 달면 하위작업이 마일스톤 브랜치로 모여요.".to_string()),
                        Input::new(&st.inputs.milestone_tag).into_any_element(),
                        palette,
                    )),
                )
                .child(
                    section_card(
                        "숨김 프로젝트",
                        Some("숨긴 Asana 프로젝트는 동기화하지 않아요.".to_string()),
                        None,
                        palette,
                    )
                    .child(if hidden.is_empty() {
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child("숨긴 프로젝트가 없어요.")
                            .into_any_element()
                    } else {
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .children(hidden.into_iter().enumerate().map(|(i, (gid, name))| {
                                let g_rm = gid.clone();
                                Button::new(format!("asana-unhide-{i}"))
                                    .secondary()
                                    .small()
                                    .label(format!("{} ×", if name.is_empty() { gid } else { name }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.global_settings_state
                                            .draft
                                            .hidden_projects
                                            .remove(&g_rm);
                                        cx.notify();
                                    }))
                            }))
                            .into_any_element()
                    })
                    .when(total_hideable > 0, |card| {
                        let shown_count = available_to_hide.len();
                        card.child(setting_row(
                            "프로젝트 숨기기",
                            Some(format!("표시 {shown_count} / 전체 {total_hideable}개")),
                            v_flex()
                                .gap_2()
                                .child(Input::new(&st.inputs.hide_project_filter))
                                .child(if available_to_hide.is_empty() {
                                    div()
                                        .text_size(text_secondary_size())
                                        .text_color(palette.text_muted)
                                        .child("검색 결과가 없어요.")
                                        .into_any_element()
                                } else {
                                    v_flex()
                                        .id("asana-hide-candidates-scroll")
                                        .max_h(px(180.0))
                                        .overflow_y_scrollbar()
                                        .rounded_lg()
                                        .border_1()
                                        .border_color(palette.border)
                                        .bg(palette.grey.s50)
                                        .p_2()
                                        .child(
                                            h_flex()
                                                .gap_1p5()
                                                .flex_wrap()
                                                .children(available_to_hide.into_iter().enumerate().map(
                                                    |(i, (gid, name))| {
                                                        let g_add = gid.clone();
                                                        let n_add = name.clone();
                                                        Button::new(format!("asana-hide-add-{i}"))
                                                            .secondary()
                                                            .small()
                                                            .label(format!("+ {name}"))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.global_settings_state
                                                                    .draft
                                                                    .hidden_projects
                                                                    .insert(g_add.clone(), n_add.clone());
                                                                cx.notify();
                                                            }))
                                                    },
                                                )),
                                        )
                                        .into_any_element()
                                })
                                .into_any_element(),
                            palette,
                        ))
                    }),
                )
                .into_any_element()
        }
        (Some(_), GlobalSettingsSection::Notion) => {
            let mut card = section_card(
                "Notion 계정 연결",
                Some("회사·개인 Notion 계정을 각각 연결하고 프로젝트 티켓 출처로 쓸 수 있어요.".to_string()),
                Some(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("notion-acc-refresh")
                                .secondary()
                                .icon(IconName::RefreshCw)
                                .loading(st.notion_loading)
                                .label("새로고침")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.load_notion_accounts(cx);
                                })),
                        )
                        .when(
                            st.notion_accounts
                                .as_ref()
                                .is_some_and(|a| a.configured && a.admin),
                            |row| {
                                row.child(
                                    Button::new("notion-connect-btn")
                                        .primary()
                                        .loading(st.notion_busy)
                                        .icon(IconName::ExternalLink)
                                        .label("Notion으로 로그인")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.start_notion_oauth(cx);
                                        })),
                                )
                            },
                        )
                        .into_any_element(),
                ),
                palette,
            );

            if let Some(err) = &st.notion_error {
                card = card.child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.danger.s700)
                        .child(err.clone()),
                );
            }
            match &st.notion_accounts {
                None => {
                    card = card.child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child("연결 계정을 불러오는 중…"),
                    );
                }
                Some(acc) => {
                    if acc.connections.is_empty() {
                        card = card.child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child("연결된 Notion 계정이 없어요."),
                        );
                    } else {
                        card = card.child(v_flex().gap_1p5().children(acc.connections.iter().map(
                            |c| {
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(palette.border)
                                    .bg(palette.grey.s50)
                                    .px_3()
                                    .py_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(palette.text_main)
                                            .child(c.user_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(text_secondary_size())
                                            .text_color(palette.text_muted)
                                            .child(c.workspace_name.clone()),
                                    )
                            },
                        )));
                    }
                    if !acc.configured {
                        card = card.child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child("서버에 Notion OAuth 앱이 등록되어 있지 않아요. tp guide ticket을 참고하세요."),
                        );
                    }
                }
            }
            card.into_any_element()
        }
        (Some(_), GlobalSettingsSection::Release) => section_card(
            "배포 열차",
            Some("정한 요일과 시각에 staging을 프로덕션으로 내보내요.".to_string()),
            None,
            palette,
        )
        .child(setting_row(
            "요일",
            None,
            h_flex()
                .gap_1p5()
                .flex_wrap()
                .children(WEEKDAY_NAMES.iter().enumerate().map(|(i, label)| {
                    let day = i as u8;
                    let active = st.draft.release.weekdays.contains(&day);
                    let btn = Button::new(format!("release-day-{i}")).label(*label);
                    let btn = if active { btn.primary() } else { btn.secondary() };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        let w = &mut this.global_settings_state.draft.release.weekdays;
                        if let Some(pos) = w.iter().position(|&d| d == day) {
                            w.remove(pos);
                        } else {
                            w.push(day);
                            w.sort();
                        }
                        cx.notify();
                    }))
                }))
                .into_any_element(),
            palette,
        ))
        .child(setting_row(
            "시작 시각",
            Some("HH:MM".to_string()),
            div().w(px(140.0)).child(Input::new(&st.inputs.release_at)).into_any_element(),
            palette,
        ))
        .child(setting_row_with_tip(
            "출발 창",
            None,
            Some((
                "release-window-tip",
                "시작 시각부터 이 시간 안에만 배포 열차가 출발해요.",
            )),
            unit_input_row(
                Input::new(&st.inputs.release_window_min).into_any_element(),
                100.0,
                "분",
                None,
                palette,
            ),
            palette,
        ))
        .child(setting_row(
            "시간대",
            None,
            Input::new(&st.inputs.release_timezone).into_any_element(),
            palette,
        ))
        .child(setting_row(
            "staging 브랜치",
            None,
            Input::new(&st.inputs.release_staging_branch).into_any_element(),
            palette,
        ))
        .child(setting_row(
            "main 브랜치",
            None,
            Input::new(&st.inputs.release_main_branch).into_any_element(),
            palette,
        ))
        .child(setting_row_with_tip(
            "배포 확인 제한 시간",
            None,
            Some((
                "deploy-timeout-tip",
                "열차와 배포 페이지에서 요청한 배포 둘 다 머지와 프로덕션 반영을 이 시간까지 기다려요.",
            )),
            unit_input_row(
                Input::new(&st.inputs.deploy_timeout_min).into_any_element(),
                100.0,
                "분",
                Some("5–240"),
                palette,
            ),
            palette,
        ))
        .into_any_element(),
        (Some(_), GlobalSettingsSection::Garden) => {
            let enabled = st.draft.garden.enabled;
            section_card(
                "코드베이스 정원사 (Gardener)",
                None,
                None,
                palette,
            )
            .child(setting_row_with_tip(
                "정원사 자동화 활성화",
                None,
                Some((
                    "global-garden-tip",
                    "켜면 각 레포 설정에서 개별적으로 켠 레포만 주기적으로 분석해 구조적 강제 장치 도입 티켓을 발행해요.",
                )),
                toggle_switch(
                    "global-garden-toggle",
                    enabled,
                    if enabled { "켜짐" } else { "꺼짐" },
                    palette,
                    cx.listener(move |this, _, _, cx| {
                        this.global_settings_state.draft.garden.enabled = !enabled;
                        cx.notify();
                    }),
                ),
                palette,
            ))
            .into_any_element()
        }
        (Some(cfg), GlobalSettingsSection::Advanced) => {
            let auto_upd = st.draft.update.auto;
            let cors_list = st.draft.cors_origins.clone();
            v_flex()
                .gap_4()
                .child(
                    section_card("사용자", None, None, palette).child(setting_row_with_tip(
                        "사용자 이름",
                        None,
                        Some((
                            "owner-name-tip",
                            "에이전트 프롬프트에서 이 이름으로 불러요 (기본값 the user).",
                        )),
                        Input::new(&st.inputs.owner_name).into_any_element(),
                        palette,
                    )),
                )
                .child(
                    section_card(
                        "서버 업데이트 설정",
                        None,
                        None,
                        palette,
                    )
                    .child(setting_row_with_tip(
                        "새 릴리즈 자동 적용",
                        None,
                        Some((
                            "update-auto-tip",
                            "tick이 새 릴리즈를 찾으면 tp update를 자동 실행해요.",
                        )),
                        toggle_switch(
                            "global-update-auto",
                            auto_upd,
                            if auto_upd { "켜짐" } else { "꺼짐" },
                            palette,
                            cx.listener(move |this, _, _, cx| {
                                this.global_settings_state.draft.update.auto = !auto_upd;
                                cx.notify();
                            }),
                        ),
                        palette,
                    ))
                    .child(setting_row_with_tip(
                        "확인 주기",
                        None,
                        Some((
                            "update-check-min-tip",
                            "새 릴리즈 태그를 이 주기로 확인해요.",
                        )),
                        unit_input_row(
                            Input::new(&st.inputs.update_check_min).into_any_element(),
                            100.0,
                            "분",
                            Some("10 이상"),
                            palette,
                        ),
                        palette,
                    ))
                    .child(render_server_update_card(shell, theme, cx)),
                )
                .child(render_app_update_card(shell, theme, cx))
                .child(
                    section_card(
                        "설정 내보내기",
                        Some(format!(
                            "자동 백업: {}개 · {}",
                            cfg.backups.count, cfg.backups.dir
                        )),
                        None,
                        palette,
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Button::new("global-config-export")
                                    .secondary()
                                    .label("JSON 내보내기 (클립보드 복사)")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.export_global_config_to_clipboard(cx);
                                    })),
                            )
                            .when_some(st.export_notice.clone(), |row, msg| {
                                row.child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .text_color(palette.success.s700)
                                        .child(msg),
                                )
                            }),
                    ),
                )
                .child(render_mode_card(shell, theme, cx))
                .child(render_lan_and_cors_card(shell, &cors_list, theme, cx))
                .into_any_element()
        }
    };

    let active_pending = if st.save_flow.has_active_pending()
        && let Some(cfg) = &st.config
    {
        let draft = st.effective_draft(cx);
        let d_val = serde_json::to_value(&draft).unwrap_or_default();
        let o_val = serde_json::to_value(&cfg.config.global).unwrap_or_default();
        let current_diff = diff_json_object(&d_val, &o_val);
        st.save_flow.active_pending_changes("global", &current_diff)
    } else {
        None
    };

    let save_bar = render_save_bar(
        "global-settings",
        dirty,
        &st.save_flow,
        active_pending,
        palette,
        theme.typography.mono_family.as_ref(),
        |this, window, cx| this.reset_global_settings_draft(window, cx),
        |this, _, cx| this.validate_global_settings(cx),
        |this, _, cx| this.confirm_save_global_settings(cx),
        |this, _, cx| this.cancel_global_settings_confirm(cx),
        cx,
    );

    v_flex()
        .flex_1()
        .size_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .child(
            h_flex()
                .flex_shrink_0()
                .justify_between()
                .items_center()
                .border_b_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .px_6()
                .py_3p5()
                .child(
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .child(
                            div()
                                .text_lg()
                                .font_bold()
                                .text_color(palette.text_main)
                                .child("전역 설정"),
                        )
                        .when_some(profile, |row, p| {
                            row.child(server_color_badge(p.display_name(), p.color, palette))
                        }),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("settings-open-start")
                                .ghost()
                                .small()
                                .label("시작하기")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_start(cx);
                                })),
                        ),
                ),
        )
        .child(
            h_flex()
                .items_stretch()
                .flex_1()
                .size_full()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .child(left_nav)
                .child(
                    v_flex()
                        .id("settings-view-scroll")
                        .flex_1()
                        .h_full()
                        .min_h_0()
                        .min_w_0()
                        .overflow_y_scrollbar()
                        .p_6()
                        .child(v_flex().w_full().max_w(rems(52.)).mx_auto().child(section_body)),
                ),
        )
        .when_some(save_bar, |col, bar| col.child(bar))
        .into_any_element()
}

fn render_mode_card(
    shell: &DesktopShell,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let st = &shell.global_settings_state;
    let mut card = section_card(
        "실행 방식",
        Some("호스트 직접 설치(launchd/systemd)와 Docker 사이를 전환해요.".to_string()),
        Some(
            Button::new("mode-refresh")
                .secondary()
                .icon(IconName::RefreshCw)
                .label("다시 점검")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.load_mode_info(cx);
                }))
                .into_any_element(),
        ),
        palette,
    );

    if let Some(err) = &st.mode_error {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err.clone()),
        );
    }

    if let Some(info) = &st.mode_info {
        let cur_label = match info.current.as_str() {
            "macos" => "macOS 직접",
            "linux" => "Linux 직접",
            "docker" => "Docker",
            other => other,
        };
        card = card.child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().text_sm().text_color(palette.text_muted).child("현재 방식:"))
                .child(pill_badge(
                    cur_label,
                    if info.current == "docker" {
                        PillTone::Info
                    } else {
                        PillTone::Neutral
                    },
                    palette,
                    None,
                )),
        );
        if let Some(cmd) = &info.command {
            card = card.child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.grey.s50)
                    .p_3()
                    .font_family(theme.typography.mono_family.clone())
                    .text_xs()
                    .text_color(palette.text_main)
                    .child(cmd.clone()),
            );
        }
        if let Some(checks) = &info.checks {
            card = card.child(v_flex().gap_1().children(checks.iter().map(|c| {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(pill_badge(
                        if c.ok { "통과" } else { "실패" },
                        if c.ok {
                            PillTone::Success
                        } else {
                            PillTone::Danger
                        },
                        palette,
                        None,
                    ))
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_main)
                            .child(format!("{} — {}", c.title, c.detail)),
                    )
            })));
        }
        if info.command.is_none() {
            let target = if info.current == "docker" {
                "host"
            } else {
                "docker"
            };
            let t_prev = target.to_string();
            let t_start = target.to_string();
            let all_ok = info
                .checks
                .as_ref()
                .map(|c| c.iter().all(|x| x.ok))
                .unwrap_or(true);
            if target == "docker" {
                card = card.child(setting_row(
                    "관리자 GitHub 아이디",
                    Some("TP_ADMINS (쉼표 구분)".to_string()),
                    Input::new(&st.inputs.mode_admins).into_any_element(),
                    palette,
                ));
            }
            card = card.child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("mode-preview-btn")
                            .secondary()
                            .disabled(st.mode_busy || (target == "docker" && !all_ok))
                            .label("미리보기")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.preview_mode_switch_action(&t_prev, cx);
                            })),
                    )
                    .when(st.mode_preview.as_ref().is_some_and(|p| p.ok), |row| {
                        row.child(
                            Button::new("mode-start-btn")
                                .primary()
                                .disabled(st.mode_busy)
                                .label(if target == "docker" {
                                    "Docker로 전환"
                                } else {
                                    "호스트로 전환"
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.start_mode_switch_action(&t_start, cx);
                                })),
                        )
                    }),
            );
            if let Some(prev) = &st.mode_preview {
                card = card.child(
                    div()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.grey.s50)
                        .p_3()
                        .font_family(theme.typography.mono_family.clone())
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(prev.text.clone()),
                );
            }
            if !st.mode_log.is_empty() {
                card = card.child(
                    div()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.grey.s50)
                        .p_3()
                        .font_family(theme.typography.mono_family.clone())
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(st.mode_log.join("\n")),
                );
            }
        }
    } else {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("실행 방식 정보를 불러오는 중…"),
        );
    }

    card.into_any_element()
}

fn render_lan_and_cors_card(
    shell: &DesktopShell,
    cors_list: &[String],
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let st = &shell.global_settings_state;
    let mut card = section_card(
        "로컬망 공유 · CORS 허용 Origin",
        Some("같은 망의 팀원 공유, 활성 세션 종료, 원격 브라우저/PWA용 CORS 허용 Origin을 관리해요.".to_string()),
        Some(
            Button::new("lan-refresh")
                .secondary()
                .icon(IconName::RefreshCw)
                .label("새로고침")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.load_lan_and_tunnel(cx);
                }))
                .into_any_element(),
        ),
        palette,
    );

    if let Some(lan) = &st.lan_status {
        card = card.child(
            h_flex()
                .gap_2()
                .items_center()
                .child(pill_badge(
                    if lan.enabled { "공유 켜짐" } else { "공유 꺼짐" },
                    if lan.enabled {
                        PillTone::Warning
                    } else {
                        PillTone::Neutral
                    },
                    palette,
                    None,
                ))
                .when_some(lan.address.clone(), |row, addr| {
                    row.child(
                        div()
                            .font_family(theme.typography.mono_family.clone())
                            .text_xs()
                            .text_color(palette.text_main)
                            .child(addr),
                    )
                }),
        );
        if !lan.docker && lan.local {
            card = card.child(setting_row(
                "허용할 GitHub 조직",
                None,
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&st.inputs.lan_org)))
                    .child(toggle_switch_disabled(
                        "lan-toggle-share",
                        lan.enabled,
                        st.lan_busy,
                        if lan.enabled { "공유 켜짐" } else { "공유 꺼짐" },
                        palette,
                        cx.listener({
                            let next = !lan.enabled;
                            move |this, _, _, cx| {
                                this.save_lan_share(next, cx);
                            }
                        }),
                    ))
                    .into_any_element(),
                palette,
            ));
        }
        if let Some(msg) = &st.lan_msg {
            card = card.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.success.s700)
                    .child(msg.clone()),
            );
        }
        if let Some(err) = &st.lan_error {
            card = card.child(
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.danger.s700)
                    .child(err.clone()),
            );
        }
        card = card.child(setting_row(
            format!("로그인 세션 ({}개)", lan.sessions.len()),
            None,
            if lan.sessions.is_empty() {
                div()
                    .text_size(text_secondary_size())
                    .text_color(palette.text_muted)
                    .child("활성 세션이 없어요.")
                    .into_any_element()
            } else {
                v_flex()
                    .gap_1p5()
                    .children(lan.sessions.iter().map(|s| {
                        let sid = s.id;
                        h_flex()
                            .justify_between()
                            .items_center()
                            .rounded_lg()
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.grey.s50)
                            .px_3()
                            .py_1p5()
                            .child(
                                div()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.text_main)
                                    .child(format!(
                                        "{} · {} · 마지막 {}",
                                        s.login,
                                        s.ip,
                                        format_relative_time(&s.last_seen)
                                    )),
                            )
                            .when(lan.local, |row| {
                                row.child(
                                    Button::new(format!("lan-kick-{sid}"))
                                        .secondary()
                                        .label("종료")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.kick_lan_session(sid, cx);
                                        })),
                                )
                            })
                    }))
                    .into_any_element()
            },
            palette,
        ));
    }

    if let Some(t) = &st.tunnel {
        let on = t.running && t.connections > 0;
        card = card.child(setting_row(
            "외부 공개 (Tunnel)",
            None,
            h_flex()
                .gap_2()
                .items_center()
                .child(pill_badge(
                    if on {
                        format!("연결됨 ({})", t.connections)
                    } else if t.running {
                        "연결 안 됨".to_string()
                    } else {
                        "꺼짐".to_string()
                    },
                    if on {
                        PillTone::Success
                    } else {
                        PillTone::Neutral
                    },
                    palette,
                    None,
                ))
                .when_some(t.public_url.clone(), |row, u| {
                    row.child(
                        div()
                            .font_family(theme.typography.mono_family.clone())
                            .text_xs()
                            .text_color(palette.text_main)
                            .child(u),
                    )
                })
                .into_any_element(),
            palette,
        ));
    }

    // CORS allowed origins (global.cors_origins)
    card = card.child(setting_row(
        "CORS 허용 Origin",
        Some("원격 웹/PWA에서 이 서버에 접속할 때 허용할 Origin 목록이에요 (global.cors_origins).".to_string()),
        v_flex()
            .gap_2()
            .when(!cors_list.is_empty(), |col| {
                col.child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .children(cors_list.iter().enumerate().map(|(i, origin)| {
                            let o_rm = origin.clone();
                            Button::new(format!("cors-rm-{i}"))
                                .secondary()
                                .small()
                                .label(format!("{origin} ×"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.global_settings_state
                                        .draft
                                        .cors_origins
                                        .retain(|x| x != &o_rm);
                                    this.global_settings_state.cors_error = None;
                                    cx.notify();
                                }))
                        })),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().child(Input::new(&st.inputs.cors_origin_add)))
                    .child(
                        Button::new("cors-add")
                            .secondary()
                            .icon(IconName::Plus)
                            .label("추가")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let raw = this
                                    .global_settings_state
                                    .inputs
                                    .cors_origin_add
                                    .read(cx)
                                    .value()
                                    .to_string();
                                match tp_core::normalize_cors_origin_input(&raw) {
                                    Ok(norm) => {
                                        if !this
                                            .global_settings_state
                                            .draft
                                            .cors_origins
                                            .contains(&norm)
                                        {
                                            this.global_settings_state
                                                .draft
                                                .cors_origins
                                                .push(norm);
                                        }
                                        this.global_settings_state.cors_error = None;
                                        this.global_settings_state
                                            .inputs
                                            .cors_origin_add
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    Err(e) => {
                                        this.global_settings_state.cors_error = Some(e);
                                    }
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when_some(st.cors_error.clone(), |col, err| {
                col.child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.danger.s700)
                        .child(err),
                )
            })
            .into_any_element(),
        palette,
    ));

    card.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_agent_mode_toggle_seeds_and_preserves_pool() {
        let mut conf = AgentConf {
            tool: Some("claude".to_string()),
            model: Some("opus".to_string()),
            effort: Some("high".to_string()),
            ultracode: Some(true),
            ..AgentConf::default()
        };

        // Switching single -> pool seeds current single entry (keeping claude ultracode).
        switch_role_agent_mode(&mut conf, AGENT_MODE_POOL, "codex");
        assert!(conf.is_pool_mode());
        assert_eq!(conf.pool.len(), 1);
        assert_eq!(conf.pool[0].tool, "claude");
        assert_eq!(conf.pool[0].model.as_deref(), Some("opus"));
        assert_eq!(conf.pool[0].effort.as_deref(), Some("high"));
        assert_eq!(conf.pool[0].ultracode, Some(true));

        // Add another item, then toggle pool -> single: pool is preserved.
        let allowed = vec!["claude".to_string(), "codex".to_string(), "agy".to_string()];
        append_default_pool_entry(&mut conf, &allowed, "claude");
        assert_eq!(conf.pool.len(), 2);
        assert_eq!(conf.pool[1].tool, "codex");

        switch_role_agent_mode(&mut conf, AGENT_MODE_SINGLE, "codex");
        assert!(!conf.is_pool_mode());
        assert_eq!(conf.mode.as_deref(), Some(AGENT_MODE_SINGLE));
        assert_eq!(conf.pool.len(), 2);

        // Switching back to pool preserves existing entries without re-seeding.
        switch_role_agent_mode(&mut conf, AGENT_MODE_POOL, "codex");
        assert_eq!(conf.pool.len(), 2);

        // Clearing pool and switching back to single drops mode=None (legacy clean).
        remove_pool_entry(&mut conf, 1);
        remove_pool_entry(&mut conf, 0);
        remove_pool_entry(&mut conf, 99); // out of bounds is a safe no-op
        assert!(conf.pool.is_empty());
        switch_role_agent_mode(&mut conf, AGENT_MODE_SINGLE, "codex");
        assert_eq!(conf.mode, None);

        // No-op click on active single mode does not insert an empty role entry.
        let orig = std::collections::HashMap::new();
        let mut draft_agents = std::collections::HashMap::new();
        apply_role_agent_mode_change(&mut draft_agents, &orig, "work", AGENT_MODE_SINGLE, "codex");
        assert!(!draft_agents.contains_key("work"));

        // Toggling single -> pool -> remove seeded -> single removes empty key if absent originally.
        apply_role_agent_mode_change(&mut draft_agents, &orig, "work", AGENT_MODE_POOL, "codex");
        assert!(draft_agents["work"].is_pool_mode());
        remove_pool_entry(draft_agents.get_mut("work").unwrap(), 0);
        apply_role_agent_mode_change(&mut draft_agents, &orig, "work", AGENT_MODE_SINGLE, "codex");
        assert!(!draft_agents.contains_key("work"));

        // If original explicitly had mode: "single" with empty pool, round-trip preserves it.
        let mut orig_single = std::collections::HashMap::new();
        orig_single.insert(
            "work".to_string(),
            AgentConf {
                tool: Some("claude".to_string()),
                mode: Some(AGENT_MODE_SINGLE.to_string()),
                ..AgentConf::default()
            },
        );
        let mut draft_single = orig_single.clone();
        apply_role_agent_mode_change(&mut draft_single, &orig_single, "work", AGENT_MODE_POOL, "codex");
        remove_pool_entry(draft_single.get_mut("work").unwrap(), 0);
        apply_role_agent_mode_change(&mut draft_single, &orig_single, "work", AGENT_MODE_SINGLE, "codex");
        assert_eq!(draft_single["work"].mode.as_deref(), Some(AGENT_MODE_SINGLE));
    }

    #[test]
    fn pool_entry_mutators_reset_incompatible_fields() {
        let mut entry = AgentPoolEntry {
            tool: "claude".to_string(),
            model: Some("opus".to_string()),
            effort: Some("high".to_string()),
            ultracode: Some(true),
        };

        // Model change keeps compatible effort and drops incompatible effort.
        set_pool_entry_model(
            &mut entry,
            Some("sonnet".to_string()),
            &["low".to_string(), "high".to_string()],
        );
        assert_eq!(entry.effort.as_deref(), Some("high"));

        set_pool_entry_model(
            &mut entry,
            Some("haiku".to_string()),
            &["low".to_string(), "medium".to_string()],
        );
        assert_eq!(entry.effort, None);

        // Tool change clears model, effort, and ultracode.
        entry.effort = Some("medium".to_string());
        set_pool_entry_tool(&mut entry, "codex".to_string());
        assert_eq!(entry.tool, "codex");
        assert_eq!(entry.model, None);
        assert_eq!(entry.effort, None);
        assert_eq!(entry.ultracode, None);

        // Ultracode toggle is ignored on non-claude tools and toggles Some(true)/None on claude.
        toggle_pool_entry_ultracode(&mut entry);
        assert_eq!(entry.ultracode, None);

        set_pool_entry_tool(&mut entry, "claude".to_string());
        toggle_pool_entry_ultracode(&mut entry);
        assert_eq!(entry.ultracode, Some(true));
        toggle_pool_entry_ultracode(&mut entry);
        assert_eq!(entry.ultracode, None);
    }

    #[test]
    fn agent_preview_state_ignores_stale_responses_and_resets() {
        let mut st = AgentPreviewState::default();
        let t1 = st.begin();
        assert!(st.loading);
        let t2 = st.begin();

        // Stale response for t1 is ignored.
        assert!(!st.finish(t1, Err("stale".to_string())));
        assert!(st.loading);
        assert!(st.error.is_none());

        // Latest response for t2 succeeds and clears loading.
        let resp = AgentPreviewResponse::default();
        assert!(st.finish(t2, Ok(resp.clone())));
        assert!(!st.loading);
        assert_eq!(st.response, Some(resp));
        assert!(st.error.is_none());

        // Reset (e.g. profile switch) clears response, error, selected role, and in-flight slot.
        st.selected_role = Some("work".to_string());
        let t3 = st.begin();
        st.reset();
        assert!(!st.loading);
        assert!(st.response.is_none());
        assert!(st.error.is_none());
        assert!(st.selected_role.is_none());
        assert!(!st.finish(t3, Ok(AgentPreviewResponse::default())));
    }
}
