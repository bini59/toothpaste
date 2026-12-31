use crate::shell::{DesktopShell, ProjectTab, SettingsCallback, ShellAsyncEvent};
use crate::theme::TpTheme;
use crate::ui::{PendingInputSync, PillTone, pill_badge, text_secondary_size};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    Disableable as _, Icon, IconName, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, hsla, prelude::FluentBuilder as _, px, rems,
};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::time::Duration;
use tokio::task::AbortHandle;
use tp_core::{
    ConfigChange, ConfigUpdateItem, CoreError, NotionAccounts, NotionChoice, NotionFilters,
    NotionPreview, NotionProperty, ONBOARD_REPO_ROLES, OnboardAsanaProjectsResponse,
    OnboardCheckPathRequest, OnboardCloneJob, OnboardCloneRequest, OnboardCloneStatus,
    OnboardCreateRepoSpec, OnboardGithubRepo, OnboardGithubReposResponse, OnboardPathCheck,
    ProjectDraft, RequestSlot, RequestToken, build_create_repo_request,
    default_repo_name_from_github, extract_owner_suggestions, format_config_value,
    normalize_draft_role, resolve_draft_create_repo_spec, slugify_project_id,
    validate_create_repo_description, validate_create_repo_name, validate_create_repo_owner,
    validate_notion_filters, validate_project_id, validate_repo_name,
};

const STEP_TITLES: [&str; 5] = ["이름", "작업 소스", "소스 설정", "레포", "확인"];
const CLONE_POLL_INTERVAL_SECS: u64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardSource {
    Asana,
    Github,
    Notion,
    None,
}

impl OnboardSource {
    pub const ALL: [Self; 4] = [Self::Asana, Self::Github, Self::Notion, Self::None];

