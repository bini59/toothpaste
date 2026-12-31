use crate::settings_view::{
    AgentPreviewState, render_agent_preview_card, render_save_bar, render_skills_panel,
    section_card, setting_row, setting_row_with_tip,
};
use crate::shell::DesktopShell;
use crate::theme::{TpPalette, TpTheme};
use crate::ui::{
    AgentPriorityTier, PillTone, SegmentedOption, agent_priority_chips, pill_badge,
    segmented_control, text_badge_size, text_secondary_size, toggle_switch, toggle_switch_disabled,
    unit_input_row,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, IconName, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use tp_core::{
    AgentConf, CheckCmd, ConfigRepoInfo, ConfigSaveFlow, ConfigState, GardenInterval, GardenMode,
    GlobalConf, NotionChoice, NotionFilters, NotionPreview, NotionProperty, Project, ProjectConf,
    ProjectRepoEntry, RepoConf, RepoDeployProd, RepoDeployRule, RepoDeployStaging, RepoDevConf,
    RepoGardenConf, project_repo_add_candidates, repo_dependency_candidates, serialize_repo_draft,
    validate_notion_filters,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckMode {
    None,
    Local,
    Ci,
}

pub fn derive_check_mode(ci: bool, checks: &[CheckCmd]) -> CheckMode {
    if ci {
        CheckMode::Ci
    } else if checks.iter().any(|c| !c.off.unwrap_or(false)) {
        CheckMode::Local
    } else {
        CheckMode::None
    }
}

fn is_blank_check(c: &CheckCmd) -> bool {
    c.name.trim().is_empty()
        && c.cmd.trim().is_empty()
        && c.dir.as_deref().unwrap_or("").trim().is_empty()
        && c.reason.as_deref().unwrap_or("").trim().is_empty()
}

/// Apply mutually exclusive check mode while preserving configured local check commands.
pub fn apply_check_mode(draft: &mut RepoConf, next: CheckMode, prefer_local: &mut bool) {
    match next {
        CheckMode::Ci => {
            *prefer_local = false;
            draft.ci = true;
            draft.checks.retain(|c| !is_blank_check(c));
            for c in &mut draft.checks {
                if !c.off.unwrap_or(false) {
                    c.off = Some(true);
                }
            }
        }
        CheckMode::Local => {
            *prefer_local = true;
            draft.ci = false;
        }
        CheckMode::None => {
            *prefer_local = false;
            draft.ci = false;
            draft.checks.retain(|c| !is_blank_check(c));
            for c in &mut draft.checks {
                if !c.off.unwrap_or(false) {
                    c.off = Some(true);
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectSettingsSection {
    #[default]
    General,
    Repos,
    Source,
    Delete,
    RepoBasics,
    RepoAgent,
    RepoSkills,
    RepoChecks,
    RepoReview,
    RepoGarden,
    RepoDeploy,
}

impl ProjectSettingsSection {
    pub const PROJECT_SECTIONS: [Self; 3] = [Self::General, Self::Repos, Self::Source];
    pub const REPO_SECTIONS: [Self; 7] = [
        Self::RepoBasics,
        Self::RepoAgent,
        Self::RepoSkills,
        Self::RepoChecks,
        Self::RepoReview,
        Self::RepoGarden,
        Self::RepoDeploy,
    ];

    pub fn is_repo_section(self) -> bool {
        matches!(
            self,
            Self::RepoBasics
                | Self::RepoAgent
                | Self::RepoSkills
                | Self::RepoChecks
                | Self::RepoReview
                | Self::RepoGarden
                | Self::RepoDeploy
        )
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Repos => "repos",
            Self::Source => "source",
            Self::Delete => "delete",
            Self::RepoBasics => "basics",
            Self::RepoAgent => "agent",
            Self::RepoSkills => "skills",
            Self::RepoChecks => "checks",
            Self::RepoReview => "review",
            Self::RepoGarden => "garden",
            Self::RepoDeploy => "deploy",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "일반",
            Self::Repos => "레포",
            Self::Source => "티켓 출처",
            Self::Delete => "프로젝트 삭제",
            Self::RepoBasics => "기본",
            Self::RepoAgent => "에이전트",
            Self::RepoSkills => "스킬",
            Self::RepoChecks => "검사",
            Self::RepoReview => "리뷰",
            Self::RepoGarden => "정원사",
            Self::RepoDeploy => "배포",
        }
    }
}

pub struct ProjectSettingsInputs {
    pub project_name: Entity<InputState>,
    pub notion_contains_text: Entity<InputState>,
    pub repo_path: Entity<InputState>,
    pub repo_github: Entity<InputState>,
    pub repo_description: Entity<InputState>,
    pub repo_worktree_base: Entity<InputState>,
    pub repo_setup: Entity<TextareaState>,
    pub repo_dev_cmd: Entity<InputState>,
    pub repo_dev_port: Entity<InputState>,
    pub repo_instructions: Entity<TextareaState>,
    pub repo_rework_rounds: Entity<InputState>,
    pub check_name: Entity<InputState>,
    pub check_cmd: Entity<InputState>,
    pub check_dir: Entity<InputState>,
    pub deploy_staging_branch: Entity<InputState>,
    pub deploy_staging_pipeline: Entity<InputState>,
    pub deploy_via: Entity<InputState>,
    pub deploy_prod_branch: Entity<InputState>,
    pub deploy_prod_verify: Entity<InputState>,
    pub deploy_preview_label: Entity<InputState>,
    pub deploy_note: Entity<TextareaState>,
    pub garden_max_prs: Entity<InputState>,
    pub garden_min_occ: Entity<InputState>,
    pub garden_min_merged: Entity<InputState>,
    pub project_repo_filter: Entity<InputState>,
    pub repo_dep_filter: Entity<InputState>,
}

impl ProjectSettingsInputs {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            project_name: cx.new(|cx| InputState::new(window, cx).placeholder("프로젝트 이름")),
            notion_contains_text: cx.new(|cx| InputState::new(window, cx).placeholder("예: TP-")),
            repo_path: cx.new(|cx| InputState::new(window, cx).placeholder("~/repo/path")),
            repo_github: cx.new(|cx| InputState::new(window, cx).placeholder("owner/name")),
            repo_description: cx.new(|cx| InputState::new(window, cx).placeholder("레포 설명")),
            repo_worktree_base: cx
                .new(|cx| InputState::new(window, cx).placeholder("비우면 staging 또는 기본 브랜치")),
            repo_setup: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("pnpm install\ncp $TP_ROOT_PATH/.env $TP_WORKTREE_PATH/.env")
            }),
            repo_dev_cmd: cx
                .new(|cx| InputState::new(window, cx).placeholder("pnpm dev --port {port}")),
            repo_dev_port: cx.new(|cx| InputState::new(window, cx).placeholder("5173")),
            repo_instructions: cx.new(|cx| {
                TextareaState::new(window, cx).placeholder("이 레포 전용 에이전트 추가 지침")
            }),
            repo_rework_rounds: cx
                .new(|cx| InputState::new(window, cx).placeholder("비우면 전역 설정 따름")),
            check_name: cx.new(|cx| InputState::new(window, cx).placeholder("이름 (예: test)")),
            check_cmd: cx
                .new(|cx| InputState::new(window, cx).placeholder("명령 (예: pytest)")),
            check_dir: cx.new(|cx| InputState::new(window, cx).placeholder("하위 폴더 (선택)")),
            deploy_staging_branch: cx.new(|cx| InputState::new(window, cx).placeholder("staging")),
            deploy_staging_pipeline: cx
                .new(|cx| InputState::new(window, cx).placeholder("CodePipeline (선택)")),
            deploy_via: cx.new(|cx| InputState::new(window, cx).placeholder("중간 브랜치 (선택)")),
            deploy_prod_branch: cx.new(|cx| InputState::new(window, cx).placeholder("main")),
            deploy_prod_verify: cx
                .new(|cx| InputState::new(window, cx).placeholder("pipeline / workflow 이름")),
            deploy_preview_label: cx
                .new(|cx| InputState::new(window, cx).placeholder("프리뷰 라벨 (선택)")),
            deploy_note: cx.new(|cx| TextareaState::new(window, cx).placeholder("배포 규칙 메모")),
            garden_max_prs: cx.new(|cx| InputState::new(window, cx).placeholder("1")),
            garden_min_occ: cx.new(|cx| InputState::new(window, cx).placeholder("2")),
            garden_min_merged: cx.new(|cx| InputState::new(window, cx).placeholder("1")),
            project_repo_filter: cx
                .new(|cx| InputState::new(window, cx).placeholder("추가할 레포 검색...")),
            repo_dep_filter: cx
                .new(|cx| InputState::new(window, cx).placeholder("의존 레포 검색...")),
        }
    }

    pub fn sync_from_project(&self, p: &ProjectConf, window: &mut Window, cx: &mut App) {
        self.project_name
            .update(cx, |s, cx| s.set_value(p.name.clone(), window, cx));
        let contains = p
            .notion
            .as_ref()
            .and_then(|n| n.contains_text.clone())
            .unwrap_or_default();
        self.notion_contains_text
            .update(cx, |s, cx| s.set_value(contains, window, cx));
        self.project_repo_filter
            .update(cx, |s, cx| s.set_value("", window, cx));
    }

    pub fn sync_from_repo(&self, r: &RepoConf, window: &mut Window, cx: &mut App) {
        self.repo_path.update(cx, |s, cx| {
            s.set_value(r.path.clone().unwrap_or_default(), window, cx)
        });
        self.repo_github.update(cx, |s, cx| {
            s.set_value(r.github.clone().unwrap_or_default(), window, cx)
        });
        self.repo_description.update(cx, |s, cx| {
            s.set_value(r.description.clone().unwrap_or_default(), window, cx)
        });
        self.repo_worktree_base.update(cx, |s, cx| {
            s.set_value(r.worktree_base.clone().unwrap_or_default(), window, cx)
        });
        self.repo_setup.update(cx, |s, cx| {
            s.set_value(r.setup.clone().unwrap_or_default(), window, cx)
        });
        self.repo_dev_cmd.update(cx, |s, cx| {
            s.set_value(
                r.dev.as_ref().and_then(|d| d.cmd.clone()).unwrap_or_default(),
                window,
                cx,
            )
        });
        self.repo_dev_port.update(cx, |s, cx| {
            s.set_value(
                r.dev
                    .as_ref()
                    .and_then(|d| d.port)
                    .map(|p| p.to_string())
                    .unwrap_or_default(),
                window,
                cx,
            )
        });
        self.repo_instructions.update(cx, |s, cx| {
            s.set_value(
                r.agent_instructions.clone().unwrap_or_default(),
                window,
                cx,
            )
        });
        self.repo_rework_rounds.update(cx, |s, cx| {
            s.set_value(
                r.review
                    .max_rework_rounds
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
                window,
                cx,
            )
        });
        self.repo_dep_filter
            .update(cx, |s, cx| s.set_value("", window, cx));
        if let Some(dep) = &r.deploy {
            self.deploy_staging_branch.update(cx, |s, cx| {
                s.set_value(
                    dep.staging
                        .as_ref()
                        .map(|st| st.branch.clone())
                        .unwrap_or_default(),
                    window,
                    cx,
                )
            });
            self.deploy_staging_pipeline.update(cx, |s, cx| {
                s.set_value(
                    dep.staging
                        .as_ref()
                        .and_then(|st| st.pipeline.clone())
                        .unwrap_or_default(),
                    window,
                    cx,
                )
            });
            self.deploy_via.update(cx, |s, cx| {
                s.set_value(dep.via.clone().unwrap_or_default(), window, cx)
            });
            self.deploy_prod_branch.update(cx, |s, cx| {
                s.set_value(dep.prod.branch.clone(), window, cx)
            });
            let verify_val = dep
                .prod
                .pipeline
                .clone()
                .or_else(|| dep.prod.workflow.clone())
                .unwrap_or_default();
            self.deploy_prod_verify
                .update(cx, |s, cx| s.set_value(verify_val, window, cx));
            self.deploy_preview_label.update(cx, |s, cx| {
                s.set_value(dep.preview_label.clone().unwrap_or_default(), window, cx)
            });
            self.deploy_note.update(cx, |s, cx| {
                s.set_value(dep._note.clone().unwrap_or_default(), window, cx)
            });
        } else {
            for ent in [
                &self.deploy_staging_branch,
                &self.deploy_staging_pipeline,
                &self.deploy_via,
                &self.deploy_prod_branch,
                &self.deploy_prod_verify,
                &self.deploy_preview_label,
            ] {
                ent.update(cx, |s, cx| s.set_value("", window, cx));
            }
            self.deploy_note
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        let [max_prs, min_occ, min_merged] = garden_input_values(r.garden.as_ref());
        self.garden_max_prs
            .update(cx, |s, cx| s.set_value(max_prs, window, cx));
        self.garden_min_occ
            .update(cx, |s, cx| s.set_value(min_occ, window, cx));
        self.garden_min_merged
            .update(cx, |s, cx| s.set_value(min_merged, window, cx));
    }

    pub fn apply_to_project(&self, p: &mut ProjectConf, cx: &App) {
        p.name = self.project_name.read(cx).value().to_string();
        if let Some(n) = p.notion.as_mut() {
            let txt = self.notion_contains_text.read(cx).value().to_string();
            n.contains_text = if txt.trim().is_empty() {
                None
            } else {
                Some(txt)
            };
        }
    }

    pub fn apply_to_repo(&self, r: &mut RepoConf, cx: &App) {
        let opt_str = |e: &Entity<InputState>| {
            let v = e.read(cx).value().to_string();
            if v.trim().is_empty() { None } else { Some(v) }
        };
        r.path = opt_str(&self.repo_path);
        r.github = opt_str(&self.repo_github);
        r.description = opt_str(&self.repo_description);
        r.worktree_base = opt_str(&self.repo_worktree_base);
        let setup_val = self.repo_setup.read(cx).value().to_string();
        r.setup = if setup_val.trim().is_empty() {
            None
        } else {
            Some(setup_val)
        };
        let dev_cmd = opt_str(&self.repo_dev_cmd);
        let dev_port = self
            .repo_dev_port
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .ok();
        r.dev = if dev_cmd.is_none() && dev_port.is_none() {
            None
        } else {
            Some(RepoDevConf {
                cmd: dev_cmd,
                port: dev_port,
            })
        };
        let inst = self.repo_instructions.read(cx).value().to_string();
        r.agent_instructions = if inst.trim().is_empty() {
            None
        } else {
            Some(inst)
        };
        r.review.max_rework_rounds = self
            .repo_rework_rounds
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok();

        if let Some(dep) = r.deploy.as_mut() {
            let st_branch = self
                .deploy_staging_branch
                .read(cx)
                .value()
                .trim()
                .to_string();
            let st_pipe = opt_str(&self.deploy_staging_pipeline);
            dep.staging = if st_branch.is_empty() {
                None
            } else {
                Some(RepoDeployStaging {
                    branch: st_branch,
                    pipeline: st_pipe,
                })
            };
            dep.via = opt_str(&self.deploy_via);
            dep.prod.branch = self.deploy_prod_branch.read(cx).value().trim().to_string();
            let verify_val = opt_str(&self.deploy_prod_verify);
            if dep.prod.pipeline.is_some() {
                dep.prod.pipeline = verify_val;
            } else if dep.prod.workflow.is_some() {
                dep.prod.workflow = verify_val;
            }
            dep.preview_label = opt_str(&self.deploy_preview_label);
            let note = self.deploy_note.read(cx).value().to_string();
            dep._note = if note.trim().is_empty() {
                None
            } else {
                Some(note)
            };
        }

        apply_garden_inputs(
            &mut r.garden,
            &self.garden_max_prs.read(cx).value(),
            &self.garden_min_occ.read(cx).value(),
            &self.garden_min_merged.read(cx).value(),
        );
    }

    pub fn textarea_entities(&self) -> Vec<&Entity<TextareaState>> {
        vec![&self.repo_setup, &self.repo_instructions, &self.deploy_note]
    }

    pub fn input_entities(&self) -> Vec<&Entity<InputState>> {
        vec![
            &self.project_name,
            &self.notion_contains_text,
            &self.repo_path,
            &self.repo_github,
            &self.repo_description,
            &self.repo_worktree_base,
            &self.repo_dev_cmd,
            &self.repo_dev_port,
            &self.repo_rework_rounds,
            &self.check_name,
            &self.check_cmd,
            &self.check_dir,
            &self.deploy_staging_branch,
            &self.deploy_staging_pipeline,
            &self.deploy_via,
            &self.deploy_prod_branch,
            &self.deploy_prod_verify,
            &self.deploy_preview_label,
            &self.garden_max_prs,
            &self.garden_min_occ,
            &self.garden_min_merged,
            &self.project_repo_filter,
            &self.repo_dep_filter,
        ]
    }
}

pub struct ProjectSettingsState {
    pub project_id: String,
    pub section: ProjectSettingsSection,
    pub project_draft: ProjectConf,
    pub project_synced: bool,
    pub selected_repo: String,
    pub repo_draft: RepoConf,
    pub repo_synced: bool,
    pub prefer_local_checks: bool,
    pub repo_info: Option<ConfigRepoInfo>,
    pub repo_info_loading: bool,

    pub save_flow: ConfigSaveFlow,
    pub confirm_delete: bool,
    pub delete_error: Option<String>,

    // Notion source picker state
    pub notion_sources: Vec<NotionChoice>,
    pub notion_people: Vec<NotionChoice>,
    pub notion_properties: Vec<NotionProperty>,
    pub notion_rows: Vec<NotionChoice>,
    pub notion_preview: Option<NotionPreview>,
    pub notion_preview_busy: bool,
    pub notion_error: Option<String>,

    pub check_run_busy: bool,
    pub check_run_error: Option<String>,
    pub agent_preview: AgentPreviewState,

    pub inputs: ProjectSettingsInputs,
}

impl ProjectSettingsState {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            project_id: String::new(),
            section: ProjectSettingsSection::General,
            project_draft: ProjectConf::default(),
            project_synced: false,
            selected_repo: String::new(),
            repo_draft: RepoConf::default(),
            repo_synced: false,
            prefer_local_checks: false,
            repo_info: None,
            repo_info_loading: false,
            save_flow: ConfigSaveFlow::default(),
            confirm_delete: false,
            delete_error: None,
            notion_sources: Vec::new(),
            notion_people: Vec::new(),
            notion_properties: Vec::new(),
            notion_rows: Vec::new(),
            notion_preview: None,
            notion_preview_busy: false,
            notion_error: None,
            check_run_busy: false,
            check_run_error: None,
            agent_preview: AgentPreviewState::default(),
            inputs: ProjectSettingsInputs::new(window, cx),
        }
    }

    pub fn reset_for_profile_switch(&mut self) {
        self.project_id.clear();
        self.project_synced = false;
        self.selected_repo.clear();
        self.repo_synced = false;
        self.prefer_local_checks = false;
        self.repo_info = None;
        self.save_flow.reset();
        self.confirm_delete = false;
        self.delete_error = None;
        self.notion_sources.clear();
        self.notion_people.clear();
        self.notion_properties.clear();
        self.notion_rows.clear();
        self.notion_preview = None;
        self.notion_error = None;
        self.agent_preview.reset();
    }

    /// Replace `project_draft.notion` and atomically sync the `notion_contains_text`
    /// input widget with `next.contains_text` (clearing it when empty or `None`)
    /// so stale text cannot leak into the new Notion filter draft.
    pub fn set_notion_draft(
        &mut self,
        next: Option<NotionFilters>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let contains = apply_notion_draft_reset(&mut self.project_draft.notion, next);
        self.inputs
            .notion_contains_text
            .update(cx, |s, cx| s.set_value(contains, window, cx));
    }

    pub fn effective_project_draft(&self, cx: &App) -> ProjectConf {
        let mut d = self.project_draft.clone();
        if self.project_synced {
            self.inputs.apply_to_project(&mut d, cx);
        }
        d
    }

    pub fn effective_repo_draft(&self, cx: &App) -> RepoConf {
        let mut d = self.repo_draft.clone();
        if self.repo_synced {
            self.inputs.apply_to_repo(&mut d, cx);
        }
        d
    }

    pub fn is_project_dirty(&self, cfg: &ConfigState, cx: &App) -> bool {
        if !self.project_synced {
            return false;
        }
        let orig = cfg
            .config
            .project
            .get(&self.project_id)
            .cloned()
            .unwrap_or_default();
        let d = self.effective_project_draft(cx);
        serde_json::to_value(&d).ok() != serde_json::to_value(&orig).ok()
    }

    pub fn is_repo_dirty(&self, cfg: &ConfigState, cx: &App) -> bool {
        if !self.repo_synced || self.selected_repo.is_empty() {
            return false;
        }
        let orig = cfg
            .config
            .repo
            .get(&self.selected_repo)
            .cloned()
            .unwrap_or_default();
        let d = self.effective_repo_draft(cx);
        serialize_repo_draft(&d) != serialize_repo_draft(&orig)
    }
}

pub fn render_project_settings_view(
    shell: &DesktopShell,
    project: &Project,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let Some(cfg) = &shell.global_settings_state.config else {
        return v_flex()
            .flex_1()
            .p_6()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child(if shell.global_settings_state.loading {
                        "프로젝트 설정을 불러오는 중…"
                    } else {
                        "설정 정보를 불러오지 못했어요."
                    }),
            )
            .child(
                h_flex().child(
                    Button::new("proj-settings-reload")
                        .secondary()
                        .icon(IconName::RefreshCw)
                        .label("다시 불러오기")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_global_config(cx);
                        })),
                ),
            )
            .into_any_element();
    };

    let ps = &shell.project_settings_state;
    let unsorted = project.unsorted;
    let project_repos: Vec<String> = project
        .repos
        .iter()
        .filter(|r| cfg.config.repo.contains_key(&r.name))
        .map(|r| r.name.clone())
        .collect();
    let selected_repo = if !ps.selected_repo.is_empty() && project_repos.contains(&ps.selected_repo) {
        ps.selected_repo.clone()
    } else {
        project_repos.first().cloned().unwrap_or_default()
    };

    let nav_item = |sec: ProjectSettingsSection, active: bool, cx: &mut Context<DesktopShell>| {
        h_flex()
            .id(format!("proj-sec-{}", sec.id()))
            .w_full()
            .items_center()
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
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_project_settings_section(sec, window, cx);
            }))
            .child(sec.label())
    };

    let mut left_nav = v_flex()
        .id("project-settings-left-nav")
        .w(px(200.0))
        .h_full()
        .min_h_0()
        .flex_shrink_0()
        .overflow_y_scrollbar()
        .border_r_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .p_3()
        .gap_1();

    if !unsorted {
        left_nav = left_nav
            .child(
                div()
                    .px_2p5()
                    .pb_1()
                    .text_size(text_secondary_size())
                    .font_semibold()
                    .text_color(palette.text_muted)
                    .child("프로젝트"),
            )
            .children(
                ProjectSettingsSection::PROJECT_SECTIONS
                    .into_iter()
                    .map(|sec| nav_item(sec, ps.section == sec, cx)),
            );
    }

    if !project_repos.is_empty() {
        left_nav = left_nav
            .child(
                div()
                    .px_2p5()
                    .pt_3()
                    .pb_1()
                    .text_size(text_secondary_size())
                    .font_semibold()
                    .text_color(palette.text_muted)
                    .child("레포별 설정"),
            )
            .child(
                v_flex()
                    .gap_1()
                    .pb_2()
                    .children(project_repos.iter().map(|rname| {
                        let is_sel = selected_repo == *rname;
                        let r_pick = rname.clone();
                        let btn = Button::new(format!("proj-repo-pick-{rname}"))
                            .label(rname.clone());
                        let btn = if is_sel { btn.primary() } else { btn.secondary() };
                        btn.on_click(cx.listener(move |this, _, window, cx| {
                            this.select_project_settings_repo(&r_pick, window, cx);
                        }))
                    })),
            )
            .children(
                ProjectSettingsSection::REPO_SECTIONS
                    .into_iter()
                    .map(|sec| nav_item(sec, ps.section == sec, cx)),
            );
    }

    if !unsorted {
        left_nav = left_nav
            .child(
                div()
                    .px_2p5()
                    .pt_3()
                    .pb_1()
                    .text_size(text_secondary_size())
                    .font_semibold()
                    .text_color(palette.danger.s700)
                    .child("위험"),
            )
            .child(nav_item(
                ProjectSettingsSection::Delete,
                ps.section == ProjectSettingsSection::Delete,
                cx,
            ));
    }

    let content: AnyElement = match ps.section {
        ProjectSettingsSection::General => section_card("일반", None, None, palette)
            .child(setting_row(
                "이름",
                None,
                Input::new(&ps.inputs.project_name).into_any_element(),
                palette,
            ))
            .child(setting_row(
                "프로젝트 ID",
                Some("만든 뒤에는 바꿀 수 없어요.".to_string()),
                div()
                    .font_family(theme.typography.mono_family.clone())
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child(project.id.clone())
                    .into_any_element(),
                palette,
            ))
            .into_any_element(),
        ProjectSettingsSection::Repos => {
            let repo_query = ps.inputs.project_repo_filter.read(cx).value().to_string();
            let total_free_repos = project_repo_add_candidates(
                cfg.config.repo.keys().map(String::as_str),
                &ps.project_draft.repos,
                "",
            )
            .len();
            let free_repos = project_repo_add_candidates(
                cfg.config.repo.keys().map(String::as_str),
                &ps.project_draft.repos,
                &repo_query,
            );

            let mut card = section_card(
                "연결 레포",
                Some("한 레포를 여러 프로젝트에 연결할 수 있어요. 기본 레포에서 프로젝트 채팅이 실행돼요.".to_string()),
                None,
                palette,
            );
            if ps.project_draft.repos.is_empty() {
                card = card.child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child("연결된 레포가 없어요."),
                );
            } else {
                card = card.child(v_flex().gap_2().children(
                    ps.project_draft.repos.iter().enumerate().map(|(i, r)| {
                        let is_def = r.default.unwrap_or(false);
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
                                            .font_family(theme.typography.mono_family.clone())
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(palette.text_main)
                                            .child(r.repo.clone()),
                                    )
                                    .when_some(r.role.clone(), |row, role| {
                                        row.child(pill_badge(role, PillTone::Neutral, palette, None))
                                    })
                                    .when(is_def, |row| {
                                        row.child(pill_badge("기본", PillTone::Primary, palette, None))
                                    }),
                            )
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .when(!is_def, |row| {
                                        row.child(
                                            Button::new(format!("proj-repo-def-{i}"))
                                                .secondary()
                                                .label("기본으로 지정")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    for (j, rr) in this
                                                        .project_settings_state
                                                        .project_draft
                                                        .repos
                                                        .iter_mut()
                                                        .enumerate()
                                                    {
                                                        rr.default = if j == i { Some(true) } else { None };
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::new(format!("proj-repo-rm-{i}"))
                                            .secondary()
                                            .label("빼기")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if i < this
                                                    .project_settings_state
                                                    .project_draft
                                                    .repos
                                                    .len()
                                                {
                                                    this.project_settings_state
                                                        .project_draft
                                                        .repos
                                                        .remove(i);
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            )
                    }),
                ));
            }
            if total_free_repos > 0 {
                let shown_count = free_repos.len();
                card = card.child(setting_row(
                    "등록된 레포 추가",
                    Some(format!("표시 {shown_count} / 전체 {total_free_repos}개")),
                    v_flex()
                        .gap_2()
                        .child(Input::new(&ps.inputs.project_repo_filter))
                        .child(if free_repos.is_empty() {
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child("검색 결과가 없어요.")
                                .into_any_element()
                        } else {
                            v_flex()
                                .id("project-repo-add-candidates-scroll")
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
                                        .children(free_repos.into_iter().enumerate().map(|(i, name)| {
                                            let n_add = name.clone();
                                            Button::new(format!("proj-repo-add-{i}"))
                                                .secondary()
                                                .small()
                                                .icon(IconName::Plus)
                                                .label(name)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let has_def = this
                                                        .project_settings_state
                                                        .project_draft
                                                        .repos
                                                        .iter()
                                                        .any(|r| r.default.unwrap_or(false));
                                                    this.project_settings_state
                                                        .project_draft
                                                        .repos
                                                        .push(ProjectRepoEntry {
                                                            repo: n_add.clone(),
                                                            role: Some("app".to_string()),
                                                            default: if has_def { None } else { Some(true) },
                                                        });
                                                    cx.notify();
                                                }))
                                        })),
                                )
                                .into_any_element()
                        })
                        .into_any_element(),
                    palette,
                ));
            }
            card.into_any_element()
        }
        ProjectSettingsSection::Source => render_project_source_section(shell, project, cfg, theme, cx),
        ProjectSettingsSection::Delete => {
            let pid = project.id.clone();
            section_card(
                "프로젝트 삭제",
                Some("레포와 레포별 설정, 티켓은 그대로 유지돼요. 다른 프로젝트에 없는 레포는 미분류로 가요.".to_string()),
                None,
                palette,
            )
            .when_some(ps.delete_error.clone(), |card, err| {
                card.child(
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.danger.s700)
                        .child(err),
                )
            })
            .child(if ps.confirm_delete {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.danger.s700)
                            .child("정말 이 프로젝트를 삭제할까요?"),
                    )
                    .child(
                        Button::new("proj-del-confirm")
                            .primary()
                            .label("삭제 확인")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_project_config(&pid, cx);
                            })),
                    )
                    .child(
                        Button::new("proj-del-cancel")
                            .secondary()
                            .label("취소")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.project_settings_state.confirm_delete = false;
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            } else {
                h_flex()
                    .child(
                        Button::new("proj-del-btn")
                            .secondary()
                            .label("프로젝트 삭제")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.project_settings_state.confirm_delete = true;
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            })
            .into_any_element()
        }
        ProjectSettingsSection::RepoBasics => render_repo_basics_section(shell, cfg, &selected_repo, palette, cx),
        ProjectSettingsSection::RepoAgent => render_repo_agent_section(shell, cfg, palette, cx),
        ProjectSettingsSection::RepoSkills => {
            render_skills_panel(shell, Some(&selected_repo), theme, cx)
        }
        ProjectSettingsSection::RepoChecks => {
            render_repo_checks_section(shell, cfg, &selected_repo, theme, cx)
        }
        ProjectSettingsSection::RepoReview => render_repo_review_section(shell, palette),
        ProjectSettingsSection::RepoGarden => render_repo_garden_section(shell, palette, cx),
        ProjectSettingsSection::RepoDeploy => render_repo_deploy_section(shell, cfg, palette, cx),
    };

    let is_repo = ps.section.is_repo_section();
    let show_save = !matches!(
        ps.section,
        ProjectSettingsSection::Delete | ProjectSettingsSection::RepoSkills
    );
    let dirty = if !show_save {
        false
    } else if is_repo {
        ps.is_repo_dirty(cfg, cx)
    } else {
        ps.is_project_dirty(cfg, cx)
    };

    let active_pending = if show_save && ps.save_flow.has_active_pending() {
        if is_repo {
            let scope = format!("repo.{selected_repo}");
            let draft = ps.effective_repo_draft(cx);
            let val = serialize_repo_draft(&draft);
            ps.save_flow.active_pending_changes(&scope, &val)
        } else {
            let scope = format!("project.{}", ps.project_id);
            let draft = ps.effective_project_draft(cx);
            let val = serde_json::to_value(&draft).unwrap_or_default();
            ps.save_flow.active_pending_changes(&scope, &val)
        }
    } else {
        None
    };

    let save_bar = if show_save {
        let repo_for_validate = selected_repo.clone();
        let repo_for_confirm = selected_repo.clone();
        render_save_bar(
            if is_repo {
                "repo-settings"
            } else {
                "project-settings"
            },
            dirty,
            &ps.save_flow,
            active_pending,
            palette,
            theme.typography.mono_family.as_ref(),
            move |this, window, cx| this.reset_project_or_repo_draft(is_repo, window, cx),
            move |this, _, cx| {
                if is_repo {
                    this.validate_repo_settings(&repo_for_validate, cx);
                } else {
                    this.validate_project_settings(cx);
                }
            },
            move |this, _, cx| {
                if is_repo {
                    this.confirm_save_repo_settings(&repo_for_confirm, cx);
                } else {
                    this.confirm_save_project_settings(cx);
                }
            },
            |this, _, cx| this.cancel_project_or_repo_confirm(cx),
            cx,
        )
    } else {
        None
    };

    v_flex()
        .flex_1()
        .size_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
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
                        .id("project-settings-scroll")
                        .flex_1()
                        .h_full()
                        .min_h_0()
                        .min_w_0()
                        .overflow_y_scrollbar()
                        .p_6()
                        .child(v_flex().w_full().max_w(rems(52.)).mx_auto().child(content)),
                ),
        )
        .when_some(save_bar, |col, bar| col.child(bar))
        .into_any_element()
}

