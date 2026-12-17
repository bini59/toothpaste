use crate::shell::{DesktopShell, ProjectTab, SettingsCallback, ShellAsyncEvent};
use crate::theme::TpTheme;
use crate::ui::{PillTone, pill_badge, text_secondary_size};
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
    OnboardGithubRepo, OnboardGithubReposResponse, OnboardPathCheck,
    default_repo_name_from_github, format_config_value, slugify_project_id,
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
}

#[derive(Default)]
pub struct NotionPreviewSlot {
    pub preview: Option<NotionPreview>,
    pub busy: bool,
    pub seq: u64,
}

impl NotionPreviewSlot {
    pub fn invalidate(&mut self) {
        self.seq = self.seq.wrapping_add(1);
        self.preview = None;
        self.busy = false;
    }

    pub fn begin(&mut self) -> u64 {
        self.invalidate();
        self.busy = true;
        self.seq
    }

    pub fn apply(
        &mut self,
        seq: u64,
        res: Result<NotionPreview, String>,
    ) -> Option<Result<(), String>> {
        if self.seq != seq {
            return None;
        }
        self.busy = false;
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

    // Step 0: Name & ID
    pub name: String,
    pub custom_id: String,
    pub custom_id_edited: bool,

    // Step 1: Source
    pub source: Option<OnboardSource>,

    // Step 2: Source config (Asana / Notion)
    pub asana_response: Option<OnboardAsanaProjectsResponse>,
    pub asana_loading: bool,
    pub asana_req_seq: u64,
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
    pub github_repos_loading: bool,
    pub github_req_seq: u64,
    pub repo_search: String,
    pub selected_gh: Option<OnboardGithubRepo>,
    pub repo_name: String,
    pub repo_desc: String,
    pub checkout_mode: CheckoutMode,
    pub repo_path: String,
    pub path_check: Option<OnboardPathCheck>,
    pub checked_path: String,
    pub clone_job: Option<OnboardCloneJob>,
    pub clone_poll_abort: Option<AbortHandle>,
    pub repo_busy: bool,
    pub repo_req_seq: u64,
    pub repo_error: Option<String>,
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
    }
}

impl OnboardModalState {
    pub fn abort_clone_polling(&mut self) {
        if let Some(handle) = self.clone_poll_abort.take() {
            handle.abort();
        }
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
        self.repo_req_seq = self.repo_req_seq.wrapping_add(1);
        self.repo_busy = false;
    }

    pub fn reset_repo_check(&mut self) {
        self.path_check = None;
        self.checked_path.clear();
        self.repo_error = None;
    }