    pub fn as_api_str(self) -> &'static str {
        match self {
            Self::Asana => "asana",
            Self::Github => "github",
            Self::Notion => "notion",
            Self::None => "none",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Asana => "Asana 프로젝트",
            Self::Github => "GitHub 이슈 (tp 라벨)",
            Self::Notion => "Notion 데이터베이스",
            Self::None => "없음",
        }
    }

    pub fn summary_label(self) -> &'static str {
        match self {
            Self::Asana => "Asana 프로젝트",
            Self::Github => "GitHub 이슈",
            Self::Notion => "Notion 데이터베이스",
            Self::None => "없음",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Asana => "Asana 프로젝트에서 나에게 배정된 작업",
            Self::Github => "프로젝트 레포의 열린 이슈 중 tp 라벨이 붙은 것",
            Self::Notion => "공유한 DB에서 담당자·태그·상태 조건에 맞는 페이지",
            Self::None => "티켓 없이 채팅과 레포 설정만 써요",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckoutMode {
    Clone,
    Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoPickerMode {
    Existing,
    Create,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedDraftRepo {
    pub github: String,
    pub name: String,
    pub description: String,
    pub role: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardAddedRepo {
    pub name: String,
    pub github: String,
    pub description: String,
    pub path: String,
    pub role: String,
    pub registered: bool,
}

pub struct OnboardInputs {
    pub project_name: Entity<InputState>,
    pub project_id: Entity<InputState>,
    pub asana_search: Entity<InputState>,
    pub notion_contains_text: Entity<InputState>,
    pub repo_search: Entity<InputState>,
    pub repo_name: Entity<InputState>,
    pub repo_desc: Entity<InputState>,
    pub repo_path: Entity<InputState>,
    pub create_owner: Entity<InputState>,
    pub create_name: Entity<InputState>,
    pub create_desc: Entity<InputState>,
}

#[derive(Default)]
pub struct NotionPreviewSlot {
    pub preview: Option<NotionPreview>,
    slot: RequestSlot<()>,
}

impl NotionPreviewSlot {
    pub fn is_busy(&self) -> bool {
        self.slot.is_in_flight()
    }

    pub fn invalidate(&mut self) {
        self.slot.invalidate();
        self.preview = None;
    }

    pub fn begin(&mut self) -> RequestToken {
        self.preview = None;
        self.slot.begin()
    }

    pub fn apply(
        &mut self,
        token: RequestToken,
        res: Result<NotionPreview, String>,
    ) -> Option<Result<(), String>> {
        self.slot.finish(token)?;
        match res {
            Ok(prev) => {
                self.preview = Some(prev);
                Some(Ok(()))
            }
            Err(err) => Some(Err(err)),
        }
    }
}

pub struct OnboardModalState {
    pub instance_id: u64,
    pub step: usize,
    pub from_draft: bool,
    pub draft_description: Option<String>,
    pub pending_draft_reconcile: Option<ProjectDraft>,
    pub origin_global_chat: bool,

    // Step 0: Name & ID
    pub name: String,
    pub custom_id: String,
    pub custom_id_edited: bool,

    // Step 1: Source
    pub source: Option<OnboardSource>,

    // Step 2: Source config (Asana / Notion)
    pub asana_response: Option<OnboardAsanaProjectsResponse>,
    pub asana_req: RequestSlot<()>,
    pub asana_search: String,
    pub asana_gid: String,

    pub notion: NotionFilters,
    pub notion_accounts: Option<NotionAccounts>,
    pub notion_accounts_loading: bool,
    pub notion_sources: Vec<NotionChoice>,
    pub notion_people: Vec<NotionChoice>,
    pub notion_properties: Vec<NotionProperty>,
    pub notion_rows: Vec<NotionChoice>,
    pub notion_preview: NotionPreviewSlot,
    pub notion_error: Option<String>,
    pub notion_advanced_open: bool,

    // Step 3: Repos
    pub github_repos: Option<OnboardGithubReposResponse>,
    pub github_req: RequestSlot<()>,
    pub repo_picker_mode: RepoPickerMode,
    pub repo_search: String,
    pub selected_gh: Option<OnboardGithubRepo>,
    pub repo_name: String,
    pub repo_desc: String,
    pub pending_role: String,
    pub pending_default: bool,
    pub checkout_mode: CheckoutMode,
    pub repo_path: String,
    pub path_check: Option<OnboardPathCheck>,
    pub checked_path: String,
    pub clone_job: Option<OnboardCloneJob>,
    pub clone_poll_abort: Option<AbortHandle>,
    pub clone_preview_abort: Option<AbortHandle>,
    pub clone_preview_req: RequestSlot<()>,
    pub clone_preview_path: String,
    pub clone_preview_exists: Option<bool>,
    pub repo_req: RequestSlot<()>,
    pub repo_error: Option<String>,
    pub repo_inputs_sync: PendingInputSync,
    pub create_owner: String,
    pub create_name: String,
    pub create_desc: String,
    pub create_private: bool,
    pub create_init_readme: bool,
    pub create_role: String,
    pub create_default: bool,
    pub creating_repo: bool,
    pub create_error: Option<String>,
    pub suggested_repos: Vec<SuggestedDraftRepo>,
    pub suggested_create_repos: Vec<OnboardCreateRepoSpec>,
    pub added_repos: Vec<OnboardAddedRepo>,
    pub default_repo: String,

    // Step 4: Confirm & Save
    pub dry_run_changes: Option<Vec<ConfigChange>>,
    pub errors: Vec<String>,
    pub busy: bool,

    pub inputs: OnboardInputs,
    _subscriptions: Vec<Subscription>,
}

impl Drop for OnboardModalState {
    fn drop(&mut self) {
        self.abort_clone_polling();
        self.clear_clone_preview();
    }
}

impl OnboardModalState {
    pub fn abort_clone_polling(&mut self) {
        if let Some(handle) = self.clone_poll_abort.take() {
            handle.abort();
        }
    }

    pub fn clear_clone_preview(&mut self) {
        if let Some(handle) = self.clone_preview_abort.take() {
            handle.abort();
        }
        self.clone_preview_req.invalidate();
        self.clone_preview_path.clear();
        self.clone_preview_exists = None;
    }

    pub fn effective_project_id(&self) -> String {
        if self.custom_id_edited && !self.custom_id.is_empty() {
            self.custom_id.clone()
        } else {
            slugify_project_id(&self.name)
        }
    }

    pub fn is_cloning(&self) -> bool {
        self.clone_job
            .as_ref()
            .is_some_and(|j| j.status == OnboardCloneStatus::Running)
    }

    pub fn taken_repo_names<'a>(&'a self, existing_repos: &'a [String]) -> Vec<&'a str> {
        existing_repos
            .iter()
            .map(String::as_str)
            .chain(self.added_repos.iter().map(|r| r.name.as_str()))
            .collect()
    }

    pub fn selected_repo_name_error(&self, existing_repos: &[String]) -> Option<&'static str> {
        let taken = self.taken_repo_names(existing_repos);
        validate_repo_name(&self.repo_name, &taken)
    }

    pub fn can_add_selected_repo(&self, existing_repos: &[String]) -> bool {
        self.selected_gh.is_some()
            && self.selected_repo_name_error(existing_repos).is_none()
            && !self.is_cloning()
            && self
                .path_check
                .as_ref()
                .is_some_and(|c| c.matches && self.checked_path == self.repo_path.trim())
    }

    pub fn step_error(&self, existing_project_ids: &[&str]) -> Option<&'static str> {
        match self.step {
            0 => {
                if self.name.trim().is_empty() {
                    Some("이름을 정해 주세요")
                } else {
                    let pid = self.effective_project_id();
                    validate_project_id(&pid, existing_project_ids)
                }
            }
            1 => {
                if self.source.is_none() {
                    Some("소스를 골라 주세요")
                } else {
                    None
                }
            }
            2 => match self.source {
                Some(OnboardSource::Asana) => {
                    if self.asana_gid.is_empty() {
                        Some("Asana 프로젝트를 골라 주세요")
                    } else {
                        None
                    }
                }
                Some(OnboardSource::Notion) => validate_notion_filters(&self.notion),
                Some(OnboardSource::Github | OnboardSource::None) | None => None,
            },
            3 => {
                if self.selected_gh.is_some() {
                    Some("고른 레포를 추가하거나 선택을 취소해 주세요")
                } else if self.added_repos.is_empty() {
                    Some("레포를 하나 이상 추가해 주세요")
                } else if !self.added_repos.iter().any(|r| r.name == self.default_repo) {
                    Some("기본 레포를 골라 주세요")
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn build_config_updates(&self) -> Vec<ConfigUpdateItem> {
        build_onboard_config_updates(
            &self.effective_project_id(),
            &self.name,
            self.source,
            &self.asana_gid,
            &self.notion,
            &self.added_repos,
            &self.default_repo,
        )
    }

    pub fn invalidate_notion_preview(&mut self) {
        self.notion_preview.invalidate();
        self.notion_error = None;
    }

    pub fn invalidate_repo_requests(&mut self) {
        self.repo_req.invalidate();
    }

    pub fn reset_repo_check(&mut self) {
        self.path_check = None;
        self.checked_path.clear();
        self.repo_error = None;
    }

    pub fn clear_selected_repo(&mut self, window: &mut Window, cx: &mut Context<DesktopShell>) {
        self.abort_clone_polling();
        self.clear_clone_preview();
        self.invalidate_repo_requests();
        self.selected_gh = None;
        self.repo_name.clear();
        self.repo_desc.clear();
        self.pending_role = "app".to_string();
        self.pending_default = false;
        self.repo_path.clear();
        self.clone_job = None;
        self.repo_search.clear();
        self.repo_inputs_sync.clear_pending();
        self.reset_repo_check();
        self.inputs
            .repo_name
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.inputs
            .repo_desc
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.inputs
            .repo_path
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.inputs
            .repo_search
            .update(cx, |s, cx| s.set_value("", window, cx));
    }

    pub fn add_repo(&mut self, repo: OnboardAddedRepo) {
        if self.default_repo.is_empty() {
            self.default_repo = repo.name.clone();
        }
        self.added_repos.push(repo);
    }

    pub fn add_repo_with_default(&mut self, repo: OnboardAddedRepo, make_default: bool) {
        if make_default || self.default_repo.is_empty() {
            self.default_repo = repo.name.clone();
        }
        self.added_repos.push(repo);
    }

    pub fn remove_repo(&mut self, name: &str) {
        self.added_repos.retain(|r| r.name != name);
        if self.default_repo == name {
            self.default_repo = self
                .added_repos
                .first()
                .map(|r| r.name.clone())
                .unwrap_or_default();
        }
    }
}

// ---------------------------------------------------------------------------
// DesktopShell actions for Onboarding Modal
// ---------------------------------------------------------------------------

impl DesktopShell {
    pub(crate) fn open_onboard_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_onboard_modal_inner(None, false, window, cx);
    }

    pub(crate) fn open_onboard_modal_with_draft(
        &mut self,
        draft: ProjectDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_onboard_modal_inner(Some(draft), true, window, cx);
    }

    fn open_onboard_modal_inner(
        &mut self,
        draft: Option<ProjectDraft>,
        origin_global_chat: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.guard_unsaved_image_viewer_navigation(window, cx) {
            return;
        }
        if self.active_client().is_err() {
            return;
        }
        self.switcher_open = false;
        self.more_menu_open = false;
        self.next_modal_id = self.next_modal_id.wrapping_add(1);
        let instance_id = self.next_modal_id;

        let project_name = cx.new(|cx| InputState::new(window, cx).placeholder("예: 마이 앱"));
        let project_id = cx.new(|cx| InputState::new(window, cx).placeholder("예: my-app"));
        let asana_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Asana 프로젝트 검색…"));
        let notion_contains_text =
            cx.new(|cx| InputState::new(window, cx).placeholder("예: TP-"));
        let repo_search = cx
            .new(|cx| InputState::new(window, cx).placeholder("owner/repo 또는 설명으로 검색"));
        let repo_name = cx.new(|cx| InputState::new(window, cx).placeholder("레포 이름"));
        let repo_desc = cx.new(|cx| InputState::new(window, cx).placeholder("설명 (선택)"));
        let repo_path =
            cx.new(|cx| InputState::new(window, cx).placeholder("~/tp-work/repos/my-repo"));
        let create_owner =
            cx.new(|cx| InputState::new(window, cx).placeholder("비워 두면 기본 GitHub 계정"));
        let create_name = cx.new(|cx| InputState::new(window, cx).placeholder("예: my-new-repo"));
        let create_desc = cx.new(|cx| InputState::new(window, cx).placeholder("레포 설명 (선택)"));

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &project_name,
            window,
            |this, entity, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let val = entity.read(cx).value().to_string();
                    if let Some(m) = this.onboard_modal.as_mut() {
                        m.name = val;
                        if !m.custom_id_edited {
                            let slug = slugify_project_id(&m.name);
                            m.inputs
                                .project_id
                                .update(cx, |s, cx| s.set_value(slug, window, cx));
                        }
                        cx.notify();
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &project_id,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let val = entity.read(cx).value().to_string();
                    if let Some(m) = this.onboard_modal.as_mut() {
                        let auto = slugify_project_id(&m.name);
                        if val.is_empty() {
                            m.custom_id.clear();
                            m.custom_id_edited = false;
                        } else if val != auto || m.custom_id_edited {
                            m.custom_id = val;
                            m.custom_id_edited = true;
                        }
                        cx.notify();
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &asana_search,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Some(m) = this.onboard_modal.as_mut()
                {
                    m.asana_search = entity.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &notion_contains_text,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Some(m) = this.onboard_modal.as_mut()
                {
                    let val = entity.read(cx).value().to_string();
                    m.notion.contains_text = if val.trim().is_empty() {
                        None
                    } else {
                        Some(val)
                    };
                    m.invalidate_notion_preview();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &repo_search,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Some(m) = this.onboard_modal.as_mut()
                {
                    m.repo_search = entity.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &repo_name,
            window,
            |this, entity, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    let val = entity.read(cx).value().to_string();
                    if let Some(m) = this.onboard_modal.as_mut()
                        && !m.repo_inputs_sync.should_ignore_change()
                        && m.repo_name != val
                    {
                        m.repo_name = val;
                        if m.checkout_mode == CheckoutMode::Clone {
                            m.abort_clone_polling();
                            m.invalidate_repo_requests();
                            m.clone_job = None;
                            m.repo_path.clear();
                            m.reset_repo_check();
                            m.inputs
                                .repo_path
                                .update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        this.onboard_schedule_clone_preview();
                        cx.notify();
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &repo_desc,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Some(m) = this.onboard_modal.as_mut()
                    && !m.repo_inputs_sync.should_ignore_change()
                {
                    let val = entity.read(cx).value().to_string();
                    if m.repo_desc != val {
                        m.repo_desc = val;
                        cx.notify();
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &repo_path,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Some(m) = this.onboard_modal.as_mut()
                    && !m.repo_inputs_sync.should_ignore_change()
                {
                    let val = entity.read(cx).value().to_string();
                    if m.repo_path != val {
                        m.repo_path = val;
                        m.reset_repo_check();
                        cx.notify();
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &create_owner,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Some(m) = this.onboard_modal.as_mut()
                {
                    m.create_owner = entity.read(cx).value().to_string();
                    m.create_error = None;
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &create_name,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Some(m) = this.onboard_modal.as_mut()
                {
                    m.create_name = entity.read(cx).value().to_string();
                    m.create_error = None;
                    this.onboard_schedule_clone_preview();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &create_desc,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Some(m) = this.onboard_modal.as_mut()
                {
                    m.create_desc = entity.read(cx).value().to_string();
                    m.create_error = None;
                    cx.notify();
                }
            },
        ));

        let mut modal_state = OnboardModalState {
            instance_id,
            step: 0,
            from_draft: draft.is_some(),
            draft_description: None,
            pending_draft_reconcile: None,
            origin_global_chat,
            name: String::new(),
            custom_id: String::new(),
            custom_id_edited: false,
            source: None,
            asana_response: None,
            asana_req: RequestSlot::default(),
            asana_search: String::new(),
            asana_gid: String::new(),
            notion: NotionFilters::empty(),
            notion_accounts: None,
            notion_accounts_loading: false,
            notion_sources: Vec::new(),
            notion_people: Vec::new(),
            notion_properties: Vec::new(),
            notion_rows: Vec::new(),
            notion_preview: NotionPreviewSlot::default(),
            notion_error: None,
            notion_advanced_open: false,
            github_repos: None,
            github_req: RequestSlot::default(),
            repo_picker_mode: RepoPickerMode::Existing,
            repo_search: String::new(),
            selected_gh: None,
            repo_name: String::new(),
            repo_desc: String::new(),
            pending_role: "app".to_string(),
            pending_default: false,
            checkout_mode: CheckoutMode::Clone,
            repo_path: String::new(),
            path_check: None,
            checked_path: String::new(),
            clone_job: None,
            clone_poll_abort: None,
            clone_preview_abort: None,
            clone_preview_req: RequestSlot::default(),
            clone_preview_path: String::new(),
            clone_preview_exists: None,
            repo_req: RequestSlot::default(),
            repo_error: None,
            repo_inputs_sync: PendingInputSync::default(),
            create_owner: String::new(),
            create_name: String::new(),
            create_desc: String::new(),
            create_private: true,
            create_init_readme: false,
            create_role: "app".to_string(),
            create_default: false,
            creating_repo: false,
            create_error: None,
            suggested_repos: Vec::new(),
            suggested_create_repos: Vec::new(),
            added_repos: Vec::new(),
            default_repo: String::new(),
            dry_run_changes: None,
            errors: Vec::new(),
            busy: false,
            inputs: OnboardInputs {
                project_name,
                project_id,
                asana_search,
                notion_contains_text,
                repo_search,
                repo_name,
                repo_desc,
                repo_path,
                create_owner,
                create_name,
                create_desc,
            },
            _subscriptions: subscriptions,
        };

        if let Some(d) = draft {
            let configured_repos = self
                .global_settings_state
                .config
                .as_ref()
                .map(|c| &c.config.repo);
            apply_project_draft_to_modal(&mut modal_state, &d, configured_repos);
            if configured_repos.is_none() {
                modal_state.pending_draft_reconcile = Some(d);
            }
            let name_val = modal_state.name.clone();
            let id_val = if modal_state.custom_id_edited {
                modal_state.custom_id.clone()
            } else {
                slugify_project_id(&modal_state.name)
            };
            let contains_val = modal_state
                .notion
                .contains_text
                .clone()
                .unwrap_or_default();
            let cr_owner = modal_state.create_owner.clone();
            let cr_name = modal_state.create_name.clone();
            let cr_desc = modal_state.create_desc.clone();
            modal_state
                .inputs
                .project_name
                .update(cx, |s, cx| s.set_value(name_val, window, cx));
            modal_state
                .inputs
                .project_id
                .update(cx, |s, cx| s.set_value(id_val, window, cx));
            modal_state
                .inputs
                .notion_contains_text
                .update(cx, |s, cx| s.set_value(contains_val, window, cx));
            modal_state
                .inputs
                .create_owner
                .update(cx, |s, cx| s.set_value(cr_owner, window, cx));
            modal_state
                .inputs
                .create_name
                .update(cx, |s, cx| s.set_value(cr_name, window, cx));
            modal_state
                .inputs
                .create_desc
                .update(cx, |s, cx| s.set_value(cr_desc, window, cx));
        }

        self.onboard_modal = Some(modal_state);

        // Focus project name input on open, matching web autoFocus.
        if let Some(m) = self.onboard_modal.as_ref() {
            m.inputs
                .project_name
                .update(cx, |input, cx| input.focus(window, cx));
        }

        // Preload config, Asana projects, and GitHub repos so steps open immediately.
        self.load_global_config(cx);
        self.onboard_load_asana_projects(false, cx);
        self.onboard_load_github_repos(false, cx);
        self.onboard_schedule_clone_preview();
        cx.notify();
    }

    pub(crate) fn close_onboard_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .onboard_modal
            .as_ref()
            .is_some_and(|m| m.origin_global_chat)
        {
            self.global_chat_state.draft_panel_open = false;
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }
        if let Some(mut modal) = self.onboard_modal.take() {
            modal.abort_clone_polling();
            modal.clear_clone_preview();
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn sync_pending_onboard_repo_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        if !m.repo_inputs_sync.take_pending() {
            return;
        }
        let repo_name = m.repo_name.clone();
        let repo_desc = m.repo_desc.clone();
        let repo_path = m.repo_path.clone();
        m.repo_inputs_sync.begin_sync();
        if m.inputs.repo_name.read(cx).value().as_ref() != repo_name.as_str() {
            m.inputs
                .repo_name
                .update(cx, |s, cx| s.set_value(repo_name, window, cx));
        }
        if m.inputs.repo_desc.read(cx).value().as_ref() != repo_desc.as_str() {
            m.inputs
                .repo_desc
                .update(cx, |s, cx| s.set_value(repo_desc, window, cx));
        }
        if m.inputs.repo_path.read(cx).value().as_ref() != repo_path.as_str() {
            m.inputs
                .repo_path
                .update(cx, |s, cx| s.set_value(repo_path, window, cx));
        }
        m.repo_inputs_sync.end_sync();
    }

    pub(crate) fn reconcile_onboard_modal_draft(&mut self) {
        let Some(configured_repos) = self
            .global_settings_state
            .config
            .as_ref()
            .map(|c| &c.config.repo)
        else {
            return;
        };
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        let Some(draft) = m.pending_draft_reconcile.take() else {
            return;
        };
        reconcile_draft_repos(
            &draft,
            configured_repos,
            &mut m.added_repos,
            &mut m.default_repo,
            &mut m.suggested_repos,
        );
    }

    pub(crate) fn onboard_set_step(&mut self, next_step: usize, cx: &mut Context<Self>) {
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        let clamped = next_step.min(STEP_TITLES.len() - 1);
        m.step = clamped;
        m.invalidate_notion_preview();
        if clamped == STEP_TITLES.len() - 1 {
            m.dry_run_changes = None;
            m.errors.clear();
            self.onboard_run_config(true, cx);
        } else {
            m.dry_run_changes = None;
            m.errors.clear();
            if clamped == 2 && m.source == Some(OnboardSource::Notion) && m.notion_accounts.is_none()
            {
                self.onboard_load_notion_accounts(cx);
            }
            cx.notify();
        }
    }

    pub(crate) fn onboard_load_asana_projects(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        let instance_id = m.instance_id;
        let req_token = m.asana_req.begin();
        if refresh {
            m.asana_response = None;
        }
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_onboard_asana_projects(refresh).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let Some(m) = this
                        .onboard_modal
                        .as_mut()
                        .filter(|m| m.instance_id == instance_id)
                    else {
                        return;
                    };
                    if m.asana_req.finish(req_token).is_none() {
                        return;
                    }
                    m.asana_response = Some(match res {
                        Ok(data) => data,
                        Err(e) => OnboardAsanaProjectsResponse {
                            projects: Vec::new(),
                            error: Some(e.to_string()),
                        },
                    });
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn onboard_load_github_repos(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        let instance_id = m.instance_id;
        let req_token = m.github_req.begin();
        if refresh {
            m.github_repos = None;
        }
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_onboard_github_repos(refresh).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let Some(m) = this
                        .onboard_modal
                        .as_mut()
                        .filter(|m| m.instance_id == instance_id)
                    else {
                        return;
                    };
                    if m.github_req.finish(req_token).is_none() {
                        return;
                    }
                    m.github_repos = Some(match res {
                        Ok(data) => data,
                        Err(e) => OnboardGithubReposResponse {
                            repos: Vec::new(),
                            error: Some(e.to_string()),
                        },
                    });
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn onboard_load_notion_accounts(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        let instance_id = m.instance_id;
        m.notion_accounts_loading = true;
        m.notion_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_notion_accounts().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let auto_conn_id = {
                        let Some(m) = this
                            .onboard_modal
                            .as_mut()
                            .filter(|m| m.instance_id == instance_id)
                        else {
                            return;
                        };
                        m.notion_accounts_loading = false;
                        match res {
                            Ok(acc) => {
                                let single = if acc.connections.len() == 1
                                    && m.notion.connection_id.is_empty()
                                {
                                    let cid = acc.connections[0].id.clone();
                                    m.notion.connection_id = cid.clone();
                                    Some(cid)
                                } else {
                                    None
                                };
                                m.notion_accounts = Some(acc);
                                single
                            }
                            Err(e) => {
                                m.notion_error = Some(e.to_string());
                                None
                            }
                        }
                    };
                    if let Some(cid) = auto_conn_id {
                        this.onboard_load_notion_sources_and_people(&cid, cx);
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn onboard_load_notion_sources_and_people(
        &mut self,
        connection_id: &str,
        _cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_ref() else {
            return;
        };
        let instance_id = m.instance_id;
        let cid = connection_id.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let (sources, people) = tokio::join!(
                client.fetch_notion_sources(&cid),
                client.fetch_notion_people(&cid),
            );
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let Some(m) = this
                        .onboard_modal
                        .as_mut()
                        .filter(|m| m.instance_id == instance_id && m.notion.connection_id == cid)
                    else {
                        return;
                    };
                    match sources {
                        Ok(s) => m.notion_sources = s,
                        Err(e) => m.notion_error = Some(e.to_string()),
                    }
                    if let Ok(p) = people {
                        m.notion_people = p;
                    }
                    cx.notify();
                }),
            )));
        });
    }

    pub(crate) fn onboard_load_notion_properties(
        &mut self,
        connection_id: &str,
        data_source_id: &str,
        _cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_ref() else {
            return;
        };
        let instance_id = m.instance_id;
        let cid = connection_id.to_string();
        let dsid = data_source_id.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_notion_properties(&cid, &dsid).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let Some(m) = this.onboard_modal.as_mut().filter(|m| {
                        m.instance_id == instance_id
                            && m.notion.connection_id == cid
                            && m.notion.data_source_id == dsid
                    }) else {
                        return;
                    };
                    match res {
                        Ok(props) => m.notion_properties = props,
                        Err(e) => m.notion_error = Some(e.to_string()),
                    }
                    cx.notify();
                }),
            )));
        });
    }

    pub(crate) fn onboard_load_notion_rows(
        &mut self,
        connection_id: &str,
        data_source_id: &str,
        _cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_ref() else {
            return;
        };
        let instance_id = m.instance_id;
        let cid = connection_id.to_string();
        let dsid = data_source_id.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_notion_rows(&cid, &dsid).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let Some(m) = this.onboard_modal.as_mut().filter(|m| {
                        m.instance_id == instance_id
                            && m.notion.connection_id == cid
                            && m.notion.project_data_source_id.as_deref() == Some(dsid.as_str())
                    }) else {
                        return;
                    };
                    match res {
                        Ok(rows) => m.notion_rows = rows,
                        Err(e) => m.notion_error = Some(e.to_string()),
                    }
                    cx.notify();
                }),
            )));
        });
    }

    pub(crate) fn onboard_preview_notion_tickets(
        &mut self,
        include_repos: bool,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        if validate_notion_filters(&m.notion).is_some() {
            return;
        }
        let instance_id = m.instance_id;
        let project_id = m.effective_project_id();
        let notion = m.notion.clone();
        let repos: Vec<String> = if include_repos {
            m.added_repos.iter().map(|r| r.name.clone()).collect()
        } else {
            Vec::new()
        };
        let preview_seq = m.notion_preview.begin();
        m.notion_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .preview_notion_tickets(&project_id, &notion, &repos)
                .await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let Some(m) = this
                        .onboard_modal
                        .as_mut()
                        .filter(|m| m.instance_id == instance_id)
                    else {
                        return;
                    };
                    let Some(outcome) = m
                        .notion_preview
                        .apply(preview_seq, res.map_err(|e| e.to_string()))
                    else {
                        return;
                    };
                    if let Err(err) = outcome {
                        m.notion_error = Some(err);
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn onboard_schedule_clone_preview(&mut self) {
        let clone_root = self
            .global_settings_state
            .config
            .as_ref()
            .map(|c| c.config.global.clone_root.clone())
            .unwrap_or_default();
        let existing_repos: Vec<String> = self
            .global_settings_state
            .config
            .as_ref()
            .map(|c| c.config.repo.keys().cloned().collect())
            .unwrap_or_default();
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };

        let target: Option<(String, String)> = match m.repo_picker_mode {
            RepoPickerMode::Existing => {
                if m.checkout_mode == CheckoutMode::Clone
                    && let Some(gh) = m.selected_gh.as_ref()
                    && !m.is_cloning()
                    && m.clone_job.is_none()
                    && m.selected_repo_name_error(&existing_repos).is_none()
                {
                    let p = preview_clone_target_path(&clone_root, &m.repo_name);
                    Some((p, gh.full_name.clone()))
                } else {
                    None
                }
            }
            RepoPickerMode::Create => {
                let taken = m.taken_repo_names(&existing_repos);
                if !m.creating_repo
                    && !m.is_cloning()
                    && !m.create_name.trim().is_empty()
                    && validate_create_repo_name(&m.create_name, &taken).is_none()
                {
                    let p = preview_clone_target_path(&clone_root, &m.create_name);
                    Some((p, format!("owner/{}", m.create_name.trim())))
                } else {
                    None
                }
            }
        };

        let Some((target_path, github)) = target else {
            m.clear_clone_preview();
            return;
        };
        if m.clone_preview_path == target_path
            && (m.clone_preview_exists.is_some() || m.clone_preview_req.is_in_flight())
        {
            return;
        }

        if let Some(prev) = m.clone_preview_abort.take() {
            prev.abort();
        }
        let instance_id = m.instance_id;
        let token = m.clone_preview_req.begin();
        m.clone_preview_path = target_path.clone();
        m.clone_preview_exists = None;
        let tx = self.event_tx.clone();
        let handle = self.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(180)).await;
            let req = OnboardCheckPathRequest {
                path: target_path.clone(),
                github,
            };
            let res = client.check_onboard_path(&req).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let Some(m) = this
                        .onboard_modal
                        .as_mut()
                        .filter(|m| m.instance_id == instance_id)
                    else {
                        return;
                    };
                    if m.clone_preview_req.finish(token).is_none() {
                        return;
                    }
                    m.clone_preview_abort = None;
                    if m.clone_preview_path != target_path {
                        return;
                    }
                    m.clone_preview_exists = res.ok().map(|c| c.exists);
                    cx.notify();
                }),
            )));
        });
        m.clone_preview_abort = Some(handle.abort_handle());
    }

    pub(crate) fn onboard_check_path(&mut self, path: String, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        let Some(gh) = m.selected_gh.as_ref() else {
            return;
        };
        let instance_id = m.instance_id;
        let github = gh.full_name.clone();
        let trimmed = path.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let req_token = m.repo_req.begin();
        m.repo_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let req = OnboardCheckPathRequest {
                path: path.clone(),
                github: github.clone(),
            };
            let res = client.check_onboard_path(&req).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let Some(m) = this
                        .onboard_modal
                        .as_mut()
                        .filter(|m| m.instance_id == instance_id)
                    else {
                        return;
                    };
                    if m.repo_req.finish(req_token).is_none() {
                        return;
                    }
                    if m.selected_gh.as_ref().map(|g| g.full_name.as_str())
                        != Some(github.as_str())
                    {
                        return;
                    }
                    match res {
                        Ok(check) => {
                            m.path_check = Some(check);
                            m.checked_path = trimmed;
                        }
                        Err(e) => {
                            m.repo_error = Some(e.to_string());
                        }
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn onboard_start_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        let Some(gh) = m.selected_gh.as_ref() else {
            return;
        };
        let instance_id = m.instance_id;
        let github = gh.full_name.clone();
        let name = m.repo_name.clone();
        m.abort_clone_polling();
        m.clear_clone_preview();
        m.reset_repo_check();
        let req_token = m.repo_req.begin();
        let _ = window;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let req = OnboardCloneRequest {
                github: github.clone(),
                name: name.clone(),
            };
            let res = client.start_onboard_clone(&req).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let follow_up = {
                        let Some(m) = this
                            .onboard_modal
                            .as_mut()
                            .filter(|m| m.instance_id == instance_id)
                        else {
                            return;
                        };
                        if m.repo_req.finish(req_token).is_none() {
                            return;
                        }
                        if m.checkout_mode != CheckoutMode::Clone
                            || m.repo_name != name
                            || m.selected_gh.as_ref().map(|g| g.full_name.as_str())
                                != Some(github.as_str())
                        {
                            return;
                        }
                        match res {
                            Ok(job) => {
                                m.repo_path = job.path.clone();
                                m.repo_inputs_sync.mark_pending();
                                let path = job.path.clone();
                                let id = job.id;
                                let status = job.status.clone();
                                m.clone_job = Some(job);
                                Some((status, id, path))
                            }
                            Err(e) => {
                                m.repo_error = Some(e.to_string());
                                None
                            }
                        }
                    };
                    if let Some((status, job_id, path)) = follow_up {
                        match status {
                            OnboardCloneStatus::Exists | OnboardCloneStatus::Done => {
                                this.onboard_check_path(path, cx);
                            }
                            OnboardCloneStatus::Running => {
                                this.onboard_start_clone_polling(instance_id, job_id, cx);
                            }
                            OnboardCloneStatus::Error | OnboardCloneStatus::Unknown => {}
                        }
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    fn onboard_start_clone_polling(
        &mut self,
        instance_id: u64,
        job_id: i64,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        let handle = self.runtime.spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(CLONE_POLL_INTERVAL_SECS)).await;
                match client.fetch_onboard_clone(job_id).await {
                    Ok(job) => {
                        if job.status == OnboardCloneStatus::Running {
                            continue;
                        }
                        let is_done = job.status == OnboardCloneStatus::Done;
                        let path = job.path.clone();
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                            Box::new(move |this, cx| {
                                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                                    return;
                                }
                                let should_check = {
                                    let Some(m) = this
                                        .onboard_modal
                                        .as_mut()
                                        .filter(|m| m.instance_id == instance_id)
                                    else {
                                        return;
                                    };
                                    if m.clone_job.as_ref().map(|j| j.id) != Some(job_id) {
                                        return;
                                    }
                                    m.clone_poll_abort = None;
                                    m.repo_path = job.path.clone();
                                    m.repo_inputs_sync.mark_pending();
                                    m.clone_job = Some(job);
                                    is_done
                                };
                                if should_check {
                                    this.onboard_check_path(path, cx);
                                }
                                cx.notify();
                            }),
                        )));
                        break;
                    }
                    Err(CoreError::Api {
                        status: 404,
                        ref message,
                    }) if message == "not found" => {
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                            Box::new(move |this, cx| {
                                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                                    return;
                                }
                                let Some(m) = this
                                    .onboard_modal
                                    .as_mut()
                                    .filter(|m| m.instance_id == instance_id)
                                else {
                                    return;
                                };
                                if let Some(j) = m.clone_job.as_mut().filter(|j| j.id == job_id) {
                                    j.status = OnboardCloneStatus::Error;
                                    j.error = Some(
                                        "대시보드가 재시작돼서 클론 상태를 잃었어요. 다시 클론하면 받은 폴더를 확인해요."
                                            .to_string(),
                                    );
                                }
                                m.clone_poll_abort = None;
                                cx.notify();
                            }),
                        )));
                        break;
                    }
                    Err(_) => {
                        // Transient error: retry on next tick, matching web Onboard.tsx.
                        continue;
                    }
                }
            }
        });
        if let Some(m) = self
            .onboard_modal
            .as_mut()
            .filter(|m| m.instance_id == instance_id)
        {
            m.abort_clone_polling();
            m.clone_poll_abort = Some(handle.abort_handle());
        } else {
            handle.abort();
        }
        cx.notify();
    }

    pub(crate) fn onboard_create_repo(&mut self, existing_repos: Vec<String>, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        if m.creating_repo || m.is_cloning() {
            return;
        }
        let taken = m.taken_repo_names(&existing_repos);
        let payload = match build_create_repo_request(
            &m.create_owner,
            &m.create_name,
            &m.create_desc,
            m.create_private,
            m.create_init_readme,
            &taken,
        ) {
            Ok(p) => p,
            Err(err) => {
                m.create_error = Some(err.to_string());
                cx.notify();
                return;
            }
        };
        let instance_id = m.instance_id;
        let local_name = payload.name.clone();
        let desc = m.create_desc.trim().to_string();
        let role = m.create_role.clone();
        let is_default = m.create_default;
        m.creating_repo = true;
        m.create_error = None;
        m.repo_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.create_onboard_repo(&payload).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let follow_up = {
                        let Some(m) = this
                            .onboard_modal
                            .as_mut()
                            .filter(|m| m.instance_id == instance_id)
                        else {
                            return;
                        };
                        m.creating_repo = false;
                        match res {
                            Ok(created) => {
                                let path = created.path.clone();
                                let job_id = created.clone.id;
                                let status = created.clone.status.clone();
                                apply_created_repo_to_modal(
                                    m,
                                    created,
                                    &local_name,
                                    &desc,
                                    &role,
                                    is_default,
                                );
                                Some((status, job_id, path, local_name, desc))
                            }
                            Err(e) => {
                                m.create_error = Some(e.to_string());
                                None
                            }
                        }
                    };
                    if let Some((status, job_id, path, _lname, _desc)) = follow_up {
                        this.onboard_load_github_repos(true, cx);
                        match status {
                            OnboardCloneStatus::Exists | OnboardCloneStatus::Done => {
                                this.onboard_check_path(path, cx);
                            }
                            OnboardCloneStatus::Running => {
                                this.onboard_start_clone_polling(instance_id, job_id, cx);
                            }
                            OnboardCloneStatus::Error | OnboardCloneStatus::Unknown => {}
                        }
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    pub(crate) fn onboard_run_config(&mut self, dry_run: bool, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(m) = self.onboard_modal.as_mut() else {
            return;
        };
        let instance_id = m.instance_id;
        let updates = m.build_config_updates();
        let pid = m.effective_project_id();
        let display_name = m.name.trim().to_string();
        let origin_global_chat = m.origin_global_chat;
        m.busy = true;
        m.errors.clear();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.post_config_updates(&updates, dry_run).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    let valid_instance = this
                        .onboard_modal
                        .as_ref()
                        .is_some_and(|m| m.instance_id == instance_id);
                    match res {
                        Ok(resp) => {
                            if dry_run {
                                if valid_instance && let Some(m) = this.onboard_modal.as_mut() {
                                    m.busy = false;
                                    m.dry_run_changes = Some(resp.changes);
                                    cx.notify();
                                }
                            } else {
                                if valid_instance
                                    && let Some(mut modal) = this.onboard_modal.take()
                                {
                                    modal.abort_clone_polling();
                                }
                                this.load_global_config(cx);
                                this.load_projects(Some(pid.clone()), None, false, cx);
                                if valid_instance {
                                    if origin_global_chat {
                                        this.global_chat_state.draft_panel_open = false;
                                        this.global_chat_state.pending_auto_open_draft = None;
                                        let label = if display_name.is_empty() {
                                            pid.clone()
                                        } else {
                                            display_name
                                        };
                                        this.global_chat_state.saved_project_banner =
                                            Some((pid, label));
                                    } else {
                                        this.open_project(pid, ProjectTab::Chat, None, cx);
                                    }
                                }
                                cx.notify();
                            }
                        }
                        Err(e) => {
                            if !valid_instance {
                                return;
                            }
                            if let Some(m) = this.onboard_modal.as_mut() {
                                m.busy = false;
                                m.dry_run_changes = None;
                                m.errors = match e {
                                    CoreError::ConfigValidation { errors, message } => {
                                        if errors.is_empty() {
                                            vec![message]
                                        } else {
                                            errors
                                        }
                                    }
                                    other => vec![other.to_string()],
                                };
                            }
                            cx.notify();
                        }
                    }
                }),
            )));
        });
        cx.notify();
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