fn render_project_source_section(
    shell: &DesktopShell,
    project: &Project,
    cfg: &ConfigState,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let ps = &shell.project_settings_state;
    let cur_source = ps.project_draft.source.clone();

    let mut card = section_card(
        "티켓 출처",
        Some("Asana 프로젝트, GitHub 이슈(tp 라벨), Notion 데이터베이스 중 하나를 연결해요.".to_string()),
        None,
        palette,
    )
    .child(setting_row(
        "출처 유형",
        None,
        h_flex()
            .gap_2()
            .children([
                ("none", "없음"),
                ("asana", "Asana"),
                ("github", "GitHub 이슈"),
                ("notion", "Notion"),
            ].into_iter().map(|(src_id, label)| {
                let selected = cur_source == src_id;
                let s_val = src_id.to_string();
                let btn = Button::new(format!("proj-src-{src_id}")).label(label);
                let btn = if selected { btn.primary() } else { btn.secondary() };
                btn.on_click(cx.listener(move |this, _, window, cx| {
                    this.project_settings_state.project_draft.source = s_val.clone();
                    if s_val != "asana" {
                        this.project_settings_state.project_draft.asana_gid = None;
                    }
                    if s_val == "notion" {
                        if this.project_settings_state.project_draft.notion.is_none() {
                            this.project_settings_state.set_notion_draft(
                                Some(NotionFilters::empty()),
                                window,
                                cx,
                            );
                        }
                        this.load_notion_accounts(cx);
                    } else {
                        this.project_settings_state
                            .set_notion_draft(None, window, cx);
                    }
                    cx.notify();
                }))
            }))
            .into_any_element(),
        palette,
    ));

    if cur_source == "asana" {
        let cur_gid = ps.project_draft.asana_gid.clone().unwrap_or_default();
        let mut choices: Vec<(String, String)> = cfg
            .projects
            .iter()
            .map(|(g, n)| (g.clone(), n.clone()))
            .collect();
        choices.sort_by(|a, b| a.1.cmp(&b.1));
        card = card.child(setting_row(
            "Asana 프로젝트",
            None,
            h_flex()
                .gap_1p5()
                .flex_wrap()
                .children(choices.into_iter().enumerate().map(|(i, (gid, name))| {
                    let selected = cur_gid == gid;
                    let g_val = gid.clone();
                    let btn = Button::new(format!("proj-asana-gid-{i}")).label(name);
                    let btn = if selected { btn.primary() } else { btn.secondary() };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        this.project_settings_state.project_draft.asana_gid = Some(g_val.clone());
                        cx.notify();
                    }))
                }))
                .into_any_element(),
            palette,
        ));
    } else if cur_source == "github" {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("이 프로젝트에 연결된 레포의 열린 이슈 중 `tp` 라벨이 붙은 이슈를 가져와요."),
        );
    } else if cur_source == "notion" {
        let nf = ps
            .project_draft
            .notion
            .clone()
            .unwrap_or_else(NotionFilters::empty);
        let connections = shell
            .global_settings_state
            .notion_accounts
            .as_ref()
            .map(|a| a.connections.clone())
            .unwrap_or_default();

        card = card.child(setting_row(
            "Notion 계정",
            None,
            if connections.is_empty() {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child("연결된 계정이 없어요. 전역 설정 → Notion에서 먼저 연결하세요."),
                    )
                    .child(
                        Button::new("proj-notion-reload-acc")
                            .secondary()
                            .label("새로고침")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_notion_accounts(cx);
                            })),
                    )
                    .into_any_element()
            } else {
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .children(connections.iter().enumerate().map(|(i, c)| {
                        let sel = nf.connection_id == c.id;
                        let cid = c.id.clone();
                        let btn = Button::new(format!("notion-conn-{i}"))
                            .label(format!("{} · {}", c.user_name, c.workspace_name));
                        let btn = if sel { btn.primary() } else { btn.secondary() };
                        btn.on_click(cx.listener(move |this, _, window, cx| {
                            let mut next = NotionFilters::empty();
                            next.connection_id = cid.clone();
                            this.project_settings_state
                                .set_notion_draft(Some(next), window, cx);
                            this.project_settings_state.notion_sources.clear();
                            this.project_settings_state.notion_people.clear();
                            this.project_settings_state.notion_properties.clear();
                            this.project_settings_state.notion_preview = None;
                            this.project_settings_state.notion_error = None;
                            this.load_notion_sources_and_people(&cid, cx);
                            cx.notify();
                        }))
                    }))
                    .into_any_element()
            },
            palette,
        ));

        if !nf.connection_id.is_empty() {
            card = card.child(setting_row(
                "작업 데이터베이스",
                None,
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .children(ps.notion_sources.iter().enumerate().map(|(i, ds)| {
                        let sel = nf.data_source_id == ds.id;
                        let ds_id = ds.id.clone();
                        let cid = nf.connection_id.clone();
                        let btn = Button::new(format!("notion-ds-{i}"))
                            .label(ds.name.clone());
                        let btn = if sel { btn.primary() } else { btn.secondary() };
                        btn.on_click(cx.listener(move |this, _, window, cx| {
                            let mut next = NotionFilters::empty();
                            next.connection_id = cid.clone();
                            next.data_source_id = ds_id.clone();
                            this.project_settings_state
                                .set_notion_draft(Some(next), window, cx);
                            this.project_settings_state.notion_properties.clear();
                            this.project_settings_state.notion_preview = None;
                            this.project_settings_state.notion_error = None;
                            this.load_notion_properties(&cid, &ds_id, cx);
                            cx.notify();
                        }))
                    }))
                    .into_any_element(),
                palette,
            ));
        }

        if !nf.data_source_id.is_empty() {
            // People property & assignee
            let people_props: Vec<&NotionProperty> = ps
                .notion_properties
                .iter()
                .filter(|p| p.prop_type == "people")
                .collect();
            card = card.child(setting_row(
                "담당자 열 · 대상",
                None,
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .children(people_props.iter().enumerate().map(|(i, p)| {
                                let sel = nf.people_property.as_deref() == Some(p.id.as_str());
                                let pid = p.id.clone();
                                let btn = Button::new(format!("notion-people-prop-{i}"))
                                    .label(p.name.clone());
                                let btn = if sel { btn.primary() } else { btn.secondary() };
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(n) =
                                        this.project_settings_state.project_draft.notion.as_mut()
                                    {
                                        n.people_property = Some(pid.clone());
                                    }
                                    cx.notify();
                                }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .children([("me", "연결한 나"), ("all", "전체")].into_iter().map(
                                |(aid, label)| {
                                    let sel = nf.assignee.as_deref().unwrap_or("me") == aid;
                                    let val = aid.to_string();
                                    let btn = Button::new(format!("notion-assignee-{aid}"))
                                        .label(label);
                                    let btn = if sel { btn.primary() } else { btn.secondary() };
                                    btn.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(n) = this
                                            .project_settings_state
                                            .project_draft
                                            .notion
                                            .as_mut()
                                        {
                                            n.assignee = Some(val.clone());
                                        }
                                        cx.notify();
                                    }))
                                },
                            )),
                    )
                    .into_any_element(),
                palette,
            ));

            // Status property & stage_statuses (in_progress, done)
            let status_props: Vec<&NotionProperty> = ps
                .notion_properties
                .iter()
                .filter(|p| matches!(p.prop_type.as_str(), "status" | "select"))
                .collect();
            let status_opts: Vec<NotionChoice> = ps
                .notion_properties
                .iter()
                .find(|p| Some(p.id.as_str()) == nf.status_property.as_deref())
                .map(|p| p.options.clone())
                .unwrap_or_default();

            card = card.child(setting_row(
                "상태 열 · 단계별 매핑",
                Some("작업 중(in_progress) / 운영 배포 확인(done) 상태를 매핑해요.".to_string()),
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .children(status_props.iter().enumerate().map(|(i, p)| {
                                let sel = nf.status_property.as_deref() == Some(p.id.as_str());
                                let pid = p.id.clone();
                                let btn = Button::new(format!("notion-status-prop-{i}"))
                                    .label(p.name.clone());
                                let btn = if sel { btn.primary() } else { btn.secondary() };
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(n) =
                                        this.project_settings_state.project_draft.notion.as_mut()
                                    {
                                        n.status_property = Some(pid.clone());
                                        n.stage_statuses = None;
                                    }
                                    cx.notify();
                                }))
                            })),
                    )
                    .when(!status_opts.is_empty(), |col| {
                        let cur_ip = nf
                            .stage_statuses
                            .as_ref()
                            .and_then(|m| m.get("in_progress"))
                            .cloned()
                            .unwrap_or_default();
                        let cur_done = nf
                            .stage_statuses
                            .as_ref()
                            .and_then(|m| m.get("done"))
                            .cloned()
                            .unwrap_or_default();
                        col.child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child("작업 중:"),
                                )
                                .children(status_opts.iter().enumerate().map(|(i, opt)| {
                                    let sel = cur_ip == opt.id;
                                    let oid = opt.id.clone();
                                    let btn = Button::new(format!("notion-st-ip-{i}"))
                                        .label(opt.name.clone());
                                    let btn = if sel { btn.primary() } else { btn.secondary() };
                                    btn.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(n) = this
                                            .project_settings_state
                                            .project_draft
                                            .notion
                                            .as_mut()
                                        {
                                            n.stage_statuses
                                                .get_or_insert_with(Default::default)
                                                .insert("in_progress".to_string(), oid.clone());
                                        }
                                        cx.notify();
                                    }))
                                })),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child("운영 배포 확인:"),
                                )
                                .children(status_opts.iter().enumerate().map(|(i, opt)| {
                                    let sel = cur_done == opt.id;
                                    let oid = opt.id.clone();
                                    let btn = Button::new(format!("notion-st-done-{i}"))
                                        .label(opt.name.clone());
                                    let btn = if sel { btn.primary() } else { btn.secondary() };
                                    btn.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(n) = this
                                            .project_settings_state
                                            .project_draft
                                            .notion
                                            .as_mut()
                                        {
                                            n.stage_statuses
                                                .get_or_insert_with(Default::default)
                                                .insert("done".to_string(), oid.clone());
                                        }
                                        cx.notify();
                                    }))
                                })),
                        )
                    })
                    .into_any_element(),
                palette,
            ));

            // Milestone DB + relation & kind controls
            let ms_ds = nf.milestone_data_source_id.clone().unwrap_or_default();
            let same_ms_db = !ms_ds.is_empty() && ms_ds == nf.data_source_id;
            let rel_props_for_ms: Vec<&NotionProperty> = ps
                .notion_properties
                .iter()
                .filter(|p| {
                    p.prop_type == "relation"
                        && p.data_source_id.as_deref() == Some(ms_ds.as_str())
                })
                .collect();
            let kind_props: Vec<&NotionProperty> = ps
                .notion_properties
                .iter()
                .filter(|p| matches!(p.prop_type.as_str(), "select" | "multi_select"))
                .collect();
            let kind_opts: Vec<NotionChoice> = ps
                .notion_properties
                .iter()
                .find(|p| Some(p.id.as_str()) == nf.milestone_kind_property.as_deref())
                .map(|p| p.options.clone())
                .unwrap_or_default();

            card = card.child(setting_row(
                "마일스톤 DB",
                Some("별도 마일스톤 DB 또는 현재 작업 DB를 선택할 수 있어요.".to_string()),
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child({
                                let sel = ms_ds.is_empty();
                                let btn = Button::new("notion-ms-none").label("사용 안 함");
                                let btn = if sel { btn.primary() } else { btn.secondary() };
                                btn.on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(n) =
                                        this.project_settings_state.project_draft.notion.as_mut()
                                    {
                                        n.milestone_data_source_id = None;
                                        n.milestone_property = None;
                                        n.milestone_kind_property = None;
                                        n.milestone_kind_option = None;
                                    }
                                    cx.notify();
                                }))
                            })
                            .children(ps.notion_sources.iter().enumerate().map(|(i, ds)| {
                                let sel = ms_ds == ds.id;
                                let ds_id = ds.id.clone();
                                let btn = Button::new(format!("notion-ms-ds-{i}"))
                                    .label(ds.name.clone());
                                let btn = if sel { btn.primary() } else { btn.secondary() };
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    let props_snap =
                                        this.project_settings_state.notion_properties.clone();
                                    if let Some(n) =
                                        this.project_settings_state.project_draft.notion.as_mut()
                                    {
                                        let same = ds_id == n.data_source_id;
                                        let matching: Vec<&NotionProperty> = props_snap
                                            .iter()
                                            .filter(|p| {
                                                p.prop_type == "relation"
                                                    && p.data_source_id.as_deref()
                                                        == Some(ds_id.as_str())
                                            })
                                            .collect();
                                        n.milestone_data_source_id = Some(ds_id.clone());
                                        if same {
                                            if n.parent_property.is_none() && matching.len() == 1 {
                                                n.parent_property = Some(matching[0].id.clone());
                                            }
                                            n.milestone_property = None;
                                        } else {
                                            n.milestone_property = if matching.len() == 1 {
                                                Some(matching[0].id.clone())
                                            } else {
                                                None
                                            };
                                        }
                                        n.milestone_kind_property = None;
                                        n.milestone_kind_option = None;
                                    }
                                    cx.notify();
                                }))
                            })),
                    )
                    .when(!ms_ds.is_empty() && !rel_props_for_ms.is_empty(), |col| {
                        let cur_rel = if same_ms_db {
                            nf.parent_property.clone().unwrap_or_default()
                        } else {
                            nf.milestone_property.clone().unwrap_or_default()
                        };
                        col.child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child(if same_ms_db {
                                            "상위 항목 관계 열:"
                                        } else {
                                            "마일스톤 관계 열:"
                                        }),
                                )
                                .children(rel_props_for_ms.iter().enumerate().map(|(i, p)| {
                                    let sel = cur_rel == p.id;
                                    let pid = p.id.clone();
                                    let btn = Button::new(format!("notion-ms-rel-{i}"))
                                        .label(p.name.clone());
                                    let btn = if sel { btn.primary() } else { btn.secondary() };
                                    btn.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(n) = this
                                            .project_settings_state
                                            .project_draft
                                            .notion
                                            .as_mut()
                                        {
                                            if same_ms_db {
                                                n.parent_property = Some(pid.clone());
                                                n.milestone_property = None;
                                            } else {
                                                n.milestone_property = Some(pid.clone());
                                            }
                                        }
                                        cx.notify();
                                    }))
                                })),
                        )
                    })
                    .when(same_ms_db && !kind_props.is_empty(), |col| {
                        let cur_kp = nf.milestone_kind_property.clone().unwrap_or_default();
                        let cur_ko = nf.milestone_kind_option.clone().unwrap_or_default();
                        col.child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .flex_wrap()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.text_muted)
                                        .child("판별 열:"),
                                )
                                .children(kind_props.iter().enumerate().map(|(i, p)| {
                                    let sel = cur_kp == p.id;
                                    let pid = p.id.clone();
                                    let btn = Button::new(format!("notion-ms-kp-{i}"))
                                        .label(p.name.clone());
                                    let btn = if sel { btn.primary() } else { btn.secondary() };
                                    btn.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(n) = this
                                            .project_settings_state
                                            .project_draft
                                            .notion
                                            .as_mut()
                                        {
                                            n.milestone_kind_property = Some(pid.clone());
                                            n.milestone_kind_option = None;
                                        }
                                        cx.notify();
                                    }))
                                })),
                        )
                        .when(!kind_opts.is_empty(), |col2| {
                            col2.child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(palette.text_muted)
                                            .child("마일스톤 태그:"),
                                    )
                                    .children(kind_opts.iter().enumerate().map(|(i, o)| {
                                        let sel = cur_ko == o.id;
                                        let oid = o.id.clone();
                                        let btn = Button::new(format!("notion-ms-ko-{i}"))
                                            .label(o.name.clone());
                                        let btn = if sel { btn.primary() } else { btn.secondary() };
                                        btn.on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(n) = this
                                                .project_settings_state
                                                .project_draft
                                                .notion
                                                .as_mut()
                                            {
                                                n.milestone_kind_option = Some(oid.clone());
                                            }
                                            cx.notify();
                                        }))
                                    })),
                            )
                        })
                    })
                    .into_any_element(),
                palette,
            ));

            // Preview button & results
            let validation = validate_notion_filters(&nf);
            let pid_prev = project.id.clone();
            card = card.child(setting_row(
                "미리보기",
                validation.map(ToOwned::to_owned),
                v_flex()
                    .gap_2()
                    .child(
                        h_flex().gap_2().child(
                            Button::new("notion-preview-btn")
                                .secondary()
                                .loading(ps.notion_preview_busy)
                                .disabled(validation.is_some())
                                .label("티켓 미리보기")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.preview_project_notion(&pid_prev, cx);
                                })),
                        ),
                    )
                    .when_some(ps.notion_error.clone(), |col, err| {
                        col.child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.danger.s700)
                                .child(err),
                        )
                    })
                    .when_some(ps.notion_preview.clone(), |col, prev| {
                        col.child(
                            v_flex()
                                .gap_1()
                                .rounded_lg()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.grey.s50)
                                .p_3()
                                .child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(format!("조건에 맞는 티켓 {}개", prev.count)),
                                )
                                .children(prev.tickets.iter().take(15).map(|t| {
                                    h_flex()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(text_secondary_size())
                                                .text_color(palette.text_main)
                                                .truncate()
                                                .child(t.title.clone()),
                                        )
                                        .child(pill_badge(
                                            if t.auto_start {
                                                "자동 시작".to_string()
                                            } else {
                                                t.stage.clone()
                                            },
                                            if t.auto_start {
                                                PillTone::Success
                                            } else {
                                                PillTone::Neutral
                                            },
                                            palette,
                                            None,
                                        ))
                                })),
                        )
                    })
                    .into_any_element(),
                palette,
            ));
        }
    }

    card.into_any_element()
}