    pub fn clear_selected_repo(&mut self, window: &mut Window, cx: &mut Context<DesktopShell>) {
        self.abort_clone_polling();
        self.invalidate_repo_requests();
        self.selected_gh = None;
        self.repo_name.clear();
        self.repo_desc.clear();
        self.repo_path.clear();
        self.clone_job = None;
        self.repo_search.clear();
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
                {
                    m.repo_desc = entity.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &repo_path,
            |this, entity, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change)
                    && let Some(m) = this.onboard_modal.as_mut()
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

        self.onboard_modal = Some(OnboardModalState {
            instance_id,
            step: 0,
            name: String::new(),
            custom_id: String::new(),
            custom_id_edited: false,
            source: None,
            asana_response: None,
            asana_loading: false,
            asana_req_seq: 0,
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
            github_repos_loading: false,
            github_req_seq: 0,
            repo_search: String::new(),
            selected_gh: None,
            repo_name: String::new(),
            repo_desc: String::new(),
            checkout_mode: CheckoutMode::Clone,
            repo_path: String::new(),
            path_check: None,
            checked_path: String::new(),
            clone_job: None,
            clone_poll_abort: None,
            repo_busy: false,
            repo_req_seq: 0,
            repo_error: None,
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
            },
            _subscriptions: subscriptions,
        });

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
        cx.notify();
    }

    pub(crate) fn close_onboard_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut modal) = self.onboard_modal.take() {
            modal.abort_clone_polling();
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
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
        m.asana_req_seq = m.asana_req_seq.wrapping_add(1);
        let req_seq = m.asana_req_seq;
        m.asana_loading = true;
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
                        .filter(|m| m.instance_id == instance_id && m.asana_req_seq == req_seq)
                    else {
                        return;
                    };
                    m.asana_loading = false;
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
        m.github_req_seq = m.github_req_seq.wrapping_add(1);
        let req_seq = m.github_req_seq;
        m.github_repos_loading = true;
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
                        .filter(|m| m.instance_id == instance_id && m.github_req_seq == req_seq)
                    else {
                        return;
                    };
                    m.github_repos_loading = false;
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
        m.repo_req_seq = m.repo_req_seq.wrapping_add(1);
        let req_seq = m.repo_req_seq;
        m.repo_busy = true;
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
                    let Some(m) = this.onboard_modal.as_mut().filter(|m| {
                        m.instance_id == instance_id && m.repo_req_seq == req_seq
                    }) else {
                        return;
                    };
                    m.repo_busy = false;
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
        m.reset_repo_check();
        m.repo_req_seq = m.repo_req_seq.wrapping_add(1);
        let req_seq = m.repo_req_seq;
        m.repo_busy = true;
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
                        let Some(m) = this.onboard_modal.as_mut().filter(|m| {
                            m.instance_id == instance_id && m.repo_req_seq == req_seq
                        }) else {
                            return;
                        };
                        m.repo_busy = false;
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
                                    this.open_project(pid, ProjectTab::Chat, None, cx);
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

    let footer = h_flex()
        .flex_shrink_0()
        .justify_between()
        .items_center()
        .gap_3()
        .border_t_1()
        .border_color(palette.border)
        .bg(palette.grey.s50)
        .px_6()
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
                        .label("취소")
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
                .child(
                    v_flex()
                        .flex_shrink_0()
                        .gap_3()
                        .border_b_1()
                        .border_color(palette.border)
                        .px_6()
                        .py_4()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_start()
                                .gap_3()
                                .child(
                                    v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_bold()
                                                .text_color(palette.text_main)
                                                .child("새 프로젝트"),
                                        )
                                        .child(
                                            div()
                                                .text_size(text_secondary_size())
                                                .text_color(palette.text_muted)
                                                .child("한 단계씩 정해요. 이전으로 돌아가도 입력은 그대로예요. 검사, 배포 규칙, 에이전트는 등록한 뒤 설정 탭에서 바꿔요."),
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
                                .px_6()
                                .py_5()
                                .child(step_content),
                        ),
                )
                .child(footer),
        )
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
            .p_4()
            .text_sm()
            .text_color(palette.text_main)
            .child("다음 단계에서 고르는 레포마다 `tp` 라벨이 붙은 열린 이슈가 티켓으로 들어와요. 라벨을 떼거나 이슈를 닫으면 보드에서 빠지고, 배포가 끝나면 이슈에 댓글을 남기고 닫아요. 레포에 tp 라벨이 있는지 GitHub에서 확인해 주세요.")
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
                        .loading(state.asana_loading)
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
            div()
                .text_size(text_secondary_size())
                .text_color(palette.text_muted)
                .child(format!(
                    "해당 프로젝트에서 담당자·태그·상태 조건을 모두 만족하는 페이지를 가져와요. 태그 열에 `{work_tag}`가 있고 작업 레포가 정해진 티켓이 자동 시작 대상이에요."
                )),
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
                    .loading(state.notion_preview.busy)
                    .disabled(validation.is_some() || state.notion_preview.busy)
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

    // 3. GitHub Repo Picker card
    let mut picker = v_flex()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(palette.border)
        .p_3()
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(div().flex_1().child(Input::new(&state.inputs.repo_search)))
                .child(
                    Button::new("onboard-gh-refresh")
                        .secondary()
                        .icon(IconName::RefreshCw)
                        .loading(state.github_repos_loading)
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
                        .when(!cloning && !state.repo_busy, |el| {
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
                                    m.repo_path.clear();
                                    m.clone_job = None;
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
                                    .disabled(cloning || state.repo_busy),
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
                    .child(field_label(
                        "로컬 체크아웃 — 자동 클론은 설정의 클론 위치/<레포 이름>에 받아요. 폴더가 이미 있으면 덮어쓰지 않고 그 폴더를 확인해요.",
                        palette,
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child({
                                let active = state.checkout_mode == CheckoutMode::Clone;
                                let btn = Button::new("onboard-mode-clone")
                                    .disabled(cloning || state.repo_busy)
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
                                        m.reset_repo_check();
                                        m.inputs
                                            .repo_path
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    cx.notify();
                                }))
                            })
                            .child({
                                let active = state.checkout_mode == CheckoutMode::Path;
                                let btn = Button::new("onboard-mode-path")
                                    .disabled(cloning || state.repo_busy)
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
                                        m.reset_repo_check();
                                        m.inputs
                                            .repo_path
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(if state.checkout_mode == CheckoutMode::Clone {
                        v_flex()
                            .gap_1p5()
                            .child(
                                Button::new("onboard-start-clone")
                                    .primary()
                                    .loading(cloning)
                                    .disabled(state.repo_busy || name_err.is_some() || cloning)
                                    .label(format!("{} 클론", gh.full_name))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.onboard_start_clone(window, cx);
                                    })),
                            )
                            .when_some(state.clone_job.as_ref(), |c, job| {
                                c.child(
                                    div()
                                        .font_family(mono.to_string())
                                        .text_size(text_secondary_size())
                                        .text_color(palette.text_muted)
                                        .child(job.path.clone()),
                                )
                                .when(job.status == OnboardCloneStatus::Exists, |c| {
                                    c.child(
                                        div()
                                            .text_size(text_secondary_size())
                                            .text_color(palette.text_muted)
                                            .child("폴더가 이미 있어서 클론하지 않고 확인했어요."),
                                    )
                                })
                                .when(job.status == OnboardCloneStatus::Error, |c| {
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
                                })
                            })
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
                                    .loading(state.repo_busy)
                                    .disabled(state.repo_busy || path_trimmed.is_empty())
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
                                        role: "app".to_string(),
                                        registered: false,
                                    };
                                    m.add_repo(entry);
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
            busy: false,
            seq: 0,
        };

        let seq = slot.begin();
        assert_eq!(seq, 1);
        assert!(slot.busy);
        assert!(slot.preview.is_none());

        let preview = NotionPreview {
            count: 2,
            tickets: Vec::new(),
        };
        let outcome = slot.apply(seq, Ok(preview.clone()));
        assert_eq!(outcome, Some(Ok(())));
        assert!(!slot.busy);
        assert_eq!(slot.preview, Some(preview));
    }

    #[test]
    fn notion_preview_slot_ignores_stale_or_invalidated_responses() {
        let mut slot = NotionPreviewSlot::default();

        let seq1 = slot.begin();
        assert!(slot.busy);
        let seq2 = slot.begin();
        assert_ne!(seq1, seq2);
        assert!(slot.busy);

        // Stale response for seq1 must be discarded while seq2 remains busy.
        let stale = slot.apply(
            seq1,
            Ok(NotionPreview {
                count: 1,
                tickets: Vec::new(),
            }),
        );
        assert!(stale.is_none());
        assert!(slot.busy);
        assert!(slot.preview.is_none());

        // Invalidating after begin must also discard seq2 responses (both Ok and Err).
        slot.invalidate();
        assert!(!slot.busy);
        assert!(slot.apply(seq2, Err("boom".to_string())).is_none());
        assert!(slot.preview.is_none());

        // A fresh request applies error and clears busy.
        let seq3 = slot.begin();
        let err_outcome = slot.apply(seq3, Err("network error".to_string()));
        assert_eq!(err_outcome, Some(Err("network error".to_string())));
        assert!(!slot.busy);
        assert!(slot.preview.is_none());
    }
}