pub fn render_onboard_modal(
    shell: &DesktopShell,
    state: &OnboardModalState,
    window: &mut Window,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let viewport_h = window.viewport_size().height;
    let rem_size = window.rem_size();
    let preferred_h = rems(44.).to_pixels(rem_size);
    let max_h = (viewport_h - rems(3.).to_pixels(rem_size)).max(px(380.));
    let card_h = preferred_h.min(max_h);

    div()
        .id("onboard-modal-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., 0.55))
        .p_6()
        .on_click(cx.listener(|this, _, window, cx| {
            this.close_onboard_modal(window, cx);
        }))
        .child(
            v_flex()
                .id("onboard-modal-card")
                .w(rems(46.))
                .max_w_full()
                .h(card_h)
                .max_h(max_h)
                .rounded_xl()
                .border_1()
                .border_color(palette.border)
                .bg(palette.surface)
                .text_color(palette.text_main)
                .shadow_lg()
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(|_, _, cx| {
                    cx.stop_propagation();
                })
                .child(render_onboard_inner(shell, state, false, cx)),
        )
        .into_any_element()
}

pub fn render_onboard_panel(
    shell: &DesktopShell,
    state: &OnboardModalState,
    _window: &mut Window,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;

    v_flex()
        .id("global-chat-draft-side-panel")
        .w(px(440.))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .border_l_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .text_color(palette.text_main)
        .overflow_hidden()
        .child(render_onboard_inner(shell, state, true, cx))
        .into_any_element()
}

fn render_onboard_inner(
    shell: &DesktopShell,
    state: &OnboardModalState,
    is_panel: bool,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let theme = TpTheme::global(cx).clone();
    let palette = theme.palette;
    let mono = theme.typography.mono_family.clone();

    let cfg = shell.global_settings_state.config.as_ref();
    let existing_project_ids: Vec<&str> = cfg
        .map(|c| c.config.project.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let existing_repos: Vec<String> = cfg
        .map(|c| {
            let mut keys: Vec<String> = c.config.repo.keys().cloned().collect();
            keys.sort();
            keys
        })
        .unwrap_or_default();
    let used_asana_gids: HashSet<&str> = cfg
        .map(|c| {
            c.config
                .project
                .values()
                .filter_map(|p| p.asana_gid.as_deref())
                .filter(|g| !g.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let work_tag = cfg
        .map(|c| c.config.global.asana_tag.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "orca".to_string());

    let step_err = state.step_error(&existing_project_ids);
    let is_last = state.step == STEP_TITLES.len() - 1;

    // Step indicator pills
    let step_pills = h_flex().gap_2().flex_wrap().children(
        STEP_TITLES.iter().enumerate().map(|(i, title)| {
            let active = i == state.step;
            let done = i < state.step;
            h_flex()
                .gap_1p5()
                .items_center()
                .rounded_full()
                .border_1()
                .px_3()
                .py_1()
                .text_size(text_secondary_size())
                .border_color(if active {
                    palette.primary
                } else {
                    palette.border
                })
                .bg(if active {
                    palette.primary_scale.s50
                } else {
                    palette.surface
                })
                .text_color(if active {
                    palette.primary_scale.s700
                } else if done {
                    palette.text_main
                } else {
                    palette.text_muted
                })
                .when(active, |el| el.font_semibold())
                .child(if done {
                    Icon::new(IconName::Check)
                        .size(rems(0.8))
                        .text_color(palette.success.s700)
                        .into_any_element()
                } else {
                    div().child(format!("{}", i + 1)).into_any_element()
                })
                .child(*title)
        }),
    );

    let step_content = if cfg.is_none() {
        let msg = shell
            .global_settings_state
            .error
            .as_ref()
            .map(|e| format!("설정을 불러오지 못했어요: {e}"))
            .unwrap_or_else(|| "설정을 불러오는 중…".to_string());
        div()
            .text_sm()
            .text_color(palette.text_muted)
            .child(msg)
            .into_any_element()
    } else {
        match state.step {
            0 => render_step_name(state, &existing_project_ids, &palette, cx),
            1 => render_step_source(state, &palette, cx),
            2 => render_step_source_config(state, &used_asana_gids, &work_tag, &palette, cx),
            3 => render_step_repos(shell, state, &existing_repos, &palette, &mono, cx),
            _ => render_step_confirm(state, &palette, &mono, cx),
        }
    };

    let header_px = if is_panel { px(16.) } else { px(24.) };
    let header_title = if is_panel {
        "프로젝트 초안"
    } else {
        "새 프로젝트"
    };
    let close_label = if is_panel { "닫기" } else { "취소" };
    let header_sub = if is_panel {
        "입력 내용은 자동 유지돼요."
    } else {
        "검사·배포·에이전트는 등록 후 설정에서 변경"
    };

    let footer = h_flex()
        .flex_shrink_0()
        .justify_between()
        .items_center()
        .gap_3()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px(header_px)
        .py_3p5()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_1()
                .min_w_0()
                .when(state.step > 0, |row| {
                    let prev_step = state.step.saturating_sub(1);
                    row.child(
                        Button::new("onboard-prev")
                            .secondary()
                            .disabled(state.busy)
                            .label("이전")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.onboard_set_step(prev_step, cx);
                            })),
                    )
                })
                .when_some(
                    if !is_last { step_err } else { None },
                    |row, err| {
                        row.child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .truncate()
                                .child(err),
                        )
                    },
                )
                .when(state.step == 3 && step_err.is_none(), |row| {
                    row.child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child("레포는 몇 개든 추가할 수 있어요."),
                    )
                }),
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    Button::new("onboard-cancel")
                        .secondary()
                        .label(close_label)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_onboard_modal(window, cx);
                        })),
                )
                .child(if is_last {
                    Button::new("onboard-save")
                        .primary()
                        .loading(state.busy)
                        .disabled(state.busy || state.dry_run_changes.is_none())
                        .label("저장")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.onboard_run_config(false, cx);
                        }))
                } else {
                    let next_step = state.step + 1;
                    Button::new("onboard-next")
                        .primary()
                        .disabled(cfg.is_none() || step_err.is_some())
                        .label("다음")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.onboard_set_step(next_step, cx);
                        }))
                }),
        );

    v_flex()
        .flex_1()
        .w_full()
        .h_full()
        .min_h_0()
        .overflow_hidden()
        .child(
            v_flex()
                .flex_shrink_0()
                .gap_3()
                .border_b_1()
                .border_color(palette.border)
                .px(header_px)
                .py_4()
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
                                        .text_lg()
                                        .font_bold()
                                        .text_color(palette.text_main)
                                        .child(header_title),
                                )
                                .child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .text_color(palette.text_muted)
                                        .child(header_sub),
                                ),
                        )
                        .child(
                            Button::new("onboard-modal-close")
                                .ghost()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_onboard_modal(window, cx);
                                })),
                        ),
                )
                .child(step_pills),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    v_flex()
                        .id("onboard-modal-scroll")
                        .size_full()
                        .overflow_y_scrollbar()
                        .gap_4()
                        .px(header_px)
                        .py_5()
                        .when(state.from_draft, |col| {
                            let banner_text = match state
                                .draft_description
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                            {
                                Some(desc) => format!(
                                    "전체 대화의 project-draft 초안에서 항목을 채웠어요. 확인 후 필요하면 수정하세요. ({desc})"
                                ),
                                None => "전체 대화의 project-draft 초안에서 항목을 채웠어요. 확인 후 필요하면 수정하세요.".to_string(),
                            };
                            col.child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(palette.info.s200)
                                    .bg(palette.info.s50)
                                    .px_3()
                                    .py_2()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.info.s800)
                                    .child(pill_badge(
                                        "AI 초안",
                                        PillTone::Info,
                                        &palette,
                                        None,
                                    ))
                                    .child(div().flex_1().min_w_0().child(banner_text)),
                            )
                        })
                        .child(step_content),
                ),
        )
        .child(footer)
        .into_any_element()
}

fn preview_clone_target_path(clone_root: &str, repo_name: &str) -> String {
    let root = clone_root.trim().trim_end_matches(['/', '\\']);
    let root = if root.is_empty() {
        "~/tp-work/repos"
    } else {
        root
    };
    let name = repo_name.trim();
    if name.is_empty() {
        format!("{root}/<레포 이름>")
    } else {
        format!("{root}/{name}")
    }
}