fn render_repo_basics_section(
    shell: &DesktopShell,
    cfg: &ConfigState,
    selected_repo: &str,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let ps = &shell.project_settings_state;
    let auto_setup = ps.repo_draft.auto_setup.unwrap_or(true);
    let deps = ps.repo_draft.depends_on.clone().unwrap_or_default();
    let dep_query = ps.inputs.repo_dep_filter.read(cx).value().to_string();
    let total_others = repo_dependency_candidates(
        cfg.config.repo.keys().map(String::as_str),
        selected_repo,
        &deps,
        "",
    )
    .len();
    let others = repo_dependency_candidates(
        cfg.config.repo.keys().map(String::as_str),
        selected_repo,
        &deps,
        &dep_query,
    );

    section_card(
        format!("기본 · {selected_repo}"),
        ps.repo_info.as_ref().and_then(|info| {
            if !info.path_ok {
                Some("경고: 서버에 해당 체크아웃 경로가 존재하지 않아요.".to_string())
            } else {
                info.base_ref
                    .as_ref()
                    .map(|b| format!("기준 브랜치: {b}"))
            }
        }),
        None,
        palette,
    )
    .child(setting_row(
        "경로",
        None,
        Input::new(&ps.inputs.repo_path).into_any_element(),
        palette,
    ))
    .child(setting_row(
        "GitHub",
        Some("owner/name".to_string()),
        Input::new(&ps.inputs.repo_github).into_any_element(),
        palette,
    ))
    .child(setting_row(
        "설명",
        None,
        Input::new(&ps.inputs.repo_description).into_any_element(),
        palette,
    ))
    .child(setting_row(
        "워크트리 시작 브랜치",
        None,
        Input::new(&ps.inputs.repo_worktree_base).into_any_element(),
        palette,
    ))
    .child(setting_row_with_tip(
        "자동 준비",
        None,
        Some((
            "repo-auto-setup-tip",
            "새 워크트리에 .env / .env.* 파일을 복사하고 lockfile 기준으로 패키지 매니저를 골라 install 해요.",
        )),
        h_flex()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child(toggle_switch(
                "repo-auto-setup",
                auto_setup,
                if auto_setup { "켜짐" } else { "꺼짐" },
                palette,
                cx.listener(move |this, _, _, cx| {
                    this.project_settings_state.repo_draft.auto_setup =
                        if auto_setup { Some(false) } else { None };
                    cx.notify();
                }),
            ))
            .child(pill_badge(".env* 복사", PillTone::Neutral, palette, None))
            .child(pill_badge("pnpm → yarn → npm", PillTone::Neutral, palette, None))
            .into_any_element(),
        palette,
    ))
    .child(setting_row_with_tip(
        "워크트리 준비 스크립트",
        None,
        Some((
            "repo-setup-script-tip",
            "자동 준비 다음, 에이전트 실행 전에 셸에서 실행돼요.",
        )),
        v_flex()
            .gap_1p5()
            .child(Textarea::new(&ps.inputs.repo_setup).h(px(80.0)))
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .flex_wrap()
                    .child(pill_badge("$TP_ROOT_PATH", PillTone::Neutral, palette, None))
                    .child(div().text_xs().text_color(palette.text_muted).child("체크아웃"))
                    .child(pill_badge("$TP_WORKTREE_PATH", PillTone::Neutral, palette, None))
                    .child(div().text_xs().text_color(palette.text_muted).child("새 워크트리")),
            )
            .into_any_element(),
        palette,
    ))
    .child(setting_row(
        "dev 서버 명령 · 포트",
        None,
        h_flex()
            .gap_2()
            .child(div().flex_1().child(Input::new(&ps.inputs.repo_dev_cmd)))
            .child(div().w(px(100.0)).child(Input::new(&ps.inputs.repo_dev_port)))
            .into_any_element(),
        palette,
    ))
    .child(setting_row(
        "의존 레포 (depends_on)",
        None,
        v_flex()
            .gap_2()
            .when(!deps.is_empty(), |col| {
                col.child(h_flex().gap_1p5().flex_wrap().children(
                    deps.iter().enumerate().map(|(i, dep)| {
                        let d_rm = dep.clone();
                        Button::new(format!("repo-dep-rm-{i}"))
                            .secondary()
                            .small()
                            .label(format!("{dep} ×"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(list) =
                                    this.project_settings_state.repo_draft.depends_on.as_mut()
                                {
                                    list.retain(|x| x != &d_rm);
                                    if list.is_empty() {
                                        this.project_settings_state.repo_draft.depends_on = None;
                                    }
                                }
                                cx.notify();
                            }))
                    }),
                ))
            })
            .when(total_others > 0, |col| {
                let shown_count = others.len();
                col.child(
                    v_flex()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().flex_1().child(Input::new(&ps.inputs.repo_dep_filter)))
                                .child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .text_color(palette.text_muted)
                                        .child(format!("{shown_count} / {total_others}")),
                                ),
                        )
                        .child(if others.is_empty() {
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child("검색 결과가 없어요.")
                                .into_any_element()
                        } else {
                            v_flex()
                                .id("repo-dep-candidates-scroll")
                                .max_h(px(160.0))
                                .overflow_y_scrollbar()
                                .rounded_lg()
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.grey.s50)
                                .p_2()
                                .child(
                                    h_flex().gap_1p5().flex_wrap().children(
                                        others.into_iter().enumerate().map(|(i, name)| {
                                            let n_add = name.clone();
                                            Button::new(format!("repo-dep-add-{i}"))
                                                .secondary()
                                                .small()
                                                .label(format!("+ {name}"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.project_settings_state
                                                        .repo_draft
                                                        .depends_on
                                                        .get_or_insert_with(Vec::new)
                                                        .push(n_add.clone());
                                                    cx.notify();
                                                }))
                                        }),
                                    ),
                                )
                                .into_any_element()
                        }),
                )
            })
            .into_any_element(),
        palette,
    ))
    .into_any_element()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RepoGlobalWorkPoolStatus {
    Inactive,
    Inheriting(Vec<String>),
    Overridden,
}