fn resolve_clone_preview_badge(
    is_create: bool,
    preview_path: &str,
    can_check: bool,
    preview_checking: bool,
    checked_path: &str,
    checked_exists: Option<bool>,
    job_status: Option<&OnboardCloneStatus>,
) -> Option<(&'static str, PillTone)> {
    if !is_create
        && let Some(status) = job_status
    {
        return match status {
            OnboardCloneStatus::Exists => Some(("기존 폴더 재사용", PillTone::Info)),
            OnboardCloneStatus::Done => Some(("신규 클론", PillTone::Success)),
            OnboardCloneStatus::Running => Some(("클론 중…", PillTone::Info)),
            OnboardCloneStatus::Error | OnboardCloneStatus::Unknown => None,
        };
    }
    if !can_check {
        return None;
    }
    if preview_checking {
        return Some(("확인 중…", PillTone::Neutral));
    }
    if checked_path == preview_path {
        return match checked_exists {
            Some(true) if !is_create => Some(("기존 폴더 재사용", PillTone::Info)),
            Some(true) => Some(("기존 폴더 있음", PillTone::Warning)),
            Some(false) => Some(("신규 클론", PillTone::Success)),
            None => None,
        };
    }
    None
}

fn flow_sep(symbol: &'static str, palette: &crate::theme::TpPalette) -> AnyElement {
    div()
        .text_size(text_secondary_size())
        .font_semibold()
        .text_color(palette.text_muted)
        .child(symbol)
        .into_any_element()
}

fn field_label(text: impl Into<String>, palette: &crate::theme::TpPalette) -> AnyElement {
    div()
        .text_size(text_secondary_size())
        .font_semibold()
        .text_color(palette.text_muted)
        .child(text.into())
        .into_any_element()
}

fn hint_banner(text: impl Into<String>, palette: &crate::theme::TpPalette) -> AnyElement {
    div()
        .rounded_lg()
        .border_1()
        .border_color(palette.warning.s200)
        .bg(palette.warning.s50)
        .px_3()
        .py_2()
        .text_size(text_secondary_size())
        .text_color(palette.warning.s700)
        .child(text.into())
        .into_any_element()
}

fn render_step_name(
    state: &OnboardModalState,
    existing_project_ids: &[&str],
    palette: &crate::theme::TpPalette,
    cx: &Context<DesktopShell>,
) -> AnyElement {
    let pid = state.effective_project_id();
    let id_input_empty = state.inputs.project_id.read(cx).value().is_empty();
    let id_err = if !state.name.trim().is_empty() {
        validate_project_id(&pid, existing_project_ids)
    } else {
        None
    };

    v_flex()
        .gap_4()
        .child(
            v_flex()
                .gap_1p5()
                .child(field_label("프로젝트 이름", palette))
                .child(Input::new(&state.inputs.project_name)),
        )
        .child(
            v_flex()
                .gap_1p5()
                .child(field_label(
                    "id (주소 #projects/<id>, 만든 뒤에는 못 바꿔요)",
                    palette,
                ))
                .child(Input::new(&state.inputs.project_id))
                .when(id_input_empty && !pid.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child(format!("자동 생성 id: {pid}")),
                    )
                })
                .when_some(id_err, |col, err| {
                    col.child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.danger.s700)
                            .child(err),
                    )
                }),
        )
        .into_any_element()
}

fn render_step_source(
    state: &OnboardModalState,
    palette: &crate::theme::TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    v_flex()
        .gap_3()
        .child(
            div()
                .text_sm()
                .text_color(palette.text_muted)
                .child("티켓을 어디서 가져올까요?"),
        )
        .children(OnboardSource::ALL.into_iter().map(|src| {
            let selected = state.source == Some(src);
            div()
                .id(("onboard-src", src as usize))
                .cursor_pointer()
                .rounded_lg()
                .border_1()
                .border_color(if selected {
                    palette.primary
                } else {
                    palette.border
                })
                .bg(if selected {
                    palette.primary_scale.s50
                } else {
                    palette.surface
                })
                .px_4()
                .py_3()
                .hover(|s| {
                    if selected {
                        s
                    } else {
                        s.bg(palette.grey.s50)
                    }
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(m) = this.onboard_modal.as_mut() {
                        m.source = Some(src);
                    }
                    if src == OnboardSource::Notion
                        && this
                            .onboard_modal
                            .as_ref()
                            .is_some_and(|m| m.notion_accounts.is_none() && !m.notion_accounts_loading)
                    {
                        this.onboard_load_notion_accounts(cx);
                    }
                    cx.notify();
                }))
                .child(
                    h_flex()
                        .gap_3()
                        .items_start()
                        .child(
                            div()
                                .mt_1()
                                .size(px(14.))
                                .rounded_full()
                                .border_2()
                                .border_color(if selected {
                                    palette.primary
                                } else {
                                    palette.border
                                })
                                .bg(if selected {
                                    palette.primary
                                } else {
                                    palette.surface
                                }),
                        )
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(palette.text_main)
                                        .child(src.title()),
                                )
                                .child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .text_color(palette.text_muted)
                                        .child(src.description()),
                                ),
                        ),
                )
        }))
        .into_any_element()
}

fn render_step_source_config(
    state: &OnboardModalState,
    used_asana_gids: &HashSet<&str>,
    work_tag: &str,
    palette: &crate::theme::TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    match state.source {
        Some(OnboardSource::Asana) => render_asana_source_config(state, used_asana_gids, palette, cx),
        Some(OnboardSource::Notion) => render_notion_source_config(state, work_tag, palette, cx),
        Some(OnboardSource::Github) => div()
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.grey.s50)
            .p_3()
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .child(pill_badge("라벨: tp", PillTone::Info, palette, None))
                    .child(flow_sep("+", palette))
                    .child(pill_badge("열린 이슈", PillTone::Neutral, palette, None))
                    .child(flow_sep("→", palette))
                    .child(pill_badge("보드 동기화", PillTone::Info, palette, None))
                    .child(flow_sep("→", palette))
                    .child(pill_badge("배포 시 자동 닫기", PillTone::Success, palette, None)),
            )
            .into_any_element(),
        Some(OnboardSource::None) | None => div()
            .text_sm()
            .text_color(palette.text_muted)
            .child("소스가 없어서 설정할 게 없어요. 다음으로 넘어가요.")
            .into_any_element(),
    }
}

fn render_asana_source_config(
    state: &OnboardModalState,
    used_asana_gids: &HashSet<&str>,
    palette: &crate::theme::TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let q = state.asana_search.trim().to_ascii_lowercase();
    let projects: Vec<(String, String)> = state
        .asana_response
        .as_ref()
        .map(|r| {
            r.projects
                .iter()
                .filter(|p| p.gid == state.asana_gid || !used_asana_gids.contains(p.gid.as_str()))
                .filter(|p| q.is_empty() || p.name.to_ascii_lowercase().contains(&q))
                .map(|p| (p.gid.clone(), p.name.clone()))
                .collect()
        })
        .unwrap_or_default();

    v_flex()
        .gap_3()
        .when_some(
            state.asana_response.as_ref().and_then(|r| r.error.clone()),
            |col, err| {
                col.child(hint_banner(
                    format!("Asana 프로젝트 목록을 못 불러왔어요: {err}"),
                    palette,
                ))
            },
        )
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().flex_1().child(Input::new(&state.inputs.asana_search)))
                .child(
                    Button::new("onboard-asana-refresh")
                        .secondary()
                        .icon(IconName::RefreshCw)
                        .loading(state.asana_req.is_in_flight())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.onboard_load_asana_projects(true, cx);
                        })),
                ),
        )
        .child(if state.asana_response.is_none() {
            div()
                .text_sm()
                .text_color(palette.text_muted)
                .child("불러오는 중…")
                .into_any_element()
        } else if projects.is_empty() {
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .p_3()
                .text_sm()
                .text_color(palette.text_muted)
                .child("선택할 수 있는 Asana 프로젝트가 없어요.")
                .into_any_element()
        } else {
            v_flex()
                .id("onboard-asana-list")
                .max_h(px(240.))
                .overflow_y_scrollbar()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .children(projects.into_iter().enumerate().map(|(i, (gid, name))| {
                    let selected = state.asana_gid == gid;
                    let gid_click = gid.clone();
                    h_flex()
                        .id(("onboard-asana-item", i))
                        .cursor_pointer()
                        .justify_between()
                        .items_center()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(palette.border)
                        .bg(if selected {
                            palette.primary_scale.s50
                        } else {
                            palette.surface
                        })
                        .hover(|s| {
                            if selected {
                                s
                            } else {
                                s.bg(palette.grey.s50)
                            }
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(m) = this.onboard_modal.as_mut() {
                                m.asana_gid = gid_click.clone();
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(name),
                        )
                        .when(selected, |row| {
                            row.child(
                                Icon::new(IconName::Check)
                                    .size(rems(0.9))
                                    .text_color(palette.primary_scale.s700),
                            )
                        })
                }))
                .into_any_element()
        })
        .child(
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child("다른 프로젝트에 이미 연결된 Asana 프로젝트는 빠져 있어요."),
        )
        .into_any_element()
}

fn render_notion_source_config(
    state: &OnboardModalState,
    work_tag: &str,
    palette: &crate::theme::TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let nf = &state.notion;
    let connections = state
        .notion_accounts
        .as_ref()
        .map(|a| a.connections.clone())
        .unwrap_or_default();

    let mut col = v_flex().gap_3();

    if let Some(err) = &state.notion_error {
        col = col.child(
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

    if state.notion_accounts.is_none() {
        return col
            .child(if state.notion_accounts_loading {
                div()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("연결 계정을 불러오는 중…")
                    .into_any_element()
            } else {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Button::new("onboard-notion-retry-acc")
                            .secondary()
                            .icon(IconName::RefreshCw)
                            .label("다시 불러오기")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.onboard_load_notion_accounts(cx);
                            })),
                    )
                    .into_any_element()
            })
            .into_any_element();
    }

    if connections.is_empty() {
        return col
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.text_muted)
                            .child("연결된 계정이 없어요. 전역 설정 → Notion에서 계정을 연결한 뒤 돌아오세요."),
                    )
                    .child(
                        Button::new("onboard-notion-reload-acc")
                            .secondary()
                            .icon(IconName::RefreshCw)
                            .loading(state.notion_accounts_loading)
                            .label("새로고침")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.onboard_load_notion_accounts(cx);
                            })),
                    ),
            )
            .into_any_element();
    }

    // Account selector
    col = col.child(
        v_flex()
            .gap_1p5()
            .child(field_label("연결 계정 · 워크스페이스", palette))
            .child(
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .children(connections.iter().enumerate().map(|(i, c)| {
                        let sel = nf.connection_id == c.id;
                        let cid = c.id.clone();
                        let btn = Button::new(("onboard-notion-conn", i))
                            .label(format!("{} · {}", c.user_name, c.workspace_name));
                        let btn = if sel { btn.primary() } else { btn.secondary() };
                        btn.on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(m) = this.onboard_modal.as_mut() {
                                let mut next = NotionFilters::empty();
                                next.connection_id = cid.clone();
                                m.notion = next;
                                m.inputs
                                    .notion_contains_text
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                m.notion_sources.clear();
                                m.notion_people.clear();
                                m.notion_properties.clear();
                                m.notion_rows.clear();
                                m.invalidate_notion_preview();
                                m.notion_error = None;
                            }
                            this.onboard_load_notion_sources_and_people(&cid, cx);
                            cx.notify();
                        }))
                    })),
            ),
    );

    if !nf.connection_id.is_empty() {
        col = col.child(
            v_flex()
                .gap_1p5()
                .child(field_label("공유한 데이터베이스", palette))
                .child(if state.notion_sources.is_empty() {
                    div()
                        .text_size(text_secondary_size())
                        .text_color(palette.text_muted)
                        .child("데이터 소스를 불러오는 중이거나 공유된 DB가 없어요.")
                        .into_any_element()
                } else {
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .children(state.notion_sources.iter().enumerate().map(|(i, ds)| {
                            let sel = nf.data_source_id == ds.id;
                            let ds_id = ds.id.clone();
                            let cid = nf.connection_id.clone();
                            let btn =
                                Button::new(("onboard-notion-ds", i)).label(ds.name.clone());
                            let btn = if sel { btn.primary() } else { btn.secondary() };
                            btn.on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    let mut next = NotionFilters::empty();
                                    next.connection_id = cid.clone();
                                    next.data_source_id = ds_id.clone();
                                    m.notion = next;
                                    m.inputs
                                        .notion_contains_text
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                    m.notion_properties.clear();
                                    m.notion_rows.clear();
                                    m.invalidate_notion_preview();
                                    m.notion_error = None;
                                }
                                this.onboard_load_notion_properties(&cid, &ds_id, cx);
                                cx.notify();
                            }))
                        }))
                        .into_any_element()
                }),
        );
    }

    if !nf.data_source_id.is_empty() {
        let people_props: Vec<&NotionProperty> = state
            .notion_properties
            .iter()
            .filter(|p| p.prop_type == "people")
            .collect();
        let tag_props: Vec<&NotionProperty> = state
            .notion_properties
            .iter()
            .filter(|p| matches!(p.prop_type.as_str(), "multi_select" | "select"))
            .collect();
        let status_props: Vec<&NotionProperty> = state
            .notion_properties
            .iter()
            .filter(|p| matches!(p.prop_type.as_str(), "status" | "select"))
            .collect();

        // People property & assignee
        col = col.child(
            v_flex()
                .gap_2()
                .child(field_label("담당자 열", palette))
                .child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .children(people_props.iter().enumerate().map(|(i, p)| {
                            let sel = nf.people_property.as_deref() == Some(p.id.as_str());
                            let pid = p.id.clone();
                            let btn = Button::new(("onboard-notion-ppl-prop", i))
                                .label(p.name.clone());
                            let btn = if sel { btn.primary() } else { btn.secondary() };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.notion.people_property = Some(pid.clone());
                                    m.invalidate_notion_preview();
                                }
                                cx.notify();
                            }))
                        })),
                )
                .child(field_label("가져올 담당자", palette))
                .child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .children(
                            [("me".to_string(), "연결한 나".to_string()), ("all".to_string(), "전체".to_string())]
                                .into_iter()
                                .chain(
                                    state
                                        .notion_people
                                        .iter()
                                        .map(|p| (p.id.clone(), p.name.clone())),
                                )
                                .enumerate()
                                .map(|(i, (id, label))| {
                                    let sel = nf.assignee.as_deref().unwrap_or("me") == id;
                                    let btn =
                                        Button::new(("onboard-notion-assignee", i)).label(label);
                                    let btn = if sel { btn.primary() } else { btn.secondary() };
                                    btn.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(m) = this.onboard_modal.as_mut() {
                                            m.notion.assignee = Some(id.clone());
                                            m.invalidate_notion_preview();
                                        }
                                        cx.notify();
                                    }))
                                }),
                        ),
                ),
        );

        // Tag property & option
        let selected_tag_options: Vec<NotionChoice> = state
            .notion_properties
            .iter()
            .find(|p| nf.tag_property.as_deref() == Some(p.id.as_str()))
            .map(|p| p.options.clone())
            .unwrap_or_default();
        col = col.child(
            v_flex()
                .gap_1p5()
                .child(field_label("태그 열 · 가져올 태그", palette))
                .child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .child({
                            let sel = nf.tag_property.as_deref().unwrap_or("").is_empty();
                            let btn = Button::new("onboard-notion-tag-none").label("사용 안 함");
                            let btn = if sel { btn.primary() } else { btn.secondary() };
                            btn.on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.notion.tag_property = None;
                                    m.notion.tag_option = None;
                                    m.invalidate_notion_preview();
                                }
                                cx.notify();
                            }))
                        })
                        .children(tag_props.iter().enumerate().map(|(i, p)| {
                            let sel = nf.tag_property.as_deref() == Some(p.id.as_str());
                            let pid = p.id.clone();
                            let btn =
                                Button::new(("onboard-notion-tag-prop", i)).label(p.name.clone());
                            let btn = if sel { btn.primary() } else { btn.secondary() };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.notion.tag_property = Some(pid.clone());
                                    m.notion.tag_option = None;
                                    m.invalidate_notion_preview();
                                }
                                cx.notify();
                            }))
                        })),
                )
                .when(!selected_tag_options.is_empty(), |el| {
                    el.child(
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child({
                                let sel = nf.tag_option.as_deref().unwrap_or("").is_empty();
                                let btn = Button::new("onboard-notion-tag-opt-all").label("전체");
                                let btn = if sel { btn.primary() } else { btn.secondary() };
                                btn.on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(m) = this.onboard_modal.as_mut() {
                                        m.notion.tag_option = None;
                                        m.invalidate_notion_preview();
                                    }
                                    cx.notify();
                                }))
                            })
                            .children(selected_tag_options.iter().enumerate().map(|(i, opt)| {
                                let sel = nf.tag_option.as_deref() == Some(opt.id.as_str());
                                let oid = opt.id.clone();
                                let btn = Button::new(("onboard-notion-tag-opt", i))
                                    .label(opt.name.clone());
                                let btn = if sel { btn.primary() } else { btn.secondary() };
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(m) = this.onboard_modal.as_mut() {
                                        m.notion.tag_option = Some(oid.clone());
                                        m.invalidate_notion_preview();
                                    }
                                    cx.notify();
                                }))
                            })),
                    )
                }),
        );

        // Status property & option
        let selected_status_options: Vec<NotionChoice> = state
            .notion_properties
            .iter()
            .find(|p| nf.status_property.as_deref() == Some(p.id.as_str()))
            .map(|p| p.options.clone())
            .unwrap_or_default();
        col = col.child(
            v_flex()
                .gap_1p5()
                .child(field_label("상태 열 · 가져올 상태", palette))
                .child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .child({
                            let sel = nf.status_property.as_deref().unwrap_or("").is_empty();
                            let btn = Button::new("onboard-notion-status-none").label("사용 안 함");
                            let btn = if sel { btn.primary() } else { btn.secondary() };
                            btn.on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.notion.status_property = None;
                                    m.notion.status_option = None;
                                    m.notion.stage_statuses = None;
                                    m.invalidate_notion_preview();
                                }
                                cx.notify();
                            }))
                        })
                        .children(status_props.iter().enumerate().map(|(i, p)| {
                            let sel = nf.status_property.as_deref() == Some(p.id.as_str());
                            let pid = p.id.clone();
                            let btn = Button::new(("onboard-notion-status-prop", i))
                                .label(p.name.clone());
                            let btn = if sel { btn.primary() } else { btn.secondary() };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.notion.status_property = Some(pid.clone());
                                    m.notion.status_option = None;
                                    m.notion.stage_statuses = None;
                                    m.invalidate_notion_preview();
                                }
                                cx.notify();
                            }))
                        })),
                )
                .when(!selected_status_options.is_empty(), |el| {
                    el.child(
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .child({
                                let sel = nf.status_option.as_deref().unwrap_or("").is_empty();
                                let btn =
                                    Button::new("onboard-notion-status-opt-all").label("전체");
                                let btn = if sel { btn.primary() } else { btn.secondary() };
                                btn.on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(m) = this.onboard_modal.as_mut() {
                                        m.notion.status_option = None;
                                        m.invalidate_notion_preview();
                                    }
                                    cx.notify();
                                }))
                            })
                            .children(selected_status_options.iter().enumerate().map(|(i, opt)| {
                                let sel = nf.status_option.as_deref() == Some(opt.id.as_str());
                                let oid = opt.id.clone();
                                let btn = Button::new(("onboard-notion-status-opt", i))
                                    .label(opt.name.clone());
                                let btn = if sel { btn.primary() } else { btn.secondary() };
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(m) = this.onboard_modal.as_mut() {
                                        m.notion.status_option = Some(oid.clone());
                                        m.invalidate_notion_preview();
                                    }
                                    cx.notify();
                                }))
                            })),
                    )
                }),
        );

        col = col.child(
            v_flex()
                .gap_1p5()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_2p5()
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(pill_badge("담당자", PillTone::Neutral, palette, None))
                        .child(flow_sep("+", palette))
                        .child(pill_badge("태그", PillTone::Neutral, palette, None))
                        .child(flow_sep("+", palette))
                        .child(pill_badge("상태", PillTone::Neutral, palette, None))
                        .child(flow_sep("→", palette))
                        .child(pill_badge("보드 동기화", PillTone::Info, palette, None)),
                )
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(pill_badge(
                            format!("태그: {work_tag}"),
                            PillTone::Info,
                            palette,
                            None,
                        ))
                        .child(flow_sep("+", palette))
                        .child(pill_badge("작업 레포", PillTone::Neutral, palette, None))
                        .child(flow_sep("→", palette))
                        .child(pill_badge("자동 시작", PillTone::Success, palette, None)),
                ),
        );

        // Optional advanced settings toggle (contains text & project DB row)
        col = col.child(
            v_flex()
                .gap_2()
                .border_t_1()
                .border_color(palette.border)
                .pt_2()
                .child(
                    Button::new("onboard-notion-adv-toggle")
                        .ghost()
                        .icon(if state.notion_advanced_open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .label("추가 필터 (문자열 포함 · 프로젝트 행)")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.onboard_modal.as_mut() {
                                m.notion_advanced_open = !m.notion_advanced_open;
                            }
                            cx.notify();
                        })),
                )
                .when(state.notion_advanced_open, |adv| {
                    let text_props: Vec<&NotionProperty> = state
                        .notion_properties
                        .iter()
                        .filter(|p| matches!(p.prop_type.as_str(), "title" | "rich_text"))
                        .collect();
                    let cid = nf.connection_id.clone();
                    adv.child(
                        v_flex()
                            .gap_2()
                            .pl_2()
                            .child(field_label("문자열 포함 조건 (열 · 포함 문자열)", palette))
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .flex_wrap()
                                    .child({
                                        let sel = nf
                                            .contains_property
                                            .as_deref()
                                            .unwrap_or("")
                                            .is_empty();
                                        let btn = Button::new("onboard-notion-contains-none")
                                            .label("사용 안 함");
                                        let btn =
                                            if sel { btn.primary() } else { btn.secondary() };
                                        btn.on_click(cx.listener(|this, _, window, cx| {
                                            if let Some(m) = this.onboard_modal.as_mut() {
                                                m.notion.contains_property = None;
                                                m.notion.contains_text = None;
                                                m.inputs
                                                    .notion_contains_text
                                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                                m.invalidate_notion_preview();
                                            }
                                            cx.notify();
                                        }))
                                    })
                                    .children(text_props.iter().enumerate().map(|(i, p)| {
                                        let sel = nf.contains_property.as_deref()
                                            == Some(p.id.as_str());
                                        let pid = p.id.clone();
                                        let btn = Button::new(("onboard-notion-contains-prop", i))
                                            .label(p.name.clone());
                                        let btn =
                                            if sel { btn.primary() } else { btn.secondary() };
                                        btn.on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(m) = this.onboard_modal.as_mut() {
                                                m.notion.contains_property = Some(pid.clone());
                                                m.invalidate_notion_preview();
                                            }
                                            cx.notify();
                                        }))
                                    })),
                            )
                            .child(Input::new(&state.inputs.notion_contains_text))
                            .child(field_label("프로젝트 행이 있는 DB (선택)", palette))
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .flex_wrap()
                                    .child({
                                        let sel = nf
                                            .project_data_source_id
                                            .as_deref()
                                            .unwrap_or("")
                                            .is_empty();
                                        let btn = Button::new("onboard-notion-proj-db-none")
                                            .label("사용 안 함");
                                        let btn =
                                            if sel { btn.primary() } else { btn.secondary() };
                                        btn.on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(m) = this.onboard_modal.as_mut() {
                                                m.notion.project_data_source_id = None;
                                                m.notion.project_page_id = None;
                                                m.notion.project_property = None;
                                                m.notion_rows.clear();
                                                m.invalidate_notion_preview();
                                            }
                                            cx.notify();
                                        }))
                                    })
                                    .children(state.notion_sources.iter().enumerate().map(
                                        |(i, ds)| {
                                            let sel = nf.project_data_source_id.as_deref()
                                                == Some(ds.id.as_str());
                                            let dsid = ds.id.clone();
                                            let cid_cl = cid.clone();
                                            let btn = Button::new(("onboard-notion-proj-db", i))
                                                .label(ds.name.clone());
                                            let btn =
                                                if sel { btn.primary() } else { btn.secondary() };
                                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(m) = this.onboard_modal.as_mut() {
                                                    let proj_prop = m
                                                        .notion_properties
                                                        .iter()
                                                        .find(|p| {
                                                            p.prop_type == "relation"
                                                                && p.data_source_id.as_deref()
                                                                    == Some(dsid.as_str())
                                                        })
                                                        .map(|p| p.id.clone());
                                                    m.notion.project_data_source_id =
                                                        Some(dsid.clone());
                                                    m.notion.project_page_id = None;
                                                    m.notion.project_property = proj_prop;
                                                    m.notion_rows.clear();
                                                    m.invalidate_notion_preview();
                                                }
                                                this.onboard_load_notion_rows(&cid_cl, &dsid, cx);
                                                cx.notify();
                                            }))
                                        },
                                    )),
                            )
                            .when(!state.notion_rows.is_empty(), |el| {
                                el.child(field_label("프로젝트 행 선택", palette)).child(
                                    h_flex().gap_1p5().flex_wrap().children(
                                        state.notion_rows.iter().enumerate().map(|(i, row)| {
                                            let sel = nf.project_page_id.as_deref()
                                                == Some(row.id.as_str());
                                            let rid = row.id.clone();
                                            let btn = Button::new(("onboard-notion-proj-row", i))
                                                .label(row.name.clone());
                                            let btn =
                                                if sel { btn.primary() } else { btn.secondary() };
                                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(m) = this.onboard_modal.as_mut() {
                                                    m.notion.project_page_id = Some(rid.clone());
                                                    m.invalidate_notion_preview();
                                                }
                                                cx.notify();
                                            }))
                                        }),
                                    ),
                                )
                            }),
                    )
                }),
        );

        // Ticket preview button & results
        col = col.child(render_notion_preview_block(state, false, palette, cx));
    }

    col.into_any_element()
}

fn render_notion_preview_block(
    state: &OnboardModalState,
    include_repos: bool,
    palette: &crate::theme::TpPalette,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let validation = validate_notion_filters(&state.notion);
    v_flex()
        .gap_2()
        .border_t_1()
        .border_color(palette.border)
        .pt_3()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    Button::new(if include_repos {
                        "onboard-notion-preview-confirm"
                    } else {
                        "onboard-notion-preview"
                    })
                    .secondary()
                    .loading(state.notion_preview.is_busy())
                    .disabled(validation.is_some() || state.notion_preview.is_busy())
                    .label("티켓 미리보기")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.onboard_preview_notion_tickets(include_repos, cx);
                    })),
                )
                .when_some(validation, |row, err| {
                    row.child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child(err),
                    )
                }),
        )
        .when_some(
            if include_repos {
                state.notion_error.clone()
            } else {
                None
            },
            |col, err| {
                col.child(
                    div()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.danger.s200)
                        .bg(palette.danger.s50)
                        .px_3()
                        .py_2()
                        .text_size(text_secondary_size())
                        .text_color(palette.danger.s700)
                        .child(err),
                )
            },
        )
        .when_some(state.notion_preview.preview.as_ref(), |col, prev| {
            let auto_cnt = prev.tickets.iter().filter(|t| t.auto_start).count();
            let summary = if include_repos {
                format!("조건에 맞는 티켓 {}개 · 자동 시작 {}개", prev.count, auto_cnt)
            } else {
                format!("조건에 맞는 티켓 {}개", prev.count)
            };
            col.child(
                v_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child(summary),
                    )
                    .when(!include_repos, |c| {
                        c.child(
                            div()
                                .text_size(text_secondary_size())
                                .text_color(palette.text_muted)
                                .child("레포를 고른 뒤 확인 단계에서 자동 시작 대상도 미리볼 수 있어요."),
                        )
                    })
                    .when(!prev.tickets.is_empty(), |c| {
                        c.child(
                            v_flex()
                                .max_h(px(160.))
                                .overflow_y_scrollbar()
                                .rounded_lg()
                                .border_1()
                                .border_color(palette.border)
                                .children(prev.tickets.iter().map(|t| {
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .gap_2()
                                        .px_3()
                                        .py_1p5()
                                        .border_b_1()
                                        .border_color(palette.border)
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(text_secondary_size())
                                                .text_color(palette.text_main)
                                                .child(t.title.clone()),
                                        )
                                        .when(include_repos, |row| {
                                            let (label, tone) = if t.auto_start {
                                                ("자동 시작", PillTone::Success)
                                            } else if t.stage == "other_project" {
                                                ("다른 프로젝트", PillTone::Neutral)
                                            } else {
                                                (t.stage.as_str(), PillTone::Neutral)
                                            };
                                            row.child(pill_badge(label, tone, palette, None))
                                        })
                                })),
                        )
                    }),
            )
        })
        .into_any_element()
}