fn repo_global_work_pool_status(
    global: &GlobalConf,
    repo_agent: Option<&AgentConf>,
) -> RepoGlobalWorkPoolStatus {
    let Some(work) = global.work_agent_conf().filter(|c| c.is_pool_mode()) else {
        return RepoGlobalWorkPoolStatus::Inactive;
    };
    if repo_agent.is_none_or(AgentConf::is_empty) {
        RepoGlobalWorkPoolStatus::Inheriting(work.pool_labels())
    } else {
        RepoGlobalWorkPoolStatus::Overridden
    }
}

fn render_repo_agent_section(
    shell: &DesktopShell,
    cfg: &ConfigState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let ps = &shell.project_settings_state;
    let cur_tool = ps
        .repo_draft
        .agent
        .as_ref()
        .and_then(|a| a.tool.clone())
        .unwrap_or_default();
    let effective_tool = if cur_tool.is_empty() {
        cfg.config.global.agent.clone()
    } else {
        cur_tool.clone()
    };
    let models = shell
        .global_settings_state
        .agent_models
        .as_ref()
        .and_then(|m| m.agent_models.get(&effective_tool))
        .cloned()
        .unwrap_or_default();
    let cur_model = ps
        .repo_draft
        .agent
        .as_ref()
        .and_then(|a| a.model.clone())
        .unwrap_or_default();
    let repo_inherits_global = ps.repo_draft.agent.as_ref().is_none_or(AgentConf::is_empty);
    let pool_status = repo_global_work_pool_status(&cfg.config.global, ps.repo_draft.agent.as_ref());
    let inheriting_global_pool = matches!(pool_status, RepoGlobalWorkPoolStatus::Inheriting(_));
    let global_work_pool_len = cfg
        .config
        .global
        .work_agent_conf()
        .filter(|c| c.is_pool_mode())
        .map_or(0, |c| c.pool.len());

    section_card("레포 에이전트", None, None, palette)
        .child(agent_priority_chips(
            "repo-agent",
            global_work_pool_len,
            if repo_inherits_global {
                AgentPriorityTier::Global
            } else {
                AgentPriorityTier::Repo
            },
            Some(if repo_inherits_global {
                "도구를 비워 두면 전역 설정을 따라요. 도구를 직접 선택하면 레포 단일 설정이 우선 적용돼요."
            } else {
                "레포 단일 설정이 전역 설정보다 우선 적용돼요. '전역 따름'을 누르면 다시 전역 설정을 따라요."
            }),
            palette,
        ))
        .child(setting_row(
            "도구",
            None,
            h_flex()
                .gap_1p5()
                .flex_wrap()
                .child({
                    let btn = Button::new("repo-agent-inherit").label("전역 따름");
                    let btn = if repo_inherits_global {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(|this, _, _, cx| {
                        this.project_settings_state.repo_draft.agent = None;
                        cx.notify();
                    }))
                })
                .children(cfg.agents.iter().map(|a| {
                    let sel = cur_tool == *a;
                    let tool_val = a.clone();
                    let btn = Button::new(format!("repo-agent-tool-{a}"))
                        .label(a.clone());
                    let btn = if sel { btn.primary() } else { btn.secondary() };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        apply_repo_agent_tool_change(
                            &mut this.project_settings_state.repo_draft.agent,
                            tool_val.clone(),
                        );
                        cx.notify();
                    }))
                }))
                .into_any_element(),
            palette,
        ))
        .when_some(
            match &pool_status {
                RepoGlobalWorkPoolStatus::Inheriting(labels) => Some(labels.clone()),
                _ => None,
            },
            |card, labels| {
                card.child(setting_row_with_tip(
                    "전역 투입 풀",
                    None,
                    Some((
                        "repo-global-pool-tip",
                        "작업마다 아래 후보 중 하나를 균등 랜덤으로 선택해요.",
                    )),
                    if labels.is_empty() {
                        div()
                            .text_xs()
                            .text_color(palette.warning.s800)
                            .child("전역 랜덤 풀이 비어 있어요. 전역 설정에서 모델을 추가해 주세요.")
                            .into_any_element()
                    } else {
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .children(labels.into_iter().map(|lbl| {
                                pill_badge(lbl, PillTone::Neutral, palette, None)
                            }))
                            .into_any_element()
                    },
                    palette,
                ))
            },
        )
        .when(!inheriting_global_pool && !models.is_empty(), |card| {
        card.child(setting_row(
            "모델",
            None,
            h_flex()
                .gap_1p5()
                .flex_wrap()
                .child({
                    let btn = Button::new("repo-agent-model-def").label("기본값");
                    let btn = if cur_model.is_empty() {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(|this, _, _, cx| {
                        if let Some(a) = this.project_settings_state.repo_draft.agent.as_mut() {
                            a.model = None;
                        }
                        cx.notify();
                    }))
                })
                .children(models.iter().enumerate().map(|(i, m)| {
                    let sel = cur_model == m.id;
                    let mid = m.id.clone();
                    let btn = Button::new(format!("repo-agent-model-{i}"))
                        .label(m.name.clone());
                    let btn = if sel { btn.primary() } else { btn.secondary() };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        let entry = this
                            .project_settings_state
                            .repo_draft
                            .agent
                            .get_or_insert_with(AgentConf::default);
                        entry.model = Some(mid.clone());
                        cx.notify();
                    }))
                }))
                .into_any_element(),
            palette,
        ))
    })
    .child(setting_row(
        "레포 추가 지침",
        None,
        Textarea::new(&ps.inputs.repo_instructions)
            .h(px(100.0))
            .into_any_element(),
        palette,
    ))
    .child(render_agent_preview_card(
        "repo-agent-preview",
        &ps.agent_preview,
        true,
        cfg.config
            .global
            .work_agent_conf()
            .filter(|c| c.is_pool_mode())
            .map_or(0, |c| c.pool.len()),
        !repo_inherits_global,
        palette,
        cx,
    ))
    .into_any_element()
}

fn render_repo_checks_section(
    shell: &DesktopShell,
    cfg: &ConfigState,
    selected_repo: &str,
    theme: &TpTheme,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let palette = &theme.palette;
    let ps = &shell.project_settings_state;
    let ci = ps.repo_draft.ci;
    let check_mode = if ci {
        CheckMode::Ci
    } else if ps.prefer_local_checks {
        CheckMode::Local
    } else {
        derive_check_mode(ci, &ps.repo_draft.checks)
    };
    let has_enabled_checks = ps.repo_draft.checks.iter().any(|c| !c.off.unwrap_or(false));
    let r_trial = selected_repo.to_string();
    let last_run = cfg.check_runs.get(selected_repo);

    let workflows: &[String] = ps
        .repo_info
        .as_ref()
        .map_or(&[], |info| info.workflows.as_slice());

    let mode_cards = [
        (CheckMode::Ci, "GitHub CI", "PR의 gh pr checks 결과 읽기"),
        (CheckMode::Local, "로컬 명령", "PR head마다 로컬 명령 실행"),
        (CheckMode::None, "검사 없음", "tp 검사 없이 AI 리뷰만 진행"),
    ];

    let mut card = section_card(
        "검사 명령",
        None,
        Some(
            Button::new("repo-check-trial")
                .secondary()
                .loading(ps.check_run_busy)
                .disabled(ci || !has_enabled_checks)
                .label("base 브랜치 시험 실행")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_repo_trial_check(&r_trial, cx);
                }))
                .into_any_element(),
        ),
        palette,
    )
    .child(
        v_flex()
            .gap_2p5()
            .pt_3()
            .border_t_1()
            .border_color(palette.border)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child("검사 모드"),
                    )
                    .when(
                        check_mode != CheckMode::Local && !ps.repo_draft.checks.is_empty(),
                        |row| {
                            row.child(pill_badge(
                                format!(
                                    "기존 로컬 명령 {}개 자동 보존",
                                    ps.repo_draft.checks.len()
                                ),
                                PillTone::Info,
                                palette,
                                None,
                            ))
                        },
                    ),
            )
            .child(h_flex().gap_2().flex_wrap().children(mode_cards.into_iter().enumerate().map(
                |(idx, (mode_val, title, summary))| {
                    let selected = check_mode == mode_val;
                    let shell_weak = cx.entity().downgrade();
                    let hover_border = palette.grey.s300;
                    let hover_bg = palette.grey.s50;
                    v_flex()
                        .id(("repo-check-mode-card", idx))
                        .flex_1()
                        .min_w(px(170.0))
                        .gap_1()
                        .rounded_lg()
                        .border_1()
                        .p_3()
                        .cursor_pointer()
                        .when(selected, |el| {
                            el.border_color(palette.primary)
                                .bg(palette.primary_scale.s50)
                        })
                        .when(!selected, |el| {
                            el.border_color(palette.border)
                                .bg(palette.surface)
                                .hover(move |s| s.border_color(hover_border).bg(hover_bg))
                        })
                        .on_click(move |_, _, cx| {
                            let _ = shell_weak.update(cx, |this, cx| {
                                apply_check_mode(
                                    &mut this.project_settings_state.repo_draft,
                                    mode_val,
                                    &mut this.project_settings_state.prefer_local_checks,
                                );
                                cx.notify();
                            });
                        })
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(title),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_center()
                                        .size(rems(0.95))
                                        .rounded_full()
                                        .border_1()
                                        .border_color(if selected {
                                            palette.primary
                                        } else {
                                            palette.grey.s300
                                        })
                                        .bg(if selected {
                                            palette.primary
                                        } else {
                                            palette.surface
                                        })
                                        .when(selected, |dot| {
                                            dot.child(
                                                div()
                                                    .size(rems(0.35))
                                                    .rounded_full()
                                                    .bg(palette.white),
                                            )
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(summary),
                        )
                },
            )))
            .when(!workflows.is_empty(), |col| {
                col.child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(palette.text_muted)
                                .child("감지된 워크플로"),
                        )
                        .child(pill_badge(
                            if ci { "CI 읽는 중" } else { "미연동" },
                            if ci { PillTone::Info } else { PillTone::Warning },
                            palette,
                            None,
                        ))
                        .children(workflows.iter().map(|wf| {
                            pill_badge(
                                wf.clone(),
                                if ci { PillTone::Info } else { PillTone::Neutral },
                                palette,
                                None,
                            )
                        })),
                )
            }),
    );

    if let Some(err) = &ps.check_run_error {
        card = card.child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.danger.s700)
                .child(err.clone()),
        );
    }

    if let Some(run) = last_run {
        card = card.child(
            h_flex()
                .gap_2()
                .items_center()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .px_3()
                .py_2()
                .child(div().text_xs().text_color(palette.text_muted).child("최근 시험 실행:"))
                .child(pill_badge(
                    run.status.clone(),
                    match run.status.as_str() {
                        "pass" => PillTone::Success,
                        "fail" => PillTone::Danger,
                        "running" => PillTone::Info,
                        _ => PillTone::Warning,
                    },
                    palette,
                    None,
                ))
                .child(
                    div()
                        .font_family(theme.typography.mono_family.clone())
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(run.git_ref.clone()),
                ),
        );
    }

    // Existing checks list
    if !ps.repo_draft.checks.is_empty() {
        card = card.child(v_flex().gap_1p5().children(
            ps.repo_draft.checks.iter().enumerate().map(|(i, c)| {
                let is_off = c.off.unwrap_or(false);
                h_flex()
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
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(palette.text_main)
                                            .child(c.name.clone()),
                                    )
                                    .when(is_off, |row| {
                                        row.child(pill_badge("꺼짐", PillTone::Neutral, palette, None))
                                    }),
                            )
                            .child(
                                div()
                                    .font_family(theme.typography.mono_family.clone())
                                    .text_xs()
                                    .text_color(palette.text_muted)
                                    .child(c.cmd.clone()),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(toggle_switch(
                                format!("chk-toggle-{i}"),
                                !is_off,
                                if is_off { "꺼짐" } else { "켜짐" },
                                palette,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(item) =
                                        this.project_settings_state.repo_draft.checks.get_mut(i)
                                    {
                                        item.off = if is_off { None } else { Some(true) };
                                        if is_off {
                                            this.project_settings_state.repo_draft.ci = false;
                                            this.project_settings_state.prefer_local_checks = true;
                                        }
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(
                                Button::new(format!("chk-del-{i}"))
                                    .secondary()
                                    .label("삭제")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if i < this.project_settings_state.repo_draft.checks.len() {
                                            this.project_settings_state.repo_draft.checks.remove(i);
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
            }),
        ));
    }

    // Add check form
    card = card.child(setting_row(
        "검사 명령 추가",
        None,
        h_flex()
            .gap_2()
            .items_center()
            .child(div().w(px(120.0)).child(Input::new(&ps.inputs.check_name)))
            .child(div().flex_1().child(Input::new(&ps.inputs.check_cmd)))
            .child(div().w(px(110.0)).child(Input::new(&ps.inputs.check_dir)))
            .child(
                Button::new("chk-add-btn")
                    .secondary()
                    .icon(IconName::Plus)
                    .label("추가")
                    .on_click(cx.listener(|this, _, window, cx| {
                        let name = this
                            .project_settings_state
                            .inputs
                            .check_name
                            .read(cx)
                            .value()
                            .trim()
                            .to_string();
                        let cmd = this
                            .project_settings_state
                            .inputs
                            .check_cmd
                            .read(cx)
                            .value()
                            .trim()
                            .to_string();
                        let dir = this
                            .project_settings_state
                            .inputs
                            .check_dir
                            .read(cx)
                            .value()
                            .trim()
                            .to_string();
                        if !name.is_empty() && !cmd.is_empty() {
                            this.project_settings_state.repo_draft.ci = false;
                            this.project_settings_state.prefer_local_checks = true;
                            this.project_settings_state.repo_draft.checks.push(CheckCmd {
                                name,
                                cmd,
                                dir: if dir.is_empty() { None } else { Some(dir) },
                                off: None,
                                reason: None,
                            });
                            this.project_settings_state
                                .inputs
                                .check_name
                                .update(cx, |s, cx| s.set_value("", window, cx));
                            this.project_settings_state
                                .inputs
                                .check_cmd
                                .update(cx, |s, cx| s.set_value("", window, cx));
                            this.project_settings_state
                                .inputs
                                .check_dir
                                .update(cx, |s, cx| s.set_value("", window, cx));
                            cx.notify();
                        }
                    })),
            )
            .into_any_element(),
        palette,
    ));

    card.into_any_element()
}

fn render_repo_review_section(shell: &DesktopShell, palette: &TpPalette) -> AnyElement {
    let ps = &shell.project_settings_state;
    section_card(
        "리뷰 설정",
        ps.repo_info.as_ref().map(|info| {
            if info.review_md {
                "이 레포에 REVIEW.md 파일이 있어요.".to_string()
            } else {
                "REVIEW.md 파일이 없어요. 기본 리뷰 기준을 사용해요.".to_string()
            }
        }),
        None,
        palette,
    )
    .child(setting_row_with_tip(
        "수정 왕복 한도",
        None,
        Some((
            "repo-rework-rounds-tip",
            "비우면 전역 설정을 따라요. 0 = 제한 없음.",
        )),
        unit_input_row(
            Input::new(&ps.inputs.repo_rework_rounds).into_any_element(),
            100.0,
            "회",
            Some("비움 = 전역 · 0 = 무제한"),
            palette,
        ),
        palette,
    ))
    .into_any_element()
}

fn render_repo_garden_section(
    shell: &DesktopShell,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let ps = &shell.project_settings_state;
    let g = ps.repo_draft.garden.clone().unwrap_or_default();

    section_card(
        "정원사 (Gardener)",
        None,
        None,
        palette,
    )
    .child(setting_row(
        "정원사 활성화",
        None,
        {
            let cur = g.enabled;
            toggle_switch(
                "repo-garden-en",
                cur,
                if cur { "켜짐" } else { "꺼짐" },
                palette,
                cx.listener(move |this, _, _, cx| {
                    let entry = this
                        .project_settings_state
                        .repo_draft
                        .garden
                        .get_or_insert_with(RepoGardenConf::default);
                    entry.enabled = !cur;
                    cx.notify();
                }),
            )
        },
        palette,
    ))
    .child(setting_row(
        "실행 모드",
        None,
        {
            let shell_weak = cx.entity().downgrade();
            segmented_control(
                "repo-garden-mode",
                &[
                    SegmentedOption::new(GardenMode::Propose, "제안 승인 (propose)"),
                    SegmentedOption::new(GardenMode::AutoTicket, "자동 발행 (auto_ticket)"),
                ],
                &g.mode,
                palette,
                move |m, _, _, cx| {
                    let _ = shell_weak.update(cx, |this, cx| {
                        let entry = this
                            .project_settings_state
                            .repo_draft
                            .garden
                            .get_or_insert_with(RepoGardenConf::default);
                        entry.mode = m;
                        cx.notify();
                    });
                },
            )
        },
        palette,
    ))
    .child(setting_row(
        "주기",
        None,
        {
            let shell_weak = cx.entity().downgrade();
            segmented_control(
                "repo-garden-iv",
                &[
                    SegmentedOption::new(GardenInterval::Daily, "매일"),
                    SegmentedOption::new(GardenInterval::Weekly, "매주"),
                    SegmentedOption::new(GardenInterval::Biweekly, "격주"),
                    SegmentedOption::new(GardenInterval::Monthly, "매월"),
                ],
                &g.interval,
                palette,
                move |iv, _, _, cx| {
                    let _ = shell_weak.update(cx, |this, cx| {
                        let entry = this
                            .project_settings_state
                            .repo_draft
                            .garden
                            .get_or_insert_with(RepoGardenConf::default);
                        entry.interval = iv;
                        cx.notify();
                    });
                },
            )
        },
        palette,
    ))
    .child(setting_row_with_tip(
        "회당 최대 발행 티켓",
        None,
        Some((
            "repo-garden-max-prs-tip",
            "한 번의 정원사 실행에서 발행할 최대 티켓 수예요.",
        )),
        unit_input_row(
            Input::new(&ps.inputs.garden_max_prs).into_any_element(),
            90.0,
            "개",
            Some("1–10"),
            palette,
        ),
        palette,
    ))
    .child(setting_row_with_tip(
        "최소 반복 PR 수",
        None,
        Some((
            "repo-garden-min-occ-tip",
            "서로 다른 PR에서 이 횟수 이상 반복된 실수만 티켓으로 만들어요.",
        )),
        unit_input_row(
            Input::new(&ps.inputs.garden_min_occ).into_any_element(),
            90.0,
            "회",
            Some("1–20"),
            palette,
        ),
        palette,
    ))
    .child(setting_row_with_tip(
        "최소 머지 PR 수",
        None,
        Some((
            "repo-garden-min-merged-tip",
            "지난 실행 이후 머지된 PR이 이 수 이상이거나 새 열린 지적이 있어야 실행해요.",
        )),
        unit_input_row(
            Input::new(&ps.inputs.garden_min_merged).into_any_element(),
            90.0,
            "개",
            Some("0–100"),
            palette,
        ),
        palette,
    ))
    .child(setting_row(
        "분석 대상 (scope)",
        Some("하나 이상 선택해야 해요.".to_string()),
        {
            let mut row = h_flex().flex_wrap().gap_3();
            for (key, label) in GARDEN_SCOPE_OPTIONS {
                let checked = g.scope.iter().any(|s| s == *key);
                let is_last_checked = checked && g.scope.len() == 1;
                let id = gpui_kit::SharedString::from(format!("repo-garden-scope-{key}"));
                let toggle = if is_last_checked {
                    toggle_switch_disabled(id, true, true, *label, palette, |_, _, _| {})
                } else {
                    let key_owned = (*key).to_string();
                    toggle_switch(
                        id,
                        checked,
                        *label,
                        palette,
                        cx.listener(move |this, _, _, cx| {
                            let entry = this
                                .project_settings_state
                                .repo_draft
                                .garden
                                .get_or_insert_with(RepoGardenConf::default);
                            toggle_garden_scope(&mut entry.scope, &key_owned, !checked);
                            cx.notify();
                        }),
                    )
                };
                row = row.child(toggle);
            }
            row.into_any_element()
        },
        palette,
    ))
    .child(setting_row(
        "수동 /no-prose 감사 허용",
        Some("정기 실행에는 넣지 않고, 수동 버튼이나 CLI(tp gardener prose-audit)로 실행할 때만 사용해요.".to_string()),
        {
            let cur = g.prose_audit;
            toggle_switch(
                "repo-garden-prose-audit",
                cur,
                if cur { "허용" } else { "꺼짐" },
                palette,
                cx.listener(move |this, _, _, cx| {
                    let entry = this
                        .project_settings_state
                        .repo_draft
                        .garden
                        .get_or_insert_with(RepoGardenConf::default);
                    entry.prose_audit = !cur;
                    cx.notify();
                }),
            )
        },
        palette,
    ))
    .child(
        div()
            .text_size(text_badge_size())
            .text_color(palette.text_muted)
            .child("수동 /no-prose 감사 티켓 발행은 웹 설정 또는 CLI(tp gardener prose-audit)에서 실행할 수 있어요."),
    )
    .into_any_element()
}

fn render_repo_deploy_section(
    shell: &DesktopShell,
    cfg: &ConfigState,
    palette: &TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let ps = &shell.project_settings_state;
    let Some(dep) = &ps.repo_draft.deploy else {
        return section_card(
            "배포 규칙",
            Some("이 레포에는 배포 규칙이 없어요. 규칙을 추가하면 staging/prod 자동 배포와 열차를 쓸 수 있어요.".to_string()),
            Some(
                Button::new("repo-deploy-create")
                    .primary()
                    .icon(IconName::Plus)
                    .label("배포 규칙 만들기")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.project_settings_state
                            .inputs
                            .apply_to_repo(&mut this.project_settings_state.repo_draft, cx);
                        let rule = RepoDeployRule {
                            modes: Some(vec!["staging".to_string(), "promote".to_string()]),
                            merge: Some("squash".to_string()),
                            train: Some(false),
                            staging: Some(RepoDeployStaging {
                                branch: "staging".to_string(),
                                pipeline: None,
                            }),
                            prod: RepoDeployProd {
                                branch: "main".to_string(),
                                ..RepoDeployProd::default()
                            },
                            ..RepoDeployRule::default()
                        };
                        this.project_settings_state.repo_draft.deploy = Some(rule);
                        let draft_clone = this.project_settings_state.repo_draft.clone();
                        this.project_settings_state
                            .inputs
                            .sync_from_repo(&draft_clone, window, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            palette,
        )
        .into_any_element();
    };

    let active_modes = dep.modes.clone().unwrap_or_default();
    let train = dep.train.unwrap_or(false);
    let cur_merge = dep.merge.clone().unwrap_or_else(|| "merge".to_string());
    let cur_version = dep.version.clone().unwrap_or_default();
    let verify_kind = if dep.prod.pipeline.is_some() {
        "pipeline"
    } else if dep.prod.workflow.is_some() {
        "workflow"
    } else if dep.prod.release.unwrap_or(false) {
        "release"
    } else {
        ""
    };

    section_card(
        "배포 규칙",
        Some("staging/prod 브랜치, 배포 모드, 머지 방식, 반영 확인 방법을 설정해요.".to_string()),
        Some(
            Button::new("repo-deploy-delete")
                .secondary()
                .label("규칙 삭제")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.project_settings_state.repo_draft.deploy = None;
                    cx.notify();
                }))
                .into_any_element(),
        ),
        palette,
    )
    .child(setting_row(
        "배포 모드",
        None,
        h_flex()
            .gap_1p5()
            .flex_wrap()
            .children(cfg.modes.iter().map(|m| {
                let active = active_modes.contains(m);
                let m_val = m.clone();
                let btn = Button::new(format!("dep-mode-{m}")).label(m.clone());
                let btn = if active { btn.primary() } else { btn.secondary() };
                btn.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(d) = this.project_settings_state.repo_draft.deploy.as_mut() {
                        let modes = d.modes.get_or_insert_with(Vec::new);
                        if let Some(pos) = modes.iter().position(|x| x == &m_val) {
                            modes.remove(pos);
                        } else {
                            modes.push(m_val.clone());
                        }
                    }
                    cx.notify();
                }))
            }))
            .into_any_element(),
        palette,
    ))
    .child(setting_row(
        "배포 열차 참여",
        None,
        toggle_switch(
            "dep-train-toggle",
            train,
            if train { "참여" } else { "참여 안 함" },
            palette,
            cx.listener(move |this, _, _, cx| {
                if let Some(d) = this.project_settings_state.repo_draft.deploy.as_mut() {
                    d.train = Some(!train);
                }
                cx.notify();
            }),
        ),
        palette,
    ))
    .child(setting_row(
        "staging 브랜치 · 파이프라인",
        None,
        h_flex()
            .gap_2()
            .child(div().flex_1().child(Input::new(&ps.inputs.deploy_staging_branch)))
            .child(div().flex_1().child(Input::new(&ps.inputs.deploy_staging_pipeline)))
            .into_any_element(),
        palette,
    ))
    .child(setting_row(
        "중간 브랜치 (via)",
        None,
        Input::new(&ps.inputs.deploy_via).into_any_element(),
        palette,
    ))
    .child(setting_row(
        "prod 브랜치",
        None,
        Input::new(&ps.inputs.deploy_prod_branch).into_any_element(),
        palette,
    ))
    .child(setting_row(
        "반영 확인 방식",
        None,
        v_flex()
            .gap_2()
            .child({
                let shell_weak = cx.entity().downgrade();
                segmented_control(
                    "dep-verify",
                    &[
                        SegmentedOption::new("pipeline", "CodePipeline"),
                        SegmentedOption::new("workflow", "GitHub Actions"),
                        SegmentedOption::new("release", "GitHub Release"),
                        SegmentedOption::new("", "확인 안 함"),
                    ],
                    &verify_kind,
                    palette,
                    move |v_str, _, _, cx| {
                        if verify_kind == v_str {
                            return;
                        }
                        let _ = shell_weak.update(cx, |this, cx| {
                            if let Some(d) =
                                this.project_settings_state.repo_draft.deploy.as_mut()
                            {
                                d.prod.pipeline = None;
                                d.prod.workflow = None;
                                d.prod.release = None;
                                match v_str {
                                    "pipeline" => d.prod.pipeline = Some(String::new()),
                                    "workflow" => d.prod.workflow = Some(String::new()),
                                    "release" => d.prod.release = Some(true),
                                    _ => {}
                                }
                            }
                            cx.notify();
                        });
                    },
                )
            })
            .when(matches!(verify_kind, "pipeline" | "workflow"), |col| {
                col.child(Input::new(&ps.inputs.deploy_prod_verify))
            })
            .into_any_element(),
        palette,
    ))
    .child(setting_row(
        "머지 방식 · 버전",
        None,
        h_flex()
            .gap_2()
            .flex_wrap()
            .children(cfg.merges.iter().map(|m| {
                let sel = cur_merge == *m;
                let mv = m.clone();
                let btn = Button::new(format!("dep-merge-{m}")).label(m.clone());
                let btn = if sel { btn.primary() } else { btn.secondary() };
                btn.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(d) = this.project_settings_state.repo_draft.deploy.as_mut() {
                        d.merge = Some(mv.clone());
                    }
                    cx.notify();
                }))
            }))
            .children(cfg.versions.iter().map(|v| {
                let sel = cur_version == *v;
                let vv = v.clone();
                let btn = Button::new(format!("dep-ver-{v}")).label(v.clone());
                let btn = if sel { btn.primary() } else { btn.secondary() };
                btn.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(d) = this.project_settings_state.repo_draft.deploy.as_mut() {
                        d.version = if sel { None } else { Some(vv.clone()) };
                    }
                    cx.notify();
                }))
            }))
            .into_any_element(),
        palette,
    ))
    .child(setting_row(
        "프리뷰 라벨 · 메모",
        None,
        v_flex()
            .gap_2()
            .child(Input::new(&ps.inputs.deploy_preview_label))
            .child(Textarea::new(&ps.inputs.deploy_note).h(px(70.0)))
            .into_any_element(),
        palette,
    ))
    .into_any_element()
}