fn render_step_repos(
    shell: &DesktopShell,
    state: &OnboardModalState,
    existing_repos: &[String],
    palette: &crate::theme::TpPalette,
    mono: &str,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let added_names: HashSet<&str> = state.added_repos.iter().map(|r| r.name.as_str()).collect();
    let linkable: Vec<String> = existing_repos
        .iter()
        .filter(|n| !added_names.contains(n.as_str()))
        .cloned()
        .collect();
    let picked_github: HashSet<&str> = state
        .added_repos
        .iter()
        .map(|r| r.github.as_str())
        .collect();

    let q = state.repo_search.trim().to_ascii_lowercase();
    let shown_gh: Vec<OnboardGithubRepo> = state
        .github_repos
        .as_ref()
        .map(|r| {
            r.repos
                .iter()
                .filter(|repo| !picked_github.contains(repo.full_name.as_str()))
                .filter(|repo| {
                    q.is_empty()
                        || repo.full_name.to_ascii_lowercase().contains(&q)
                        || repo
                            .description
                            .as_deref()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(&q)
                })
                .take(50)
                .cloned()
                .collect()
        })
        .unwrap_or_default();

    let cloning = state.is_cloning();
    let name_err = state.selected_repo_name_error(existing_repos);
    let can_add = state.can_add_selected_repo(existing_repos);

    let mut col = v_flex().gap_3();

    // 1. Added repos list
    if !state.added_repos.is_empty() {
        col = col.child(
            v_flex()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .children(state.added_repos.iter().enumerate().map(|(idx, r)| {
                    let repo_name_def = r.name.clone();
                    let repo_name_del = r.name.clone();
                    let is_default = state.default_repo == r.name;
                    h_flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(palette.border)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(mono.to_string())
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(r.name.clone()),
                        )
                        .child(h_flex().gap_1().items_center().children(
                            ONBOARD_REPO_ROLES.into_iter().enumerate().map(|(ri, role)| {
                                let active = r.role == role;
                                let rname = r.name.clone();
                                let btn = Button::new(("onboard-role", idx * 10 + ri)).label(role);
                                let btn = if active {
                                    btn.primary()
                                } else {
                                    btn.secondary()
                                };
                                btn.on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(m) = this.onboard_modal.as_mut()
                                        && let Some(item) =
                                            m.added_repos.iter_mut().find(|x| x.name == rname)
                                    {
                                        item.role = role.to_string();
                                    }
                                    cx.notify();
                                }))
                            }),
                        ))
                        .child({
                            let btn = Button::new(("onboard-default-repo", idx)).label("기본 레포");
                            let btn = if is_default {
                                btn.primary()
                            } else {
                                btn.secondary()
                            };
                            btn.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.default_repo = repo_name_def.clone();
                                }
                                cx.notify();
                            }))
                        })
                        .child(
                            Button::new(("onboard-remove-repo", idx))
                                .ghost()
                                .icon(IconName::Delete)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(m) = this.onboard_modal.as_mut() {
                                        m.remove_repo(&repo_name_del);
                                    }
                                    cx.notify();
                                })),
                        )
                })),
        );
    }

    col = col.child(
        div()
            .text_size(text_secondary_size())
            .text_color(palette.text_muted)
            .child("기본 레포의 체크아웃에서 채팅이 돌고, 나머지 레포는 함께 열려요."),
    );

    // 2. Link already-registered repos
    if !linkable.is_empty() {
        let cfg_repos = shell
            .global_settings_state
            .config
            .as_ref()
            .map(|c| &c.config.repo);
        col = col.child(
            v_flex()
                .gap_1p5()
                .child(field_label("이미 등록된 레포 넣기", palette))
                .child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .children(linkable.into_iter().enumerate().map(|(i, name)| {
                            let gh = cfg_repos
                                .and_then(|m| m.get(&name))
                                .and_then(|r| r.github.clone())
                                .unwrap_or_default();
                            let name_click = name.clone();
                            Button::new(("onboard-link-repo", i))
                                .secondary()
                                .icon(IconName::Plus)
                                .label(name)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(m) = this.onboard_modal.as_mut() {
                                        m.add_repo(OnboardAddedRepo {
                                            name: name_click.clone(),
                                            github: gh.clone(),
                                            description: String::new(),
                                            path: String::new(),
                                            role: "app".to_string(),
                                            registered: true,
                                        });
                                    }
                                    cx.notify();
                                }))
                        })),
                ),
        );
    }

    // 3. GitHub Repo Picker card (Existing repo link/clone vs Create new GitHub repo)
    let mode_tabs = h_flex()
        .gap_2()
        .child({
            let active = state.repo_picker_mode == RepoPickerMode::Existing;
            let btn = Button::new("onboard-picker-existing")
                .disabled(cloning || state.creating_repo)
                .label("기존 레포 연결");
            let btn = if active {
                btn.primary()
            } else {
                btn.secondary()
            };
            btn.on_click(cx.listener(|this, _, _, cx| {
                if let Some(m) = this.onboard_modal.as_mut() {
                    m.repo_picker_mode = RepoPickerMode::Existing;
                    m.create_error = None;
                }
                this.onboard_schedule_clone_preview();
                cx.notify();
            }))
        })
        .child({
            let active = state.repo_picker_mode == RepoPickerMode::Create;
            let btn = Button::new("onboard-picker-create")
                .disabled(cloning || state.creating_repo)
                .label("새 GitHub 레포 만들기");
            let btn = if active {
                btn.primary()
            } else {
                btn.secondary()
            };
            btn.on_click(cx.listener(|this, _, _, cx| {
                if let Some(m) = this.onboard_modal.as_mut() {
                    m.repo_picker_mode = RepoPickerMode::Create;
                    m.create_error = None;
                }
                this.onboard_schedule_clone_preview();
                cx.notify();
            }))
        });

    let mut picker = v_flex()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .p_3()
        .child(mode_tabs);

    // Draft suggested repos quick-pick banners
    if !state.suggested_repos.is_empty() {
        let pending_suggested: Vec<SuggestedDraftRepo> = state
            .suggested_repos
            .iter()
            .filter(|s| {
                !picked_github
                    .iter()
                    .any(|gh| gh.eq_ignore_ascii_case(&s.github))
            })
            .cloned()
            .collect();
        if !pending_suggested.is_empty() {
            picker = picker.child(
                v_flex()
                    .gap_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.info.s200)
                    .bg(palette.info.s50)
                    .p_2p5()
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .font_semibold()
                            .text_color(palette.info.s800)
                            .child("초안에서 제안한 GitHub 레포"),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .flex_wrap()
                            .children(pending_suggested.into_iter().enumerate().map(|(i, sug)| {
                                let label = format!("{} ({})", sug.github, sug.role);
                                Button::new(("onboard-draft-sug-repo", i))
                                    .secondary()
                                    .icon(IconName::Plus)
                                    .label(label)
                                    .disabled(cloning || state.creating_repo)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(m) = this.onboard_modal.as_mut() {
                                            m.abort_clone_polling();
                                            m.invalidate_repo_requests();
                                            m.repo_picker_mode = RepoPickerMode::Existing;
                                            m.selected_gh = Some(OnboardGithubRepo {
                                                full_name: sug.github.clone(),
                                                description: (!sug.description.is_empty())
                                                    .then(|| sug.description.clone()),
                                                default_branch: None,
                                            });
                                            m.repo_name = sug.name.clone();
                                            m.repo_desc = sug.description.clone();
                                            m.pending_role = sug.role.clone();
                                            m.pending_default = sug.is_default;
                                            m.repo_path.clear();
                                            m.clone_job = None;
                                            m.repo_inputs_sync.clear_pending();
                                            m.reset_repo_check();
                                            m.inputs.repo_name.update(cx, |s, cx| {
                                                s.set_value(sug.name.clone(), window, cx)
                                            });
                                            m.inputs.repo_desc.update(cx, |s, cx| {
                                                s.set_value(sug.description.clone(), window, cx)
                                            });
                                            m.inputs
                                                .repo_path
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                        }
                                        this.onboard_schedule_clone_preview();
                                        cx.notify();
                                    }))
                            })),
                    ),
            );
        }
    }

    if !state.suggested_create_repos.is_empty() {
        picker = picker.child(
            v_flex()
                .gap_1p5()
                .rounded_lg()
                .border_1()
                .border_color(palette.primary_scale.s200)
                .bg(palette.primary_scale.s50)
                .p_2p5()
                .child(
                    div()
                        .text_size(text_secondary_size())
                        .font_semibold()
                        .text_color(palette.primary_scale.s800)
                        .child("초안에서 제안한 새 GitHub 레포"),
                )
                .child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .children(
                            state
                                .suggested_create_repos
                                .iter()
                                .cloned()
                                .enumerate()
                                .map(|(i, spec)| {
                                    let gh_label = match spec.owner.as_deref() {
                                        Some(o) if !o.trim().is_empty() => {
                                            format!("{o}/{}", spec.name)
                                        }
                                        _ => spec.name.clone(),
                                    };
                                    Button::new(("onboard-draft-create-sug", i))
                                        .secondary()
                                        .icon(IconName::Plus)
                                        .label(gh_label)
                                        .disabled(cloning || state.creating_repo)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if let Some(m) = this.onboard_modal.as_mut() {
                                                m.repo_picker_mode = RepoPickerMode::Create;
                                                m.create_owner =
                                                    spec.owner.clone().unwrap_or_default();
                                                m.create_name = spec.name.clone();
                                                m.create_desc =
                                                    spec.description.clone().unwrap_or_default();
                                                m.create_private = spec.private.unwrap_or(true);
                                                m.create_init_readme =
                                                    spec.init_readme.unwrap_or(false);
                                                m.create_role =
                                                    normalize_draft_role(spec.role.as_deref())
                                                        .to_string();
                                                m.create_default = spec.default.unwrap_or(false);
                                                m.create_error = None;
                                                let owner_v = m.create_owner.clone();
                                                let name_v = m.create_name.clone();
                                                let desc_v = m.create_desc.clone();
                                                m.inputs.create_owner.update(cx, |s, cx| {
                                                    s.set_value(owner_v, window, cx)
                                                });
                                                m.inputs.create_name.update(cx, |s, cx| {
                                                    s.set_value(name_v, window, cx)
                                                });
                                                m.inputs.create_desc.update(cx, |s, cx| {
                                                    s.set_value(desc_v, window, cx)
                                                });
                                            }
                                            this.onboard_schedule_clone_preview();
                                            cx.notify();
                                        }))
                                }),
                        ),
                ),
        );
    }

    let clone_root = shell
        .global_settings_state
        .config
        .as_ref()
        .map(|c| c.config.global.clone_root.as_str())
        .unwrap_or("");

    if state.repo_picker_mode == RepoPickerMode::Create {
        picker = picker.child(render_create_repo_panel(
            state,
            existing_repos,
            clone_root,
            palette,
            mono,
            cx,
        ));
        return col.child(picker).into_any_element();
    }

    picker = picker.child(
        h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().child(Input::new(&state.inputs.repo_search)))
            .child(
                Button::new("onboard-gh-refresh")
                    .secondary()
                    .icon(IconName::RefreshCw)
                    .loading(state.github_req.is_in_flight())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.onboard_load_github_repos(true, cx);
                    })),
            ),
    );

    if let Some(err) = state.github_repos.as_ref().and_then(|r| r.error.as_ref()) {
        picker = picker.child(hint_banner(
            format!("GitHub 레포 목록을 못 불러왔어요: {err}"),
            palette,
        ));
    }

    if state.github_repos.is_none() {
        picker = picker.child(
            div()
                .text_sm()
                .text_color(palette.text_muted)
                .child("불러오는 중…"),
        );
    } else if shown_gh.is_empty() {
        picker = picker.child(
            div()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .px_3()
                .py_2()
                .text_sm()
                .text_color(palette.text_muted)
                .child("맞는 레포가 없어요"),
        );
    } else {
        picker = picker.child(
            v_flex()
                .id("onboard-gh-repo-list")
                .max_h(px(190.))
                .overflow_y_scrollbar()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .children(shown_gh.into_iter().enumerate().map(|(i, repo)| {
                    let is_sel = state
                        .selected_gh
                        .as_ref()
                        .is_some_and(|g| g.full_name == repo.full_name);
                    let repo_click = repo.clone();
                    h_flex()
                        .id(("onboard-gh-item", i))
                        .cursor_pointer()
                        .gap_2()
                        .items_center()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(palette.border)
                        .bg(if is_sel {
                            palette.primary_scale.s50
                        } else {
                            palette.surface
                        })
                        .hover(|s| if is_sel { s } else { s.bg(palette.grey.s50) })
                        .when(!cloning && !state.repo_req.is_in_flight(), |el| {
                            el.on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.abort_clone_polling();
                                    m.invalidate_repo_requests();
                                    let short =
                                        default_repo_name_from_github(&repo_click.full_name);
                                    let desc =
                                        repo_click.description.clone().unwrap_or_default();
                                    m.selected_gh = Some(repo_click.clone());
                                    m.repo_name = short.clone();
                                    m.repo_desc = desc.clone();
                                    m.pending_role = "app".to_string();
                                    m.pending_default = false;
                                    m.repo_path.clear();
                                    m.clone_job = None;
                                    m.repo_inputs_sync.clear_pending();
                                    m.reset_repo_check();
                                    m.inputs
                                        .repo_name
                                        .update(cx, |s, cx| s.set_value(short, window, cx));
                                    m.inputs
                                        .repo_desc
                                        .update(cx, |s, cx| s.set_value(desc, window, cx));
                                    m.inputs
                                        .repo_path
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                }
                                this.onboard_schedule_clone_preview();
                                cx.notify();
                            }))
                        })
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(palette.text_main)
                                .child(repo.full_name),
                        )
                        .when_some(repo.description, |row, d| {
                            row.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.text_muted)
                                    .child(d),
                            )
                        })
                })),
        );
    }

    // Selected GitHub repo detail panel
    if let Some(gh) = &state.selected_gh {
        let gh_full = gh.full_name.clone();
        let path_trimmed = state.repo_path.trim().to_string();
        let check_feedback = state
            .path_check
            .as_ref()
            .filter(|_| state.checked_path == path_trimmed)
            .map(|check| {
                if check.matches {
                    div()
                        .text_sm()
                        .text_color(palette.success.s700)
                        .child(format!("git 레포이고 origin이 {gh_full}이에요."))
                } else {
                    let msg = if !check.exists {
                        "폴더가 없어요.".to_string()
                    } else if !check.is_git {
                        "git 레포의 최상위 폴더가 아니에요.".to_string()
                    } else {
                        format!(
                            "origin이 달라요 ({}). 이 경로로는 등록할 수 없어요.",
                            check.origin.as_deref().unwrap_or("없음")
                        )
                    };
                    div()
                        .text_sm()
                        .text_color(palette.danger.s700)
                        .child(msg)
                }
            });

        picker = picker
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(field_label("레포 이름", palette))
                            .child(
                                Input::new(&state.inputs.repo_name)
                                    .disabled(cloning || state.repo_req.is_in_flight()),
                            )
                            .when_some(name_err, |c, err| {
                                c.child(
                                    div()
                                        .text_size(text_secondary_size())
                                        .text_color(palette.danger.s700)
                                        .child(err),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1()
                            .child(field_label("설명", palette))
                            .child(Input::new(&state.inputs.repo_desc)),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(field_label("로컬 체크아웃", palette))
                    .child(
                        h_flex()
                            .gap_2()
                            .child({
                                let active = state.checkout_mode == CheckoutMode::Clone;
                                let btn = Button::new("onboard-mode-clone")
                                    .disabled(cloning || state.repo_req.is_in_flight())
                                    .label("자동 클론");
                                let btn = if active {
                                    btn.primary()
                                } else {
                                    btn.secondary()
                                };
                                btn.on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(m) = this.onboard_modal.as_mut() {
                                        m.abort_clone_polling();
                                        m.invalidate_repo_requests();
                                        m.checkout_mode = CheckoutMode::Clone;
                                        m.repo_path.clear();
                                        m.clone_job = None;
                                        m.repo_inputs_sync.clear_pending();
                                        m.reset_repo_check();
                                        m.inputs
                                            .repo_path
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    this.onboard_schedule_clone_preview();
                                    cx.notify();
                                }))
                            })
                            .child({
                                let active = state.checkout_mode == CheckoutMode::Path;
                                let btn = Button::new("onboard-mode-path")
                                    .disabled(cloning || state.repo_req.is_in_flight())
                                    .label("기존 경로 입력");
                                let btn = if active {
                                    btn.primary()
                                } else {
                                    btn.secondary()
                                };
                                btn.on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(m) = this.onboard_modal.as_mut() {
                                        m.abort_clone_polling();
                                        m.invalidate_repo_requests();
                                        m.checkout_mode = CheckoutMode::Path;
                                        m.repo_path.clear();
                                        m.clone_job = None;
                                        m.repo_inputs_sync.clear_pending();
                                        m.reset_repo_check();
                                        m.inputs
                                            .repo_path
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    this.onboard_schedule_clone_preview();
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(if state.checkout_mode == CheckoutMode::Clone {
                        let preview_path = state
                            .clone_job
                            .as_ref()
                            .map(|j| j.path.clone())
                            .unwrap_or_else(|| preview_clone_target_path(clone_root, &state.repo_name));
                        let badge = resolve_clone_preview_badge(
                            false,
                            &preview_path,
                            name_err.is_none() && !cloning && state.clone_job.is_none(),
                            state.clone_preview_req.is_in_flight(),
                            &state.clone_preview_path,
                            state.clone_preview_exists,
                            state.clone_job.as_ref().map(|j| &j.status),
                        );
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .flex_wrap()
                                    .gap_2()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(palette.border)
                                    .bg(palette.grey.s50)
                                    .px_3()
                                    .py_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(mono.to_string())
                                            .text_size(text_secondary_size())
                                            .text_color(palette.text_main)
                                            .child(preview_path),
                                    )
                                    .when_some(badge, |row, (label, tone)| {
                                        row.child(pill_badge(label, tone, palette, None))
                                    }),
                            )
                            .child(
                                Button::new("onboard-start-clone")
                                    .primary()
                                    .loading(cloning)
                                    .disabled(state.repo_req.is_in_flight() || name_err.is_some() || cloning)
                                    .label(format!("{} 클론", gh.full_name))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.onboard_start_clone(window, cx);
                                    })),
                            )
                            .when_some(
                                state
                                    .clone_job
                                    .as_ref()
                                    .filter(|j| j.status == OnboardCloneStatus::Error),
                                |c, job| {
                                    c.child(
                                        div()
                                            .rounded_lg()
                                            .bg(palette.danger.s50)
                                            .p_2()
                                            .text_size(text_secondary_size())
                                            .text_color(palette.danger.s700)
                                            .child(
                                                job.error
                                                    .clone()
                                                    .unwrap_or_else(|| "클론 실패".to_string()),
                                            ),
                                    )
                                },
                            )
                            .into_any_element()
                    } else {
                        let p_check = state.repo_path.clone();
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().flex_1().child(Input::new(&state.inputs.repo_path)))
                            .child(
                                Button::new("onboard-check-path")
                                    .secondary()
                                    .loading(state.repo_req.is_in_flight())
                                    .disabled(state.repo_req.is_in_flight() || path_trimmed.is_empty())
                                    .label("확인")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.onboard_check_path(p_check.clone(), cx);
                                    })),
                            )
                            .into_any_element()
                    })
                    .when_some(state.repo_error.clone(), |c, err| {
                        c.child(
                            div()
                                .rounded_lg()
                                .border_1()
                                .border_color(palette.danger.s200)
                                .bg(palette.danger.s50)
                                .px_3()
                                .py_2()
                                .text_size(text_secondary_size())
                                .text_color(palette.danger.s700)
                                .child(err),
                        )
                    })
                    .when_some(check_feedback, |c, fb| c.child(fb)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("onboard-add-selected-repo")
                            .primary()
                            .icon(IconName::Plus)
                            .disabled(!can_add)
                            .label("이 레포 추가")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(m) = this.onboard_modal.as_mut()
                                    && let Some(gh) = m.selected_gh.clone()
                                {
                                    let entry = OnboardAddedRepo {
                                        name: m.repo_name.clone(),
                                        github: gh.full_name,
                                        description: m.repo_desc.clone(),
                                        path: m.repo_path.trim().to_string(),
                                        role: if m.pending_role.is_empty() {
                                            "app".to_string()
                                        } else {
                                            m.pending_role.clone()
                                        },
                                        registered: false,
                                    };
                                    let make_default = m.pending_default;
                                    m.add_repo_with_default(entry, make_default);
                                    m.clear_selected_repo(window, cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("onboard-clear-selected-repo")
                            .secondary()
                            .disabled(cloning)
                            .label("선택 취소")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.clear_selected_repo(window, cx);
                                }
                                cx.notify();
                            })),
                    ),
            );
    }

    col.child(picker).into_any_element()
}