fn apply_repo_agent_tool_change(agent: &mut Option<AgentConf>, tool: String) {
    let entry = agent.get_or_insert_with(AgentConf::default);
    entry.tool = Some(tool);
    entry.model = None;
    entry.effort = None;
}

fn apply_notion_draft_reset(
    slot: &mut Option<NotionFilters>,
    next: Option<NotionFilters>,
) -> String {
    let contains = next
        .as_ref()
        .and_then(|n| n.contains_text.clone())
        .unwrap_or_default();
    *slot = next;
    contains
}

const GARDEN_SCOPE_OPTIONS: &[(&str, &str)] = &[
    ("findings", "리뷰 지적 (findings)"),
    ("checks", "로컬 체크 (checks)"),
    ("reverts", "리버트 커밋 (reverts)"),
];

fn toggle_garden_scope(scope: &mut Vec<String>, item: &str, checked: bool) {
    if !checked && scope.len() <= 1 && scope.iter().any(|s| s == item) {
        return;
    }
    let next: Vec<String> = GARDEN_SCOPE_OPTIONS
        .iter()
        .map(|(k, _)| *k)
        .filter(|k| {
            if *k == item {
                checked
            } else {
                scope.iter().any(|s| s == k)
            }
        })
        .map(ToOwned::to_owned)
        .collect();
    if !next.is_empty() {
        *scope = next;
    }
}