fn render_create_repo_panel(
    state: &OnboardModalState,
    existing_repos: &[String],
    clone_root: &str,
    palette: &crate::theme::TpPalette,
    mono: &str,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let taken = state.taken_repo_names(existing_repos);
    let name_err = if state.create_name.is_empty() {
        None
    } else {
        validate_create_repo_name(&state.create_name, &taken)
    };
    let owner_err = validate_create_repo_owner(&state.create_owner);
    let desc_err = validate_create_repo_description(&state.create_desc);
    let can_submit = !state.creating_repo
        && !state.is_cloning()
        && validate_create_repo_name(&state.create_name, &taken).is_none()
        && owner_err.is_none()
        && desc_err.is_none();

    let owner_suggestions = state
        .github_repos
        .as_ref()
        .map(|r| extract_owner_suggestions(&r.repos))
        .unwrap_or_default();

    let existing_repos_owned = existing_repos.to_vec();
    let create_preview_path = preview_clone_target_path(clone_root, &state.create_name);
    let create_badge = resolve_clone_preview_badge(
        true,
        &create_preview_path,
        !state.creating_repo
            && !state.is_cloning()
            && !state.create_name.trim().is_empty()
            && name_err.is_none(),
        state.clone_preview_req.is_in_flight(),
        &state.clone_preview_path,
        state.clone_preview_exists,
        None,
    );

    v_flex()
        .gap_3()
        .child(
            h_flex()
                .justify_between()
                .items_center()
                .flex_wrap()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .px_3()
                .py_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(mono.to_string())
                        .text_size(text_secondary_size())
                        .text_color(palette.text_main)
                        .child(create_preview_path),
                )
                .when_some(create_badge, |row, (label, tone)| {
                    row.child(pill_badge(label, tone, palette, None))
                }),
        )
        .child(
            h_flex()
                .gap_3()
                .items_start()
                .child(
                    v_flex()
                        .flex_1()
                        .gap_1()
                        .child(field_label("Owner (선택)", palette))
                        .child(
                            Input::new(&state.inputs.create_owner).disabled(state.creating_repo),
                        )
                        .when_some(owner_err, |c, err| {
                            c.child(
                                div()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.danger.s700)
                                    .child(err),
                            )
                        }),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .gap_1()
                        .child(field_label("레포 이름", palette))
                        .child(
                            Input::new(&state.inputs.create_name).disabled(state.creating_repo),
                        )
                        .when_some(name_err, |c, err| {
                            c.child(
                                div()
                                    .text_size(text_secondary_size())
                                    .text_color(palette.danger.s700)
                                    .child(err),
                            )
                        }),
                ),
        )
        .when(!owner_suggestions.is_empty(), |col| {
            col.child(
                h_flex()
                    .gap_1p5()
                    .flex_wrap()
                    .items_center()
                    .child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.text_muted)
                            .child("빠른 선택:"),
                    )
                    .children(owner_suggestions.into_iter().take(8).enumerate().map(
                        |(i, owner)| {
                            let active = state.create_owner.trim().eq_ignore_ascii_case(&owner);
                            let btn = Button::new(("onboard-owner-sug", i))
                                .label(owner.clone())
                                .disabled(state.creating_repo);
                            let btn = if active {
                                btn.primary()
                            } else {
                                btn.secondary()
                            };
                            btn.on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.create_owner = owner.clone();
                                    m.create_error = None;
                                    m.inputs.create_owner.update(cx, |s, cx| {
                                        s.set_value(owner.clone(), window, cx)
                                    });
                                }
                                cx.notify();
                            }))
                        },
                    )),
            )
        })
        .child(
            v_flex()
                .gap_1()
                .child(field_label("설명 (선택, 최대 350자)", palette))
                .child(Input::new(&state.inputs.create_desc).disabled(state.creating_repo))
                .when_some(desc_err, |c, err| {
                    c.child(
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.danger.s700)
                            .child(err),
                    )
                }),
        )
        .child(
            h_flex()
                .gap_3()
                .flex_wrap()
                .items_center()
                .child(
                    h_flex()
                        .gap_1p5()
                        .items_center()
                        .child(field_label("공개 범위", palette))
                        .child({
                            let btn = Button::new("onboard-create-private")
                                .label("Private")
                                .disabled(state.creating_repo);
                            let btn = if state.create_private {
                                btn.primary()
                            } else {
                                btn.secondary()
                            };
                            btn.on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.create_private = true;
                                }
                                cx.notify();
                            }))
                        })
                        .child({
                            let btn = Button::new("onboard-create-public")
                                .label("Public")
                                .disabled(state.creating_repo);
                            let btn = if !state.create_private {
                                btn.primary()
                            } else {
                                btn.secondary()
                            };
                            btn.on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = this.onboard_modal.as_mut() {
                                    m.create_private = false;
                                }
                                cx.notify();
                            }))
                        }),
                )
                .child({
                    let btn = Button::new("onboard-create-readme")
                        .label(if state.create_init_readme {
                            "README.md 생성: 예"
                        } else {
                            "README.md 생성: 아니오"
                        })
                        .disabled(state.creating_repo);
                    let btn = if state.create_init_readme {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(|this, _, _, cx| {
                        if let Some(m) = this.onboard_modal.as_mut() {
                            m.create_init_readme = !m.create_init_readme;
                        }
                        cx.notify();
                    }))
                }),
        )
        .child(
            h_flex()
                .gap_1p5()
                .items_center()
                .flex_wrap()
                .child(field_label("역할", palette))
                .children(ONBOARD_REPO_ROLES.into_iter().enumerate().map(|(i, role)| {
                    let active = state.create_role == role;
                    let btn = Button::new(("onboard-create-role", i))
                        .label(role)
                        .disabled(state.creating_repo);
                    let btn = if active {
                        btn.primary()
                    } else {
                        btn.secondary()
                    };
                    btn.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(m) = this.onboard_modal.as_mut() {
                            m.create_role = role.to_string();
                        }
                        cx.notify();
                    }))
                })),
        )
        .when_some(state.create_error.clone(), |c, err| {
            c.child(
                div()
                    .rounded_lg()
                    .border_1()
                    .border_color(palette.danger.s200)
                    .bg(palette.danger.s50)
                    .px_3()
                    .py_2()
                    .text_size(text_secondary_size())
                    .text_color(palette.danger.s700)
                    .child(err),
            )
        })
        .child(
            Button::new("onboard-create-repo-submit")
                .primary()
                .loading(state.creating_repo)
                .disabled(!can_submit)
                .icon(IconName::Plus)
                .label("새 레포 생성 및 클론")
                .on_click(cx.listener(move |this, _, _window, cx| {
                    this.onboard_create_repo(existing_repos_owned.clone(), cx);
                })),
        )
        .into_any_element()
}

fn push_added_repo_with_default(
    added_repos: &mut Vec<OnboardAddedRepo>,
    default_repo: &mut String,
    repo: OnboardAddedRepo,
    make_default: bool,
) {
    if make_default || default_repo.is_empty() {
        *default_repo = repo.name.clone();
    }
    added_repos.push(repo);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CreatedRepoSelection {
    pub repo_picker_mode: RepoPickerMode,
    pub checkout_mode: CheckoutMode,
    pub selected_gh: OnboardGithubRepo,
    pub repo_name: String,
    pub repo_desc: String,
    pub pending_role: String,
    pub pending_default: bool,
    pub repo_path: String,
    pub clone_job: OnboardCloneJob,
}

pub(crate) fn build_created_repo_selection(
    created: tp_core::OnboardCreateRepoResponse,
    local_name: &str,
    desc: &str,
    role: &str,
    is_default: bool,
) -> CreatedRepoSelection {
    CreatedRepoSelection {
        repo_picker_mode: RepoPickerMode::Existing,
        checkout_mode: CheckoutMode::Clone,
        selected_gh: OnboardGithubRepo {
            full_name: created.github,
            description: (!desc.is_empty()).then(|| desc.to_string()),
            default_branch: None,
        },
        repo_name: local_name.to_string(),
        repo_desc: desc.to_string(),
        pending_role: role.to_string(),
        pending_default: is_default,
        repo_path: created.path,
        clone_job: created.clone,
    }
}

pub(crate) fn apply_created_repo_to_modal(
    modal: &mut OnboardModalState,
    created: tp_core::OnboardCreateRepoResponse,
    local_name: &str,
    desc: &str,
    role: &str,
    is_default: bool,
) {
    let sel = build_created_repo_selection(created, local_name, desc, role, is_default);
    modal.abort_clone_polling();
    modal.clear_clone_preview();
    modal.invalidate_repo_requests();
    modal.repo_picker_mode = sel.repo_picker_mode;
    modal.checkout_mode = sel.checkout_mode;
    modal.selected_gh = Some(sel.selected_gh);
    modal.repo_name = sel.repo_name;
    modal.repo_desc = sel.repo_desc;
    modal.pending_role = sel.pending_role;
    modal.pending_default = sel.pending_default;
    modal.repo_path = sel.repo_path;
    modal.clone_job = Some(sel.clone_job);
    modal.suggested_create_repos.retain(|s| s.name != local_name);
    modal.reset_repo_check();
    modal.repo_inputs_sync.mark_pending();
}

pub(crate) fn classify_draft_repos(
    draft: &ProjectDraft,
    configured_repos: Option<&std::collections::HashMap<String, tp_core::RepoConf>>,
    added_repos: &mut Vec<OnboardAddedRepo>,
    default_repo: &mut String,
    suggested_repos: &mut Vec<SuggestedDraftRepo>,
    mut suggested_create_repos: Option<&mut Vec<OnboardCreateRepoSpec>>,
) {
    let mut seen_reg: HashSet<String> = added_repos.iter().map(|r| r.name.clone()).collect();
    let mut seen_sug: HashSet<String> = suggested_repos
        .iter()
        .map(|s| s.github.to_ascii_lowercase())
        .chain(
            added_repos
                .iter()
                .filter(|r| !r.github.trim().is_empty())
                .map(|r| r.github.trim().to_ascii_lowercase()),
        )
        .collect();
    let mut seen_create: HashSet<String> = HashSet::new();

    for entry in &draft.repos {
        if let Some(cr) = &entry.create_repo
            && !cr.name.trim().is_empty()
        {
            if let Some(out) = suggested_create_repos.as_deref_mut() {
                let cr_name = cr.name.trim().to_string();
                let cr_owner = cr
                    .owner
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let key = format!("{}/{}", cr_owner.as_deref().unwrap_or(""), cr_name)
                    .to_ascii_lowercase();
                if seen_create.insert(key) {
                    out.push(OnboardCreateRepoSpec {
                        owner: cr_owner,
                        name: cr_name,
                        description: cr
                            .description
                            .clone()
                            .or_else(|| entry.description.clone())
                            .filter(|s| !s.trim().is_empty()),
                        private: Some(cr.private.unwrap_or(true)),
                        init_readme: Some(cr.init_readme.unwrap_or(false)),
                        role: Some(
                            normalize_draft_role(cr.role.as_deref().or(entry.role.as_deref()))
                                .to_string(),
                        ),
                        default: Some(cr.default.unwrap_or(entry.default.unwrap_or(false))),
                    });
                }
            }
            continue;
        }

        let matched_key = configured_repos.and_then(|map| {
            let gh = entry.github.as_deref().map(str::trim).unwrap_or("");
            if !gh.is_empty() {
                for (k, conf) in map {
                    if conf
                        .github
                        .as_deref()
                        .is_some_and(|g| g.trim().eq_ignore_ascii_case(gh))
                    {
                        return Some(k.clone());
                    }
                }
            }
            let by_key = entry
                .repo
                .as_deref()
                .or(entry.name.as_deref())
                .map(str::trim)
                .unwrap_or("");
            if !by_key.is_empty()
                && let Some(conf) = map.get(by_key)
                && (gh.is_empty()
                    || conf
                        .github
                        .as_deref()
                        .is_some_and(|g| g.trim().eq_ignore_ascii_case(gh)))
            {
                return Some(by_key.to_string());
            }
            None
        });

        if let Some(key) = matched_key {
            if seen_reg.insert(key.clone()) {
                let conf = configured_repos.and_then(|m| m.get(&key));
                let role = normalize_draft_role(entry.role.as_deref()).to_string();
                let is_default = entry.default.unwrap_or(false);
                let repo = OnboardAddedRepo {
                    name: key,
                    github: conf
                        .and_then(|c| c.github.clone())
                        .or_else(|| entry.github.clone())
                        .unwrap_or_default(),
                    description: conf
                        .and_then(|c| c.description.clone())
                        .or_else(|| entry.description.clone())
                        .unwrap_or_default(),
                    path: conf
                        .and_then(|c| c.path.clone())
                        .or_else(|| entry.path.clone())
                        .unwrap_or_default(),
                    role,
                    registered: true,
                };
                if !repo.github.trim().is_empty() {
                    seen_sug.insert(repo.github.trim().to_ascii_lowercase());
                }
                push_added_repo_with_default(added_repos, default_repo, repo, is_default);
            }
            continue;
        }

        if let Some(gh) = entry.github.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && seen_sug.insert(gh.to_ascii_lowercase())
        {
            let derived = entry
                .name
                .as_deref()
                .or(entry.repo.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| default_repo_name_from_github(gh));
            suggested_repos.push(SuggestedDraftRepo {
                github: gh.to_string(),
                name: derived,
                description: entry.description.clone().unwrap_or_default(),
                role: normalize_draft_role(entry.role.as_deref()).to_string(),
                is_default: entry.default.unwrap_or(false),
            });
        }
    }
}

pub(crate) fn reconcile_draft_repos(
    draft: &ProjectDraft,
    configured_repos: &std::collections::HashMap<String, tp_core::RepoConf>,
    added_repos: &mut Vec<OnboardAddedRepo>,
    default_repo: &mut String,
    suggested_repos: &mut Vec<SuggestedDraftRepo>,
) {
    suggested_repos.clear();
    classify_draft_repos(
        draft,
        Some(configured_repos),
        added_repos,
        default_repo,
        suggested_repos,
        None,
    );
}

pub(crate) fn apply_project_draft_to_modal(
    modal: &mut OnboardModalState,
    draft: &ProjectDraft,
    configured_repos: Option<&std::collections::HashMap<String, tp_core::RepoConf>>,
) {
    modal.from_draft = true;
    modal.draft_description = draft
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    if let Some(name) = draft.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        modal.name = name.to_string();
    }
    if let Some(id) = draft.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let auto = slugify_project_id(&modal.name);
        if id != auto {
            modal.custom_id = id.to_string();
            modal.custom_id_edited = true;
        }
    }

    if let Some(src) = draft.source.as_deref().map(str::trim) {
        modal.source = match src {
            "github" => Some(OnboardSource::Github),
            "asana" => Some(OnboardSource::Asana),
            "notion" => Some(OnboardSource::Notion),
            "none" => Some(OnboardSource::None),
            _ => modal.source,
        };
    }

    if modal.source == Some(OnboardSource::Asana)
        && let Some(gid) = draft
            .asana_gid
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        modal.asana_gid = gid.to_string();
    }

    if let Some(notion_val) = draft.notion.as_ref()
        && let Ok(parsed) = serde_json::from_value::<NotionFilters>(notion_val.clone())
    {
        if !parsed.connection_id.is_empty() {
            modal.notion.connection_id = parsed.connection_id;
        }
        if !parsed.data_source_id.is_empty() {
            modal.notion.data_source_id = parsed.data_source_id;
        }
        if parsed.assignee.as_deref().is_some_and(|s| !s.is_empty()) {
            modal.notion.assignee = parsed.assignee;
        }
        if parsed.contains_property.is_some() {
            modal.notion.contains_property = parsed.contains_property;
        }
        if parsed.contains_text.is_some() {
            modal.notion.contains_text = parsed.contains_text;
        }
        if parsed.people_property.is_some() {
            modal.notion.people_property = parsed.people_property;
        }
        if parsed.tag_property.is_some() {
            modal.notion.tag_property = parsed.tag_property;
        }
        if parsed.tag_option.is_some() {
            modal.notion.tag_option = parsed.tag_option;
        }
        if parsed.status_property.is_some() {
            modal.notion.status_property = parsed.status_property;
        }
        if parsed.status_option.is_some() {
            modal.notion.status_option = parsed.status_option;
        }
        if let Some(patch_stages) = parsed.stage_statuses {
            let mut merged = modal.notion.stage_statuses.clone().unwrap_or_default();
            for (k, v) in patch_stages {
                merged.insert(k, v);
            }
            modal.notion.stage_statuses = Some(merged);
        }
    }

    classify_draft_repos(
        draft,
        configured_repos,
        &mut modal.added_repos,
        &mut modal.default_repo,
        &mut modal.suggested_repos,
        Some(&mut modal.suggested_create_repos),
    );

    if let Some(spec) = resolve_draft_create_repo_spec(draft) {
        modal.repo_picker_mode = RepoPickerMode::Create;
        modal.create_owner = spec.owner.unwrap_or_default();
        modal.create_name = spec.name;
        modal.create_desc = spec.description.unwrap_or_default();
        modal.create_private = spec.private.unwrap_or(true);
        modal.create_init_readme = spec.init_readme.unwrap_or(false);
        modal.create_role = normalize_draft_role(spec.role.as_deref()).to_string();
        modal.create_default = spec.default.unwrap_or(false);
    }
}

fn render_step_confirm(
    state: &OnboardModalState,
    palette: &crate::theme::TpPalette,
    mono: &str,
    cx: &mut Context<DesktopShell>,
) -> AnyElement {
    let pid = state.effective_project_id();
    let source_text = match state.source {
        Some(OnboardSource::Asana) => {
            let pname = state
                .asana_response
                .as_ref()
                .and_then(|r| r.projects.iter().find(|p| p.gid == state.asana_gid))
                .map(|p| p.name.as_str())
                .unwrap_or(&state.asana_gid);
            format!("{} · {pname}", OnboardSource::Asana.summary_label())
        }
        Some(src) => src.summary_label().to_string(),
        None => "-".to_string(),
    };
    let repos_summary = state
        .added_repos
        .iter()
        .map(|r| {
            if r.name == state.default_repo {
                format!("{} (기본)", r.name)
            } else {
                r.name.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");

    v_flex()
        .gap_3()
        .child(
            v_flex()
                .gap_1p5()
                .rounded_lg()
                .border_1()
                .border_color(palette.border)
                .bg(palette.grey.s50)
                .p_3()
                .child(summary_row(
                    "이름",
                    format!("{} ({pid})", state.name.trim()),
                    palette,
                ))
                .child(summary_row("소스", source_text, palette))
                .child(summary_row("레포", repos_summary, palette)),
        )
        .when(state.source == Some(OnboardSource::Notion), |col| {
            col.child(render_notion_preview_block(state, true, palette, cx))
        })
        .when(!state.errors.is_empty(), |col| {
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
                    .children(state.errors.iter().map(|e| {
                        div()
                            .text_size(text_secondary_size())
                            .text_color(palette.danger.s700)
                            .child(format!("• {e}"))
                    })),
            )
        })
        .when(state.busy && state.dry_run_changes.is_none(), |col| {
            col.child(
                div()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("확인 중…"),
            )
        })
        .when_some(state.dry_run_changes.as_ref(), |col, changes| {
            let mono_owned = mono.to_string();
            col.child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(palette.text_main)
                            .child(format!("이 {}개 항목을 저장할까요?", changes.len())),
                    )
                    .child(
                        v_flex()
                            .id("onboard-diff-scroll")
                            .max_h(px(220.))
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
                                            .font_family(mono_owned.clone())
                                            .text_size(text_secondary_size())
                                            .font_semibold()
                                            .text_color(palette.text_main)
                                            .child(ch.key.clone()),
                                    )
                                    .child(
                                        div()
                                            .font_family(mono_owned.clone())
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
                                            .font_family(mono_owned.clone())
                                            .text_size(text_secondary_size())
                                            .text_color(palette.success.s700)
                                            .child(new_val),
                                    )
                            })),
                    ),
            )
        })
        .into_any_element()
}

fn summary_row(label: &str, value: String, palette: &crate::theme::TpPalette) -> AnyElement {
    h_flex()
        .gap_3()
        .items_baseline()
        .child(
            div()
                .w(px(56.))
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .text_color(palette.text_main)
                .child(value),
        )
        .into_any_element()
}

pub fn build_onboard_config_updates(
    pid: &str,
    name: &str,
    source: Option<OnboardSource>,
    asana_gid: &str,
    notion: &NotionFilters,
    added_repos: &[OnboardAddedRepo],
    default_repo: &str,
) -> Vec<ConfigUpdateItem> {
    let mut updates = Vec::new();
    for r in added_repos {
        if !r.registered {
            let desc = if r.description.trim().is_empty() {
                Value::Null
            } else {
                Value::String(r.description.clone())
            };
            updates.push(ConfigUpdateItem {
                scope: format!("repo.{}", r.name),
                create: true,
                value: json!({
                    "path": r.path,
                    "github": r.github,
                    "description": desc,
                }),
            });
        }
    }

    let source_str = source.map(OnboardSource::as_api_str).unwrap_or("none");
    let repos_val: Vec<Value> = added_repos
        .iter()
        .map(|r| {
            let mut m = Map::new();
            m.insert("repo".to_string(), Value::String(r.name.clone()));
            m.insert("role".to_string(), Value::String(r.role.clone()));
            if r.name == default_repo {
                m.insert("default".to_string(), Value::Bool(true));
            }
            Value::Object(m)
        })
        .collect();

    let mut proj = Map::new();
    proj.insert("name".to_string(), Value::String(name.trim().to_string()));
    proj.insert("source".to_string(), Value::String(source_str.to_string()));
    proj.insert(
        "asana_gid".to_string(),
        if source == Some(OnboardSource::Asana) {
            Value::String(asana_gid.to_string())
        } else {
            Value::Null
        },
    );
    if source == Some(OnboardSource::Notion)
        && let Ok(notion_val) = serde_json::to_value(notion)
    {
        proj.insert("notion".to_string(), notion_val);
    }
    proj.insert("repos".to_string(), Value::Array(repos_val));

    updates.push(ConfigUpdateItem {
        scope: format!("project.{pid}"),
        create: true,
        value: Value::Object(proj),
    });
    updates
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_onboard_config_updates_creates_new_repos_and_links_registered() {
        let repos = vec![
            OnboardAddedRepo {
                name: "web".to_string(),
                github: "acme/web".to_string(),
                description: "Frontend".to_string(),
                path: "/repos/web".to_string(),
                role: "fe".to_string(),
                registered: false,
            },
            OnboardAddedRepo {
                name: "shared-api".to_string(),
                github: "acme/shared-api".to_string(),
                description: String::new(),
                path: String::new(),
                role: "be".to_string(),
                registered: true,
            },
        ];

        let updates = build_onboard_config_updates(
            "demo",
            " Demo App ",
            Some(OnboardSource::Asana),
            "123456",
            &NotionFilters::empty(),
            &repos,
            "web",
        );

        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0].scope, "repo.web");
        assert!(updates[0].create);
        assert_eq!(updates[0].value["path"], "/repos/web");
        assert_eq!(updates[0].value["github"], "acme/web");
        assert_eq!(updates[0].value["description"], "Frontend");

        assert_eq!(updates[1].scope, "project.demo");
        assert!(updates[1].create);
        assert_eq!(updates[1].value["name"], "Demo App");
        assert_eq!(updates[1].value["source"], "asana");
        assert_eq!(updates[1].value["asana_gid"], "123456");
        assert!(updates[1].value.get("notion").is_none());
        let proj_repos = updates[1].value["repos"].as_array().unwrap();
        assert_eq!(proj_repos.len(), 2);
        assert_eq!(proj_repos[0]["repo"], "web");
        assert_eq!(proj_repos[0]["role"], "fe");
        assert_eq!(proj_repos[0]["default"], true);
        assert_eq!(proj_repos[1]["repo"], "shared-api");
        assert!(proj_repos[1].get("default").is_none());
    }

    #[test]
    fn build_onboard_config_updates_includes_notion_and_nulls_asana_gid() {
        let mut nf = NotionFilters::empty();
        nf.connection_id = "conn-1".to_string();
        nf.data_source_id = "ds-1".to_string();
        nf.assignee = Some("all".to_string());
        let repos = vec![OnboardAddedRepo {
            name: "app".to_string(),
            github: "acme/app".to_string(),
            description: "  ".to_string(),
            path: "/repos/app".to_string(),
            role: "app".to_string(),
            registered: false,
        }];

        let updates = build_onboard_config_updates(
            "notion-proj",
            "Notion Proj",
            Some(OnboardSource::Notion),
            "ignored-gid",
            &nf,
            &repos,
            "app",
        );

        assert_eq!(updates.len(), 2);
        assert!(updates[0].value["description"].is_null());
        assert_eq!(updates[1].value["source"], "notion");
        assert!(updates[1].value["asana_gid"].is_null());
        assert_eq!(updates[1].value["notion"]["connection_id"], "conn-1");
        assert_eq!(updates[1].value["notion"]["data_source_id"], "ds-1");
    }

    #[test]
    fn notion_preview_slot_begin_and_apply_accepts_matching_response() {
        let mut slot = NotionPreviewSlot {
            preview: Some(NotionPreview {
                count: 99,
                tickets: Vec::new(),
            }),
            ..NotionPreviewSlot::default()
        };

        let token = slot.begin();
        assert!(slot.is_busy());
        assert!(slot.preview.is_none());

        let preview = NotionPreview {
            count: 2,
            tickets: Vec::new(),
        };
        let outcome = slot.apply(token, Ok(preview.clone()));
        assert_eq!(outcome, Some(Ok(())));
        assert!(!slot.is_busy());
        assert_eq!(slot.preview, Some(preview));
    }

    #[test]
    fn notion_preview_slot_ignores_stale_or_invalidated_responses() {
        let mut slot = NotionPreviewSlot::default();

        let token1 = slot.begin();
        assert!(slot.is_busy());
        let token2 = slot.begin();
        assert_ne!(token1, token2);
        assert!(slot.is_busy());

        // Stale response for token1 must be discarded while token2 remains busy.
        let stale = slot.apply(
            token1,
            Ok(NotionPreview {
                count: 1,
                tickets: Vec::new(),
            }),
        );
        assert!(stale.is_none());
        assert!(slot.is_busy());
        assert!(slot.preview.is_none());

        // Invalidating after begin must also discard token2 responses (both Ok and Err).
        slot.invalidate();
        assert!(!slot.is_busy());
        assert!(slot.apply(token2, Err("boom".to_string())).is_none());
        assert!(slot.preview.is_none());

        // A fresh request applies error and clears busy.
        let token3 = slot.begin();
        let err_outcome = slot.apply(token3, Err("network error".to_string()));
        assert_eq!(err_outcome, Some(Err("network error".to_string())));
        assert!(!slot.is_busy());
        assert!(slot.preview.is_none());
    }

    #[test]
    fn build_created_repo_selection_switches_to_existing_clone_mode() {
        let created = tp_core::OnboardCreateRepoResponse {
            github: "acme/new-app".to_string(),
            path: "/repos/new-app".to_string(),
            clone: OnboardCloneJob {
                id: 42,
                github: "acme/new-app".to_string(),
                path: "/repos/new-app".to_string(),
                status: OnboardCloneStatus::Running,
                error: None,
            },
        };

        let sel = build_created_repo_selection(created.clone(), "new-app", "My new app", "fe", true);
        assert_eq!(sel.repo_picker_mode, RepoPickerMode::Existing);
        assert_eq!(sel.checkout_mode, CheckoutMode::Clone);
        assert_eq!(sel.selected_gh.full_name, "acme/new-app");
        assert_eq!(sel.selected_gh.description.as_deref(), Some("My new app"));
        assert_eq!(sel.repo_name, "new-app");
        assert_eq!(sel.repo_desc, "My new app");
        assert_eq!(sel.pending_role, "fe");
        assert!(sel.pending_default);
        assert_eq!(sel.repo_path, "/repos/new-app");
        assert_eq!(sel.clone_job, created.clone);
    }

    #[test]
    fn reconcile_draft_repos_reclassifies_registered_repos_after_config_loads() {
        use std::collections::HashMap;
        use tp_core::{ProjectDraftRepo, RepoConf};

        let draft = ProjectDraft {
            name: Some("Demo".to_string()),
            repos: vec![
                ProjectDraftRepo {
                    github: Some("ACME/existing-api".to_string()),
                    role: Some("be".to_string()),
                    default: Some(true),
                    ..ProjectDraftRepo::default()
                },
                ProjectDraftRepo {
                    repo: Some("shared-lib".to_string()),
                    role: Some("lib".to_string()),
                    ..ProjectDraftRepo::default()
                },
                ProjectDraftRepo {
                    github: Some("acme/new-web".to_string()),
                    role: Some("fe".to_string()),
                    ..ProjectDraftRepo::default()
                },
                ProjectDraftRepo {
                    create_repo: Some(OnboardCreateRepoSpec {
                        name: "fresh-svc".to_string(),
                        ..OnboardCreateRepoSpec::default()
                    }),
                    ..ProjectDraftRepo::default()
                },
            ],
            ..ProjectDraft::default()
        };

        let mut added = Vec::new();
        let mut default_repo = String::new();
        let mut suggested = Vec::new();
        let mut suggested_create = Vec::new();

        // Initial pass before config is loaded: existing-api is tentatively suggested,
        // shared-lib (key only) cannot match yet, fresh-svc is queued as create suggestion.
        classify_draft_repos(
            &draft,
            None,
            &mut added,
            &mut default_repo,
            &mut suggested,
            Some(&mut suggested_create),
        );
        assert!(added.is_empty());
        assert_eq!(suggested.len(), 2);
        assert_eq!(suggested_create.len(), 1);

        // User had manually added an unregistered repo before reconcile (should be preserved).
        added.push(OnboardAddedRepo {
            name: "manual".to_string(),
            github: "acme/manual".to_string(),
            description: String::new(),
            path: "/repos/manual".to_string(),
            role: "app".to_string(),
            registered: false,
        });

        let mut configured = HashMap::new();
        configured.insert(
            "api".to_string(),
            RepoConf {
                github: Some("acme/existing-api".to_string()),
                path: Some("/repos/api".to_string()),
                description: Some("API service".to_string()),
                ..RepoConf::default()
            },
        );
        configured.insert(
            "shared-lib".to_string(),
            RepoConf {
                github: Some("acme/shared-lib".to_string()),
                path: Some("/repos/shared-lib".to_string()),
                ..RepoConf::default()
            },
        );

        reconcile_draft_repos(&draft, &configured, &mut added, &mut default_repo, &mut suggested);

        assert_eq!(added.len(), 3);
        assert_eq!(added[0].name, "manual");
        assert!(!added[0].registered);
        assert_eq!(added[1].name, "api");
        assert!(added[1].registered);
        assert_eq!(added[1].role, "be");
        assert_eq!(added[2].name, "shared-lib");
        assert!(added[2].registered);
        assert_eq!(added[2].path, "/repos/shared-lib");
        assert_eq!(default_repo, "api");

        // Only the unregistered GitHub repo stays in suggested_repos.
        assert_eq!(suggested.len(), 1);
        assert_eq!(suggested[0].github, "acme/new-web");
        // create_repo suggestions are not duplicated by reconcile.
        assert_eq!(suggested_create.len(), 1);
    }

    #[test]
    fn preview_clone_target_path_normalizes_root_and_empty_name() {
        assert_eq!(
            preview_clone_target_path("/tmp/repos/", "my-app"),
            "/tmp/repos/my-app"
        );
        assert_eq!(
            preview_clone_target_path("~/tp-work/repos", ""),
            "~/tp-work/repos/<레포 이름>"
        );
        assert_eq!(
            preview_clone_target_path("  ", "demo"),
            "~/tp-work/repos/demo"
        );
    }

    #[test]
    fn resolve_clone_preview_badge_never_falsely_claims_new_clone_when_unchecked_or_failed() {
        assert_eq!(
            resolve_clone_preview_badge(false, "/r/a", false, false, "", None, None),
            None
        );
        assert_eq!(
            resolve_clone_preview_badge(false, "/r/a", true, false, "/r/a", None, None),
            None
        );
        assert_eq!(
            resolve_clone_preview_badge(false, "/r/a", true, false, "/r/a", Some(true), None),
            Some(("기존 폴더 재사용", PillTone::Info))
        );
        assert_eq!(
            resolve_clone_preview_badge(false, "/r/a", true, false, "/r/a", Some(false), None),
            Some(("신규 클론", PillTone::Success))
        );
        assert_eq!(
            resolve_clone_preview_badge(true, "/r/a", true, false, "/r/a", Some(true), None),
            Some(("기존 폴더 있음", PillTone::Warning))
        );
        // Active/completed job status overrides stale preview check.
        assert_eq!(
            resolve_clone_preview_badge(
                false,
                "/r/a",
                false,
                false,
                "/r/a",
                Some(true),
                Some(&OnboardCloneStatus::Done),
            ),
            Some(("신규 클론", PillTone::Success))
        );
        assert_eq!(
            resolve_clone_preview_badge(
                false,
                "/r/a",
                false,
                false,
                "/r/a",
                Some(true),
                Some(&OnboardCloneStatus::Error),
            ),
            None
        );
    }
}