fn garden_input_values(garden: Option<&RepoGardenConf>) -> [String; 3] {
    let Some(g) = garden else {
        return [String::new(), String::new(), String::new()];
    };
    let val_to_str = |v: &Option<serde_json::Value>| -> String {
        v.as_ref()
            .and_then(|x| {
                x.as_u64()
                    .map(|n| n.to_string())
                    .or_else(|| x.as_str().map(ToOwned::to_owned))
            })
            .unwrap_or_default()
    };
    [
        val_to_str(&g.max_prs),
        val_to_str(&g.min_occurrences),
        val_to_str(&g.min_merged_prs),
    ]
}

fn apply_garden_inputs(
    garden: &mut Option<RepoGardenConf>,
    max_prs_raw: &str,
    min_occ_raw: &str,
    min_merged_raw: &str,
) {
    let parse_garden_num = |raw: &str| -> Option<serde_json::Value> {
        let v = raw.trim();
        if v.is_empty() {
            None
        } else if let Ok(n) = v.parse::<u32>() {
            Some(serde_json::json!(n))
        } else {
            Some(serde_json::json!(v))
        }
    };
    let gm_prs = parse_garden_num(max_prs_raw);
    let gm_occ = parse_garden_num(min_occ_raw);
    let gm_merged = parse_garden_num(min_merged_raw);
    if garden.is_some() || gm_prs.is_some() || gm_occ.is_some() || gm_merged.is_some() {
        let g = garden.get_or_insert_with(RepoGardenConf::default);
        g.max_prs = gm_prs;
        g.min_occurrences = gm_occ;
        g.min_merged_prs = gm_merged;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tp_core::serialize_repo_draft;

    #[test]
    fn repo_without_garden_stays_clean_after_sync_and_apply() {
        let orig = RepoConf {
            path: Some("/repo/app".to_string()),
            garden: None,
            ..RepoConf::default()
        };
        let [max_prs, min_occ, min_merged] = garden_input_values(orig.garden.as_ref());
        assert_eq!(max_prs, "");
        assert_eq!(min_occ, "");
        assert_eq!(min_merged, "");

        let mut draft = orig.clone();
        apply_garden_inputs(&mut draft.garden, &max_prs, &min_occ, &min_merged);
        assert!(draft.garden.is_none());
        assert_eq!(serialize_repo_draft(&draft), serialize_repo_draft(&orig));
    }

    #[test]
    fn repo_with_garden_round_trips_and_omits_empty_optional_numbers() {
        let orig = RepoConf {
            garden: Some(RepoGardenConf::default()),
            ..RepoConf::default()
        };
        let [max_prs, min_occ, min_merged] = garden_input_values(orig.garden.as_ref());
        assert_eq!([max_prs.as_str(), min_occ.as_str(), min_merged.as_str()], ["1", "2", "1"]);

        let mut draft = orig.clone();
        apply_garden_inputs(&mut draft.garden, &max_prs, &min_occ, &min_merged);
        assert_eq!(serialize_repo_draft(&draft), serialize_repo_draft(&orig));

        // Enabling garden on a repo with empty inputs omits null numeric fields from JSON.
        let mut enabled_draft = RepoConf {
            garden: Some(RepoGardenConf {
                enabled: true,
                ..RepoGardenConf::default()
            }),
            ..RepoConf::default()
        };
        apply_garden_inputs(&mut enabled_draft.garden, "", "", "");
        let serialized = serialize_repo_draft(&enabled_draft);
        let garden_obj = serialized.get("garden").and_then(|v| v.as_object()).unwrap();
        assert_eq!(garden_obj.get("enabled"), Some(&serde_json::json!(true)));
        assert!(!garden_obj.contains_key("max_prs"));
        assert!(!garden_obj.contains_key("min_occurrences"));
        assert!(!garden_obj.contains_key("min_merged_prs"));
    }

    #[test]
    fn repo_garden_prose_audit_and_scope_round_trip_and_min_one_invariant() {
        let orig = RepoConf {
            garden: Some(RepoGardenConf {
                enabled: true,
                prose_audit: true,
                scope: vec!["findings".to_string(), "reverts".to_string()],
                ..RepoGardenConf::default()
            }),
            ..RepoConf::default()
        };
        let [max_prs, min_occ, min_merged] = garden_input_values(orig.garden.as_ref());
        let mut draft = orig.clone();
        apply_garden_inputs(&mut draft.garden, &max_prs, &min_occ, &min_merged);
        // Clean round-trip preserves prose_audit and scope.
        assert_eq!(serialize_repo_draft(&draft), serialize_repo_draft(&orig));

        // Toggling prose_audit makes the draft dirty.
        let mut toggled_audit = draft.clone();
        toggled_audit.garden.as_mut().unwrap().prose_audit = false;
        assert_ne!(
            serialize_repo_draft(&toggled_audit),
            serialize_repo_draft(&orig)
        );
        assert_eq!(
            serialize_repo_draft(&toggled_audit)["garden"]["prose_audit"],
            serde_json::json!(false)
        );

        // Scope toggle maintains canonical order and enforces at least 1 selected item.
        let scope = &mut draft.garden.as_mut().unwrap().scope;
        toggle_garden_scope(scope, "checks", true);
        assert_eq!(scope, &vec!["findings", "checks", "reverts"]);

        toggle_garden_scope(scope, "checks", false);
        assert_eq!(scope, &vec!["findings", "reverts"]);

        toggle_garden_scope(scope, "reverts", false);
        assert_eq!(scope, &vec!["findings"]);

        // Cannot remove the last remaining scope item.
        toggle_garden_scope(scope, "findings", false);
        assert_eq!(scope, &vec!["findings"]);
    }

    fn make_check(name: &str, cmd: &str, off: Option<bool>) -> CheckCmd {
        CheckCmd {
            name: name.to_string(),
            cmd: cmd.to_string(),
            dir: None,
            off,
            reason: None,
        }
    }

    #[test]
    fn check_mode_derives_and_enforces_mutual_exclusivity_without_deleting_checks() {
        let mut draft = RepoConf {
            ci: false,
            checks: vec![make_check("test", "pytest", None)],
            ..RepoConf::default()
        };
        assert_eq!(derive_check_mode(draft.ci, &draft.checks), CheckMode::Local);

        // Switching to CI disables enabled checks instead of deleting them and removes blanks.
        draft.checks.push(make_check("", "", None));
        let mut prefer_local = true;
        apply_check_mode(&mut draft, CheckMode::Ci, &mut prefer_local);
        assert!(draft.ci);
        assert!(!prefer_local);
        assert_eq!(draft.checks.len(), 1);
        assert_eq!(draft.checks[0].name, "test");
        assert_eq!(draft.checks[0].off, Some(true));
        assert_eq!(derive_check_mode(draft.ci, &draft.checks), CheckMode::Ci);

        // Switching to Local clears ci and keeps prefer_local true even while checks are still off.
        apply_check_mode(&mut draft, CheckMode::Local, &mut prefer_local);
        assert!(!draft.ci);
        assert!(prefer_local);
        assert_eq!(draft.checks[0].off, Some(true));

        // Switching to None clears ci, drops blanks, and turns off enabled checks without deleting them.
        draft.checks[0].off = None;
        draft.checks.push(make_check(" ", " ", None));
        apply_check_mode(&mut draft, CheckMode::None, &mut prefer_local);
        assert!(!draft.ci);
        assert!(!prefer_local);
        assert_eq!(draft.checks.len(), 1);
        assert_eq!(draft.checks[0].off, Some(true));
        assert_eq!(derive_check_mode(draft.ci, &draft.checks), CheckMode::None);
    }

    #[test]
    fn repo_agent_tool_change_clears_model_and_effort() {
        let mut agent = Some(AgentConf {
            tool: Some("claude".to_string()),
            model: Some("sonnet".to_string()),
            effort: Some("high".to_string()),
            ..AgentConf::default()
        });
        apply_repo_agent_tool_change(&mut agent, "codex".to_string());
        let updated = agent.expect("agent conf should remain populated");
        assert_eq!(updated.tool.as_deref(), Some("codex"));
        assert!(updated.model.is_none());
        assert!(updated.effort.is_none());
    }

    #[test]
    fn resetting_notion_draft_clears_contains_text_input() {
        let mut slot = Some(NotionFilters {
            connection_id: "conn-1".to_string(),
            data_source_id: "ds-1".to_string(),
            contains_property: Some("Title".to_string()),
            contains_text: Some("TP-".to_string()),
            ..NotionFilters::empty()
        });

        // Switching connection/data source clears contains_text and returns empty widget value.
        let mut next = NotionFilters::empty();
        next.connection_id = "conn-2".to_string();
        let widget_val = apply_notion_draft_reset(&mut slot, Some(next));
        assert_eq!(widget_val, "");
        assert_eq!(
            slot.as_ref().and_then(|n| n.contains_text.as_deref()),
            None
        );

        // Switching source away from Notion clears both slot and widget value.
        let cleared_val = apply_notion_draft_reset(&mut slot, None);
        assert_eq!(cleared_val, "");
        assert!(slot.is_none());
    }

    #[test]
    fn repo_global_work_pool_status_reflects_inheritance_and_override() {
        use tp_core::{AGENT_MODE_POOL, AgentPoolEntry};

        let mut global = GlobalConf {
            agent: "codex".to_string(),
            ..GlobalConf::default()
        };
        assert_eq!(
            repo_global_work_pool_status(&global, None),
            RepoGlobalWorkPoolStatus::Inactive
        );

        global.agents.insert(
            "work".to_string(),
            AgentConf {
                mode: Some(AGENT_MODE_POOL.to_string()),
                pool: vec![
                    AgentPoolEntry {
                        tool: "claude".to_string(),
                        model: Some("opus".to_string()),
                        effort: Some("medium".to_string()),
                        ultracode: None,
                    },
                    AgentPoolEntry {
                        tool: "codex".to_string(),
                        model: Some("gpt-5.4".to_string()),
                        effort: Some("high".to_string()),
                        ultracode: None,
                    },
                ],
                ..AgentConf::default()
            },
        );
        assert_eq!(
            repo_global_work_pool_status(&global, None),
            RepoGlobalWorkPoolStatus::Inheriting(vec![
                "claude · opus · medium".to_string(),
                "codex · gpt-5.4 · high".to_string(),
            ])
        );
        assert_eq!(
            repo_global_work_pool_status(&global, Some(&AgentConf::default())),
            RepoGlobalWorkPoolStatus::Inheriting(vec![
                "claude · opus · medium".to_string(),
                "codex · gpt-5.4 · high".to_string(),
            ])
        );
        let override_agent = AgentConf {
            tool: Some("agy".to_string()),
            ..AgentConf::default()
        };
        assert_eq!(
            repo_global_work_pool_status(&global, Some(&override_agent)),
            RepoGlobalWorkPoolStatus::Overridden
        );
    }
}
