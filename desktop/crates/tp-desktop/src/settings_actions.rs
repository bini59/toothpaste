use crate::project_settings_view::ProjectSettingsSection;
use crate::settings_view::GlobalSettingsSection;
use crate::shell::{
    DesktopShell, DirectNavRoute, ProjectTab, SettingsCallback, ShellAsyncEvent,
};
use crate::theme::{ThemePreference, apply_tp_theme_with_custom};
use gpui_kit::{App, ClipboardItem, Context, Window};
use std::time::Duration;
use tp_core::{
    CoreError, McpMutationRequest, NotionFilters, SkillActionRequest, SkillEntry, ThemeEntry,
    UpdateLogEnd, diff_json_object, normalize_theme_id, parse_mode_log_end, parse_update_log_end,
    profile_web_url, serialize_repo_draft, validate_notion_filters,
};

impl DesktopShell {
    pub(crate) fn sync_pending_settings_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(content) = self.global_settings_state.pending_skill_content.take() {
            self.global_settings_state
                .inputs
                .skill_content
                .update(cx, |s, cx| s.set_value(content, window, cx));
        }
        if !self.global_settings_state.inputs_synced
            && self.global_settings_state.config.is_some()
        {
            let draft = self.global_settings_state.draft.clone();
            self.global_settings_state
                .inputs
                .sync_from_global(&draft, window, cx);
            self.global_settings_state.inputs_synced = true;
        }
        if !self.global_settings_state.lan_org_synced
            && let Some(lan) = &self.global_settings_state.lan_status
        {
            let org = lan.org.clone();
            self.global_settings_state
                .inputs
                .lan_org
                .update(cx, |s, cx| s.set_value(org, window, cx));
            self.global_settings_state.lan_org_synced = true;
        }
        if !self.project_settings_state.project_synced
            && !self.project_settings_state.project_id.is_empty()
            && let Some(cfg) = &self.global_settings_state.config
        {
            let orig = cfg
                .config
                .project
                .get(&self.project_settings_state.project_id)
                .cloned()
                .unwrap_or_default();
            self.project_settings_state.project_draft = orig.clone();
            self.project_settings_state
                .inputs
                .sync_from_project(&orig, window, cx);
            self.project_settings_state.project_synced = true;
        }
        if !self.project_settings_state.repo_synced
            && !self.project_settings_state.selected_repo.is_empty()
            && let Some(cfg) = &self.global_settings_state.config
        {
            let orig = cfg
                .config
                .repo
                .get(&self.project_settings_state.selected_repo)
                .cloned()
                .unwrap_or_default();
            self.project_settings_state.repo_draft = orig.clone();
            self.project_settings_state.prefer_local_checks = false;
            self.project_settings_state
                .inputs
                .sync_from_repo(&orig, window, cx);
            self.project_settings_state.repo_synced = true;
        }
    }

    pub(crate) fn active_custom_theme(&self) -> Option<&ThemeEntry> {
        let id = self.selected_theme_id.as_deref()?;
        if id == "light" || id == "dark" || id == "auto" {
            return None;
        }
        self.global_settings_state.themes.as_ref()?.find_usable(id)
    }

    pub(crate) fn reapply_active_theme(&self, window: Option<&mut Window>, cx: &mut App) {
        apply_tp_theme_with_custom(
            self.theme_preference,
            self.active_custom_theme(),
            self.ui_scale_percent,
            window,
            cx,
        );
    }

    pub(crate) fn set_theme_preference(
        &mut self,
        pref: ThemePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme_preference = pref;
        self.selected_theme_id = pref.as_theme_id().map(str::to_string);
        let _ = self.store.set_theme_id(self.selected_theme_id.as_deref());
        self.reapply_active_theme(Some(window), cx);
        self.sync_app_menus(cx);
        cx.notify();
    }

    pub(crate) fn set_custom_theme(
        &mut self,
        theme_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let normalized = normalize_theme_id(Some(theme_id));
        self.selected_theme_id = normalized.clone();
        self.theme_preference = ThemePreference::from_theme_id(normalized.as_deref());
        let _ = self.store.set_theme_id(self.selected_theme_id.as_deref());
        self.reapply_active_theme(Some(window), cx);
        self.sync_app_menus(cx);
        cx.notify();
    }

    pub(crate) fn load_server_themes(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.themes_loading = true;
        self.global_settings_state.themes_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.get_themes().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(
                move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    this.global_settings_state.themes_loading = false;
                    match res {
                        Ok(list) => {
                            this.global_settings_state.themes = Some(list);
                            this.global_settings_state.themes_error = None;
                            this.reapply_active_theme(None, cx);
                        }
                        Err(e) => {
                            this.global_settings_state.themes_error = Some(e.to_string());
                        }
                    }
                    cx.notify();
                },
            ))));
        });
        cx.notify();
    }

    // ------------------------------------------------------------ Navigation loaders

    pub(crate) fn load_start_data(&mut self, cx: &mut Context<Self>) {
        self.load_global_config(cx);
        self.load_asana_status(cx);
        self.load_github_status(cx);
        self.refresh_agent_accounts(false, cx);
    }

    pub(crate) fn select_global_settings_section(
        &mut self,
        sec: GlobalSettingsSection,
        cx: &mut Context<Self>,
    ) {
        self.global_settings_state.section = sec;
        if self.global_settings_state.config.is_none() && !self.global_settings_state.loading {
            self.load_global_config(cx);
        }
        match sec {
            GlobalSettingsSection::Agents => {
                if self.global_settings_state.accounts.is_none() {
                    self.refresh_agent_accounts(false, cx);
                }
                if self.global_settings_state.agent_models.is_none() {
                    self.load_agent_models(false, cx);
                }
            }
            GlobalSettingsSection::Skills => {
                let agent = self.global_settings_state.skills_agent.clone();
                self.load_skills(&agent, None, cx);
            }
            GlobalSettingsSection::Mcp => {
                self.load_mcp_servers(cx);
            }
            GlobalSettingsSection::Git => {
                if self.global_settings_state.github.is_none() {
                    self.load_github_status(cx);
                }
            }
            GlobalSettingsSection::Asana => {
                if self.global_settings_state.asana.is_none() {
                    self.load_asana_status(cx);
                }
            }
            GlobalSettingsSection::Notion => {
                if self.global_settings_state.notion_accounts.is_none() {
                    self.load_notion_accounts(cx);
                }
            }
            GlobalSettingsSection::Theme => {
                if self.global_settings_state.themes.is_none()
                    && !self.global_settings_state.themes_loading
                {
                    self.load_server_themes(cx);
                }
            }
            GlobalSettingsSection::Advanced => {
                if self.global_settings_state.server_update.is_none() {
                    self.load_server_update(cx);
                }
                if self.global_settings_state.lan_status.is_none() {
                    self.load_lan_and_tunnel(cx);
                }
                if self.global_settings_state.mode_info.is_none() {
                    self.load_mode_info(cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn prepare_project_settings(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let changed_proj = self.project_settings_state.project_id != project_id;
        if changed_proj {
            self.project_settings_state.project_id = project_id.to_string();
            self.project_settings_state.project_synced = false;
            self.project_settings_state.repo_synced = false;
            self.project_settings_state.prefer_local_checks = false;
            self.project_settings_state.save_flow.reset();
            self.project_settings_state.confirm_delete = false;
            self.project_settings_state.delete_error = None;
            self.project_settings_state.notion_preview = None;
            self.project_settings_state.agent_preview.reset();
            if let Some(proj) = self.chat_state.projects.iter().find(|p| p.id == project_id) {
                self.project_settings_state.selected_repo = proj
                    .repos
                    .first()
                    .map(|r| r.name.clone())
                    .unwrap_or_default();
                if proj.unsorted {
                    self.project_settings_state.section = ProjectSettingsSection::RepoBasics;
                } else {
                    self.project_settings_state.section = ProjectSettingsSection::General;
                }
            }
        }
        if self.global_settings_state.config.is_none() && !self.global_settings_state.loading {
            self.load_global_config(cx);
        }
        if self.global_settings_state.agent_models.is_none() {
            self.load_agent_models(false, cx);
        }
        let repo = self.project_settings_state.selected_repo.clone();
        if !repo.is_empty() {
            self.load_repo_info(&repo, cx);
        }
    }

    pub(crate) fn select_project_settings_section(
        &mut self,
        sec: ProjectSettingsSection,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.project_settings_state.section = sec;
        self.project_settings_state.save_flow.reset();
        match sec {
            ProjectSettingsSection::Source => {
                if self.global_settings_state.notion_accounts.is_none() {
                    self.load_notion_accounts(cx);
                }
                if let Some(nf) = self.project_settings_state.project_draft.notion.clone()
                    && !nf.connection_id.is_empty()
                {
                    self.load_notion_sources_and_people(&nf.connection_id, cx);
                    if !nf.data_source_id.is_empty() {
                        self.load_notion_properties(&nf.connection_id, &nf.data_source_id, cx);
                    }
                }
            }
            ProjectSettingsSection::RepoSkills => {
                let agent = self.global_settings_state.skills_agent.clone();
                let repo = self.project_settings_state.selected_repo.clone();
                if !repo.is_empty() {
                    self.load_skills(&agent, Some(&repo), cx);
                }
            }
            ProjectSettingsSection::RepoBasics
            | ProjectSettingsSection::RepoChecks
            | ProjectSettingsSection::RepoReview => {
                let repo = self.project_settings_state.selected_repo.clone();
                if !repo.is_empty() {
                    self.load_repo_info(&repo, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn select_project_settings_repo(
        &mut self,
        repo: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project_settings_state.selected_repo != repo {
            self.project_settings_state.selected_repo = repo.to_string();
            self.project_settings_state.repo_synced = false;
            self.project_settings_state.prefer_local_checks = false;
            self.project_settings_state.repo_info = None;
            self.project_settings_state.save_flow.reset();
            self.project_settings_state.agent_preview.reset();
            self.project_settings_state
                .inputs
                .repo_dep_filter
                .update(cx, |s, cx| s.set_value("", _window, cx));
            if !self.project_settings_state.section.is_repo_section() {
                self.project_settings_state.section = ProjectSettingsSection::RepoBasics;
            }
            self.load_repo_info(repo, cx);
        }
        cx.notify();
    }

    // ------------------------------------------------------------ Config Load & Save

    pub(crate) fn load_global_config(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.loading = true;
        self.global_settings_state.error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_config_state().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.loading = false;
                match res {
                    Ok(cfg) => {
                        this.global_settings_state.draft = cfg.config.global.clone();
                        this.global_settings_state.config = Some(cfg);
                        this.global_settings_state.inputs_synced = false;
                        this.project_settings_state.project_synced = false;
                        this.project_settings_state.repo_synced = false;
                        this.global_settings_state.error = None;
                        this.reconcile_onboard_modal_draft();
                        this.onboard_schedule_clone_preview();
                    }
                    Err(e) => {
                        this.global_settings_state.error = Some(e.to_string());
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn reset_global_settings_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(cfg) = &self.global_settings_state.config {
            self.global_settings_state.draft = cfg.config.global.clone();
            let draft = self.global_settings_state.draft.clone();
            self.global_settings_state
                .inputs
                .sync_from_global(&draft, window, cx);
            self.global_settings_state.inputs_synced = true;
        }
        self.global_settings_state
            .inputs
            .hide_project_filter
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.global_settings_state.save_flow.reset();
        cx.notify();
    }

    pub(crate) fn cancel_global_settings_confirm(&mut self, cx: &mut Context<Self>) {
        self.global_settings_state.save_flow.cancel_confirm();
        cx.notify();
    }

    pub(crate) fn validate_global_settings(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(cfg) = &self.global_settings_state.config else {
            return;
        };
        let num_errs = self.global_settings_state.inputs.validate_numeric_inputs(cx);
        if !num_errs.is_empty() {
            self.global_settings_state.save_flow.fail_validation(num_errs);
            cx.notify();
            return;
        }
        let draft = self.global_settings_state.effective_draft(cx);
        let pool_errs = draft.validate_agent_pools(&cfg.agents);
        if !pool_errs.is_empty() {
            self.global_settings_state
                .save_flow
                .fail_validation(pool_errs);
            cx.notify();
            return;
        }
        let d_val = serde_json::to_value(&draft).unwrap_or_default();
        let o_val = serde_json::to_value(&cfg.config.global).unwrap_or_default();
        let diff = diff_json_object(&d_val, &o_val);

        let token = self.global_settings_state.save_flow.begin_dry_run();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.post_config_scoped("global", diff.clone(), true).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !this.global_settings_state.save_flow.is_current(token)
                {
                    return;
                }
                match res {
                    Ok(resp) => {
                        this.global_settings_state
                            .save_flow
                            .finish_dry_run("global", diff, resp.changes);
                    }
                    Err(CoreError::ConfigValidation { errors, .. }) => {
                        this.global_settings_state.save_flow.fail_validation(errors);
                    }
                    Err(e) => {
                        this.global_settings_state
                            .save_flow
                            .fail_validation(vec![e.to_string()]);
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn confirm_save_global_settings(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(cfg) = &self.global_settings_state.config else {
            return;
        };
        let num_errs = self.global_settings_state.inputs.validate_numeric_inputs(cx);
        if !num_errs.is_empty() {
            self.global_settings_state.save_flow.fail_validation(num_errs);
            cx.notify();
            return;
        }
        let draft = self.global_settings_state.effective_draft(cx);
        let d_val = serde_json::to_value(&draft).unwrap_or_default();
        let o_val = serde_json::to_value(&cfg.config.global).unwrap_or_default();
        let diff = diff_json_object(&d_val, &o_val);

        let (token, scope, payload) = match self
            .global_settings_state
            .save_flow
            .begin_commit("global", &diff)
        {
            Ok(v) => v,
            Err(msg) => {
                self.global_settings_state
                    .save_flow
                    .fail_validation(vec![msg.to_string()]);
                cx.notify();
                return;
            }
        };

        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.post_config_scoped(&scope, payload, false).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !this.global_settings_state.save_flow.is_current(token)
                {
                    return;
                }
                match res {
                    Ok(resp) => {
                        this.global_settings_state.save_flow.finish_commit_ok(format!(
                            "{}개 항목을 저장했어요 · 이력과 백업에 남았고, 다음 tick부터 적용돼요.",
                            resp.changes.len()
                        ));
                        this.load_global_config(cx);
                        this.refresh_board_state(cx);
                    }
                    Err(CoreError::ConfigValidation { errors, .. }) => {
                        this.global_settings_state
                            .save_flow
                            .finish_commit_err(errors);
                    }
                    Err(e) => {
                        this.global_settings_state
                            .save_flow
                            .finish_commit_err(vec![e.to_string()]);
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn export_global_config_to_clipboard(&mut self, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.export_config().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match res {
                    Ok(val) => {
                        let pretty =
                            serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                        cx.write_to_clipboard(ClipboardItem::new_string(pretty));
                        this.global_settings_state.export_notice =
                            Some("전체 설정 JSON을 클립보드에 복사했어요.".to_string());
                    }
                    Err(e) => {
                        this.global_settings_state.export_notice =
                            Some(format!("내보내기 실패: {e}"));
                    }
                }
                cx.notify();
            }))));
        });
    }

    // ------------------------------------------------------------ Project & Repo Save

    pub(crate) fn reset_project_or_repo_draft(
        &mut self,
        is_repo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(cfg) = &self.global_settings_state.config {
            if is_repo {
                let orig = cfg
                    .config
                    .repo
                    .get(&self.project_settings_state.selected_repo)
                    .cloned()
                    .unwrap_or_default();
                self.project_settings_state.repo_draft = orig.clone();
                self.project_settings_state.prefer_local_checks = false;
                self.project_settings_state
                    .inputs
                    .sync_from_repo(&orig, window, cx);
                self.project_settings_state.repo_synced = true;
            } else {
                let orig = cfg
                    .config
                    .project
                    .get(&self.project_settings_state.project_id)
                    .cloned()
                    .unwrap_or_default();
                self.project_settings_state.project_draft = orig.clone();
                self.project_settings_state
                    .inputs
                    .sync_from_project(&orig, window, cx);
                self.project_settings_state.project_synced = true;
            }
        }
        if is_repo {
            self.project_settings_state
                .inputs
                .repo_dep_filter
                .update(cx, |s, cx| s.set_value("", window, cx));
        } else {
            self.project_settings_state
                .inputs
                .project_repo_filter
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.project_settings_state.save_flow.reset();
        cx.notify();
    }

    pub(crate) fn cancel_project_or_repo_confirm(&mut self, cx: &mut Context<Self>) {
        self.project_settings_state.save_flow.cancel_confirm();
        cx.notify();
    }

    pub(crate) fn validate_project_settings(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let pid = self.project_settings_state.project_id.clone();
        let draft = self.project_settings_state.effective_project_draft(cx);
        if draft.source == "notion"
            && let Some(err) = validate_notion_filters(
                draft.notion.as_ref().unwrap_or(&NotionFilters::empty()),
            )
        {
            self.project_settings_state
                .save_flow
                .fail_validation(vec![err.to_string()]);
            cx.notify();
            return;
        }
        let scope = format!("project.{pid}");
        let val = serde_json::to_value(&draft).unwrap_or_default();
        let token = self.project_settings_state.save_flow.begin_dry_run();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.post_config_scoped(&scope, val.clone(), true).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !this.project_settings_state.save_flow.is_current(token)
                {
                    return;
                }
                match res {
                    Ok(resp) => {
                        this.project_settings_state
                            .save_flow
                            .finish_dry_run(scope, val, resp.changes);
                    }
                    Err(CoreError::ConfigValidation { errors, .. }) => {
                        this.project_settings_state.save_flow.fail_validation(errors);
                    }
                    Err(e) => {
                        this.project_settings_state
                            .save_flow
                            .fail_validation(vec![e.to_string()]);
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn confirm_save_project_settings(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let pid = self.project_settings_state.project_id.clone();
        let draft = self.project_settings_state.effective_project_draft(cx);
        if draft.source == "notion"
            && let Some(err) = validate_notion_filters(
                draft.notion.as_ref().unwrap_or(&NotionFilters::empty()),
            )
        {
            self.project_settings_state
                .save_flow
                .fail_validation(vec![err.to_string()]);
            cx.notify();
            return;
        }
        let expected_scope = format!("project.{pid}");
        let val = serde_json::to_value(&draft).unwrap_or_default();
        let (token, scope, payload) = match self
            .project_settings_state
            .save_flow
            .begin_commit(&expected_scope, &val)
        {
            Ok(v) => v,
            Err(msg) => {
                self.project_settings_state
                    .save_flow
                    .fail_validation(vec![msg.to_string()]);
                cx.notify();
                return;
            }
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.post_config_scoped(&scope, payload, false).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !this.project_settings_state.save_flow.is_current(token)
                {
                    return;
                }
                match res {
                    Ok(resp) => {
                        this.project_settings_state
                            .save_flow
                            .finish_commit_ok(format!(
                                "프로젝트 설정 {}개 항목을 저장했어요 · 이력과 백업에 남았고, 다음 tick부터 적용돼요.",
                                resp.changes.len()
                            ));
                        this.load_global_config(cx);
                        this.refresh_sidebar_projects(cx);
                    }
                    Err(CoreError::ConfigValidation { errors, .. }) => {
                        this.project_settings_state
                            .save_flow
                            .finish_commit_err(errors);
                    }
                    Err(e) => {
                        this.project_settings_state
                            .save_flow
                            .finish_commit_err(vec![e.to_string()]);
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn validate_repo_settings(&mut self, repo: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let repo_name = repo.to_string();
        let scope = format!("repo.{repo_name}");
        let draft = self.project_settings_state.effective_repo_draft(cx);
        let val = serialize_repo_draft(&draft);
        let token = self.project_settings_state.save_flow.begin_dry_run();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.post_config_scoped(&scope, val.clone(), true).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !this.project_settings_state.save_flow.is_current(token)
                {
                    return;
                }
                match res {
                    Ok(resp) => {
                        this.project_settings_state
                            .save_flow
                            .finish_dry_run(scope, val, resp.changes);
                    }
                    Err(CoreError::ConfigValidation { errors, .. }) => {
                        this.project_settings_state.save_flow.fail_validation(errors);
                    }
                    Err(e) => {
                        this.project_settings_state
                            .save_flow
                            .fail_validation(vec![e.to_string()]);
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn confirm_save_repo_settings(&mut self, repo: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let repo_name = repo.to_string();
        let expected_scope = format!("repo.{repo_name}");
        let draft = self.project_settings_state.effective_repo_draft(cx);
        let val = serialize_repo_draft(&draft);
        let (token, scope, payload) = match self
            .project_settings_state
            .save_flow
            .begin_commit(&expected_scope, &val)
        {
            Ok(v) => v,
            Err(msg) => {
                self.project_settings_state
                    .save_flow
                    .fail_validation(vec![msg.to_string()]);
                cx.notify();
                return;
            }
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.post_config_scoped(&scope, payload, false).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || !this.project_settings_state.save_flow.is_current(token)
                {
                    return;
                }
                match res {
                    Ok(resp) => {
                        this.project_settings_state
                            .save_flow
                            .finish_commit_ok(format!(
                                "{repo_name} 레포 설정 {}개 항목을 저장했어요 · 이력과 백업에 남았고, 다음 tick부터 적용돼요.",
                                resp.changes.len()
                            ));
                        this.load_global_config(cx);
                        this.load_repo_info(&repo_name, cx);
                    }
                    Err(CoreError::ConfigValidation { errors, .. }) => {
                        this.project_settings_state
                            .save_flow
                            .finish_commit_err(errors);
                    }
                    Err(e) => {
                        this.project_settings_state
                            .save_flow
                            .finish_commit_err(vec![e.to_string()]);
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn delete_project_config(&mut self, project_id: &str, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let pid = project_id.to_string();
        self.project_settings_state.delete_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .post_config_scoped(&format!("project.{pid}"), serde_json::Value::Null, false)
                .await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match res {
                    Ok(_) => {
                        this.project_settings_state.confirm_delete = false;
                        this.refresh_sidebar_projects(cx);
                        this.load_global_config(cx);
                        this.set_route(DirectNavRoute::Inbox, cx);
                    }
                    Err(CoreError::ConfigValidation { errors, .. }) => {
                        this.project_settings_state.delete_error = Some(errors.join("; "));
                    }
                    Err(e) => {
                        this.project_settings_state.delete_error = Some(e.to_string());
                    }
                }
                cx.notify();
            }))));
        });
    }

    pub(crate) fn load_repo_info(&mut self, repo: &str, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let repo_name = repo.to_string();
        self.project_settings_state.repo_info_loading = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_repo_info(&repo_name).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str())
                    || this.project_settings_state.selected_repo != repo_name
                {
                    return;
                }
                this.project_settings_state.repo_info_loading = false;
                if let Ok(info) = res {
                    this.project_settings_state.repo_info = Some(info);
                }
                cx.notify();
            }))));
        });
    }

    pub(crate) fn start_repo_trial_check(&mut self, repo: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let repo_name = repo.to_string();
        self.project_settings_state.check_run_busy = true;
        self.project_settings_state.check_run_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.start_repo_check_run(&repo_name).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.project_settings_state.check_run_busy = false;
                match res {
                    Ok(_) => this.load_global_config(cx),
                    Err(CoreError::ConfigValidation { errors, .. }) => {
                        this.project_settings_state.check_run_error = Some(errors.join("; "));
                    }
                    Err(e) => {
                        this.project_settings_state.check_run_error = Some(e.to_string());
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    // ------------------------------------------------------------ Agent Accounts & Models

    pub(crate) fn refresh_agent_accounts(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.accounts_loading = true;
        self.global_settings_state.accounts_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_agent_accounts(refresh).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.accounts_loading = false;
                match res {
                    Ok(acc) => this.global_settings_state.accounts = Some(acc),
                    Err(e) => this.global_settings_state.accounts_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        if refresh {
            self.load_agent_models(true, cx);
        }
        cx.notify();
    }

    pub(crate) fn preview_global_agents(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let draft = self.global_settings_state.effective_draft(cx);
        let req = tp_core::AgentPreviewRequest::global(&draft);
        let token = self.global_settings_state.agent_preview.begin();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.preview_agents(&req).await.map_err(|e| match e {
                CoreError::ConfigValidation { errors, .. } if !errors.is_empty() => {
                    errors.join(" · ")
                }
                other => other.to_string(),
            });
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(
                move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    if this.global_settings_state.agent_preview.finish(token, res) {
                        cx.notify();
                    }
                },
            ))));
        });
        cx.notify();
    }

    pub(crate) fn preview_repo_agents(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(global) = self
            .global_settings_state
            .config
            .as_ref()
            .map(|c| c.config.global.clone())
        else {
            return;
        };
        let repo_draft = self.project_settings_state.effective_repo_draft(cx);
        let req = tp_core::AgentPreviewRequest::repo(&global, repo_draft.agent.as_ref());
        let repo_name = self.project_settings_state.selected_repo.clone();
        let token = self.project_settings_state.agent_preview.begin();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.preview_agents(&req).await.map_err(|e| match e {
                CoreError::ConfigValidation { errors, .. } if !errors.is_empty() => {
                    errors.join(" · ")
                }
                other => other.to_string(),
            });
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(
                move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str())
                        || this.project_settings_state.selected_repo != repo_name
                    {
                        return;
                    }
                    if this.project_settings_state.agent_preview.finish(token, res) {
                        cx.notify();
                    }
                },
            ))));
        });
        cx.notify();
    }

    pub(crate) fn load_agent_models(&mut self, refresh: bool, _cx: &mut Context<Self>) {
        if !refresh && self.global_settings_state.agent_models_loading {
            return;
        }
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.agent_models_loading = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_agent_models(refresh).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.agent_models_loading = false;
                if let Ok(m) = res {
                    this.global_settings_state.agent_models = Some(m);
                    cx.notify();
                }
            }))));
        });
    }

    pub(crate) fn start_agent_tool_login(&mut self, tool: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tool_name = tool.to_string();
        self.global_settings_state.login_busy = true;
        self.global_settings_state.login_error = None;
        self.global_settings_state.active_login_tool = Some(tool_name.clone());
        self.global_settings_state.login_secret_kind = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.start_agent_login(&tool_name).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.login_busy = false;
                match res {
                    Ok(ls) => {
                        if ls.state == "done" {
                            this.global_settings_state.active_login_tool = None;
                            this.global_settings_state.login_state = None;
                            this.global_settings_state.login_started_at = None;
                            this.refresh_agent_accounts(true, cx);
                        } else {
                            let should_poll = tool_name == "codex" && ls.state == "pending";
                            this.global_settings_state.login_started_at =
                                ls.code.as_ref().map(|_| std::time::Instant::now());
                            this.global_settings_state.login_state = Some(ls);
                            if should_poll {
                                this.poll_agent_tool_login_loop(&tool_name);
                            }
                        }
                    }
                    Err(e) => {
                        this.global_settings_state.login_error = Some(e.to_string());
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    fn poll_agent_tool_login_loop(&self, tool: &str) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tool_name = tool.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            for _ in 0..180 {
                tokio::time::sleep(Duration::from_secs(3)).await;
                match client.poll_agent_login(&tool_name).await {
                    Ok(r) if r.state == "pending" => {
                        let pid = profile_id.clone();
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(
                            move |this, cx| {
                                if this.active_profile_id.as_deref() == Some(pid.as_str())
                                    && this.global_settings_state.login_state.is_some()
                                {
                                    cx.notify();
                                }
                            },
                        ))));
                        continue;
                    }
                    Ok(r) => {
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(
                            move |this, cx| {
                                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                                    return;
                                }
                                this.global_settings_state.active_login_tool = None;
                                this.global_settings_state.login_state = None;
                                this.global_settings_state.login_started_at = None;
                                if r.state == "done" || r.state == "idle" {
                                    this.refresh_agent_accounts(true, cx);
                                } else {
                                    this.global_settings_state.login_error = Some(
                                        r.error.unwrap_or_else(|| "로그인하지 못했어요.".to_string()),
                                    );
                                }
                                cx.notify();
                            },
                        ))));
                        break;
                    }
                    Err(e) => {
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(
                            move |this, cx| {
                                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                                    return;
                                }
                                this.global_settings_state.active_login_tool = None;
                                this.global_settings_state.login_state = None;
                                this.global_settings_state.login_started_at = None;
                                this.global_settings_state.login_error = Some(e.to_string());
                                cx.notify();
                            },
                        ))));
                        break;
                    }
                }
            }
        });
    }

    pub(crate) fn open_agent_secret_form(
        &mut self,
        tool: &str,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.global_settings_state.active_login_tool = Some(tool.to_string());
        self.global_settings_state.login_state = None;
        self.global_settings_state.login_started_at = None;
        self.global_settings_state.login_secret_kind = Some(kind.to_string());
        self.global_settings_state.login_error = None;
        self.global_settings_state
            .inputs
            .login_secret
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub(crate) fn submit_agent_secret(&mut self, tool: &str, kind: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let val = self
            .global_settings_state
            .inputs
            .login_secret
            .read(cx)
            .value()
            .trim()
            .to_string();
        if val.is_empty() {
            return;
        }
        let tool_name = tool.to_string();
        let kind_str = kind.to_string();
        self.global_settings_state.login_busy = true;
        self.global_settings_state.login_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = match kind_str.as_str() {
                "code" => client.submit_agent_login_code(&tool_name, &val).await,
                "token" => client.save_agent_token(&tool_name, &val).await,
                _ => client.save_agent_apikey(&tool_name, &val).await,
            };
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.login_busy = false;
                match res {
                    Ok(_) => {
                        this.global_settings_state.active_login_tool = None;
                        this.global_settings_state.login_state = None;
                        this.global_settings_state.login_started_at = None;
                        this.global_settings_state.login_secret_kind = None;
                        this.refresh_agent_accounts(true, cx);
                    }
                    Err(e) => {
                        this.global_settings_state.login_error = Some(e.to_string());
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn cancel_agent_tool_login(&mut self, tool: &str, cx: &mut Context<Self>) {
        let Ok((_, client)) = self.active_client() else {
            return;
        };
        let tool_name = tool.to_string();
        self.global_settings_state.active_login_tool = None;
        self.global_settings_state.login_state = None;
        self.global_settings_state.login_started_at = None;
        self.global_settings_state.login_secret_kind = None;
        self.runtime.spawn(async move {
            let _ = client.cancel_agent_login(&tool_name).await;
        });
        cx.notify();
    }

    pub(crate) fn logout_agent_tool(&mut self, tool: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tool_name = tool.to_string();
        self.global_settings_state.login_busy = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.logout_agent(&tool_name).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.login_busy = false;
                match res {
                    Ok(_) => this.refresh_agent_accounts(true, cx),
                    Err(e) => this.global_settings_state.login_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn clear_agent_fallback_cooldown(
        &mut self,
        provider: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.fallback_clear_busy =
            Some(provider.clone().unwrap_or_else(|| "__all__".to_string()));
        self.global_settings_state.fallback_clear_error = None;
        self.global_settings_state.fallback_clear_notice = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .clear_agent_fallback_cooldown(provider.as_deref())
                .await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(
                Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                        return;
                    }
                    this.global_settings_state.fallback_clear_busy = None;
                    match res {
                        Ok(resp) => {
                            if let Some(cfg) = this.global_settings_state.config.as_mut() {
                                cfg.agent_fallback = Some(resp.agent_fallback);
                            }
                            this.global_settings_state.fallback_clear_notice =
                                Some(if resp.cleared.is_empty() {
                                    "해제할 활성 쿨다운이 없어요.".to_string()
                                } else {
                                    let names: Vec<&str> = resp
                                        .cleared
                                        .iter()
                                        .map(|p| {
                                            if p == "agy" {
                                                "Antigravity (agy)"
                                            } else {
                                                p.as_str()
                                            }
                                        })
                                        .collect();
                                    format!("{} 쿨다운을 해제했어요.", names.join(", "))
                                });
                            this.refresh_board_state(cx);
                        }
                        Err(e) => {
                            this.global_settings_state.fallback_clear_error = Some(e.to_string());
                        }
                    }
                    cx.notify();
                }),
            )));
        });
        cx.notify();
    }

    // ------------------------------------------------------------ Skills & MCP

    pub(crate) fn load_skills(&mut self, agent: &str, repo: Option<&str>, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let a = agent.to_string();
        let r = repo.map(ToOwned::to_owned);
        self.global_settings_state.skills_loading = true;
        self.global_settings_state.skills_error = None;
        self.global_settings_state.skills_repo = r.clone();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_skills(&a, r.as_deref()).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.skills_loading = false;
                match res {
                    Ok(inv) => this.global_settings_state.skills_inv = Some(inv),
                    Err(e) => this.global_settings_state.skills_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn open_skill_detail(
        &mut self,
        skill: SkillEntry,
        repo: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let agent = self.global_settings_state.skills_agent.clone();
        let r = repo.map(ToOwned::to_owned);
        self.global_settings_state.skill_selected = Some(skill.clone());
        self.global_settings_state.skill_detail = None;
        self.global_settings_state.skill_installing = false;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .fetch_skill_detail(
                    &agent,
                    r.as_deref(),
                    &skill.location,
                    &skill.name,
                    skill.enabled,
                )
                .await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match res {
                    Ok(detail) => {
                        this.global_settings_state.pending_skill_content =
                            Some(detail.content.clone().unwrap_or_default());
                        this.global_settings_state.skill_detail = Some(detail);
                    }
                    Err(e) => this.global_settings_state.skills_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn install_skill_from_form(
        &mut self,
        location: &str,
        repo: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let name = self
            .global_settings_state
            .inputs
            .skill_name
            .read(cx)
            .value()
            .trim()
            .to_string();
        let content = self
            .global_settings_state
            .inputs
            .skill_content
            .read(cx)
            .value()
            .to_string();
        if name.is_empty() || content.trim().is_empty() {
            return;
        }
        let agent = self.global_settings_state.skills_agent.clone();
        let r = repo.map(ToOwned::to_owned);
        let req = SkillActionRequest {
            agent: agent.clone(),
            repo: r.clone(),
            action: "install".to_string(),
            location: location.to_string(),
            name: name.clone(),
            enabled: None,
            revision: None,
            content: Some(content),
        };
        self.global_settings_state.skill_busy = true;
        self.global_settings_state.skills_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.mutate_skill(&req).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.skill_busy = false;
                match res {
                    Ok(_) => {
                        this.global_settings_state.skill_installing = false;
                        this.global_settings_state.skill_notice =
                            Some(format!("{name} 스킬을 설치했어요."));
                        this.load_skills(&agent, r.as_deref(), cx);
                    }
                    Err(e) => this.global_settings_state.skills_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn mutate_selected_skill(
        &mut self,
        skill: &SkillEntry,
        repo: Option<&str>,
        action: &str,
        revision: Option<String>,
        content: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let agent = self.global_settings_state.skills_agent.clone();
        let r = repo.map(ToOwned::to_owned);
        let act = action.to_string();
        let skill_clone = skill.clone();
        let req = SkillActionRequest {
            agent: agent.clone(),
            repo: r.clone(),
            action: act.clone(),
            location: skill.location.clone(),
            name: skill.name.clone(),
            enabled: Some(skill.enabled),
            revision,
            content,
        };
        self.global_settings_state.skill_busy = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.mutate_skill(&req).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.skill_busy = false;
                match res {
                    Ok(_) => {
                        if act != "save" {
                            this.global_settings_state.skill_selected = None;
                            this.global_settings_state.skill_detail = None;
                        } else {
                            this.open_skill_detail(skill_clone, r.as_deref(), cx);
                        }
                        this.global_settings_state.skill_notice =
                            Some("스킬 변경을 적용했어요.".to_string());
                        this.load_skills(&agent, r.as_deref(), cx);
                    }
                    Err(e) => this.global_settings_state.skills_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn load_mcp_servers(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tool = self.global_settings_state.mcp_tool.clone();
        let repo = self.global_settings_state.mcp_repo.clone();
        let claude_local =
            !repo.is_empty() && tool == "claude" && self.global_settings_state.mcp_claude_local;
        self.global_settings_state.mcp_loading = true;
        self.global_settings_state.mcp_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_mcp_servers(&tool, &repo, claude_local).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.mcp_loading = false;
                match res {
                    Ok(list) => this.global_settings_state.mcp_list = Some(list),
                    Err(e) => this.global_settings_state.mcp_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn submit_mcp_editor(&mut self, action: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(list) = &self.global_settings_state.mcp_list else {
            return;
        };
        let name = self
            .global_settings_state
            .inputs
            .mcp_name
            .read(cx)
            .value()
            .trim()
            .to_string();
        let raw_json = self
            .global_settings_state
            .inputs
            .mcp_json
            .read(cx)
            .value()
            .to_string();
        let patch: serde_json::Value = match serde_json::from_str(&raw_json) {
            Ok(v) => v,
            Err(_) => {
                self.global_settings_state.mcp_error =
                    Some("올바른 JSON을 입력해 주세요.".to_string());
                cx.notify();
                return;
            }
        };
        let tool = self.global_settings_state.mcp_tool.clone();
        let repo = self.global_settings_state.mcp_repo.clone();
        let claude_local =
            !repo.is_empty() && tool == "claude" && self.global_settings_state.mcp_claude_local;
        let req = McpMutationRequest {
            tool,
            repo,
            claude_local,
            name: name.clone(),
            action: action.to_string(),
            patch,
            revision: list.revision.clone(),
        };
        self.global_settings_state.mcp_busy = true;
        self.global_settings_state.mcp_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.mutate_mcp_server(&req).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.mcp_busy = false;
                match res {
                    Ok(next) => {
                        this.global_settings_state.mcp_list = Some(next);
                        this.global_settings_state.mcp_editor_action = None;
                        this.global_settings_state.mcp_notice =
                            Some(format!("{name} 서버를 저장했어요."));
                    }
                    Err(e) => this.global_settings_state.mcp_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn remove_mcp_server(&mut self, name: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let Some(list) = &self.global_settings_state.mcp_list else {
            return;
        };
        let tool = self.global_settings_state.mcp_tool.clone();
        let repo = self.global_settings_state.mcp_repo.clone();
        let claude_local =
            !repo.is_empty() && tool == "claude" && self.global_settings_state.mcp_claude_local;
        let srv_name = name.to_string();
        let req = McpMutationRequest {
            tool,
            repo,
            claude_local,
            name: srv_name.clone(),
            action: "remove".to_string(),
            patch: serde_json::json!({}),
            revision: list.revision.clone(),
        };
        self.global_settings_state.mcp_busy = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.mutate_mcp_server(&req).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.mcp_busy = false;
                match res {
                    Ok(next) => {
                        this.global_settings_state.mcp_list = Some(next);
                        this.global_settings_state.mcp_notice =
                            Some(format!("{srv_name} 서버를 삭제했어요."));
                    }
                    Err(e) => this.global_settings_state.mcp_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    // ------------------------------------------------------------ GitHub / Asana / Notion

    pub(crate) fn load_github_status(&mut self, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_github_status().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match res {
                    Ok(st) => {
                        this.global_settings_state.github = Some(st);
                        this.global_settings_state.github_error = None;
                    }
                    Err(e) => this.global_settings_state.github_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
    }

    pub(crate) fn start_github_device_connect(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.github_busy = true;
        self.global_settings_state.github_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.start_github_device().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.github_busy = false;
                match res {
                    Ok(dev) => {
                        let interval = dev.interval.max(5);
                        this.global_settings_state.github_device = Some(dev);
                        this.global_settings_state.github_device_started_at =
                            Some(std::time::Instant::now());
                        this.poll_github_device_loop(interval);
                    }
                    Err(e) => this.global_settings_state.github_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    fn poll_github_device_loop(&self, mut interval_s: u64) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            for _ in 0..120 {
                tokio::time::sleep(Duration::from_secs(interval_s)).await;
                match client.poll_github_device().await {
                    Ok(r) if r.pending == Some(true) => {
                        if let Some(next_i) = r.interval {
                            interval_s = next_i.max(5);
                        }
                        let pid = profile_id.clone();
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(
                            move |this, cx| {
                                if this.active_profile_id.as_deref() == Some(pid.as_str())
                                    && this.global_settings_state.github_device.is_some()
                                {
                                    cx.notify();
                                }
                            },
                        ))));
                    }
                    Ok(_) => {
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(
                            move |this, cx| {
                                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                                    return;
                                }
                                this.global_settings_state.github_device = None;
                                this.global_settings_state.github_device_started_at = None;
                                this.load_github_status(cx);
                                cx.notify();
                            },
                        ))));
                        break;
                    }
                    Err(e) => {
                        let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(
                            move |this, cx| {
                                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                                    return;
                                }
                                this.global_settings_state.github_device = None;
                                this.global_settings_state.github_device_started_at = None;
                                this.global_settings_state.github_error = Some(e.to_string());
                                cx.notify();
                            },
                        ))));
                        break;
                    }
                }
            }
        });
    }

    pub(crate) fn disconnect_github_account(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.github_busy = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.disconnect_github().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.github_busy = false;
                if let Err(e) = res {
                    this.global_settings_state.github_error = Some(e.to_string());
                } else {
                    this.load_github_status(cx);
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn load_asana_status(&mut self, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_asana_status().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match res {
                    Ok(st) => {
                        this.global_settings_state.asana = Some(st);
                        this.global_settings_state.asana_error = None;
                    }
                    Err(e) => this.global_settings_state.asana_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
    }

    pub(crate) fn set_asana_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.asana_busy = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .post_config("global", serde_json::json!({ "asana_enabled": enabled }))
                .await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.asana_busy = false;
                if let Err(e) = res {
                    this.global_settings_state.asana_error = Some(e.to_string());
                } else {
                    this.load_asana_status(cx);
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn select_asana_workspace(&mut self, gid: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let g = gid.to_string();
        self.global_settings_state.asana_busy = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .post_config("global", serde_json::json!({ "asana_workspace_gid": g }))
                .await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.asana_busy = false;
                if let Err(e) = res {
                    this.global_settings_state.asana_error = Some(e.to_string());
                } else {
                    this.load_asana_status(cx);
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn save_asana_pat(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tok = self
            .global_settings_state
            .inputs
            .asana_pat
            .read(cx)
            .value()
            .trim()
            .to_string();
        if tok.is_empty() {
            return;
        }
        self.global_settings_state.asana_busy = true;
        self.global_settings_state.asana_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.save_asana_token(&tok).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.asana_busy = false;
                match res {
                    Ok(_) => {
                        this.global_settings_state.asana_replacing = false;
                        this.load_asana_status(cx);
                    }
                    Err(e) => this.global_settings_state.asana_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn disconnect_asana_account(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.asana_busy = true;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.disconnect_asana().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.asana_busy = false;
                if let Err(e) = res {
                    this.global_settings_state.asana_error = Some(e.to_string());
                } else {
                    this.load_asana_status(cx);
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn load_notion_accounts(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.notion_loading = true;
        self.global_settings_state.notion_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_notion_accounts().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.notion_loading = false;
                match res {
                    Ok(acc) => this.global_settings_state.notion_accounts = Some(acc),
                    Err(e) => this.global_settings_state.notion_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn start_notion_oauth(&mut self, cx: &mut Context<Self>) {
        // Notion OAuth uses an HttpOnly SameSite=Strict proof cookie on the server origin,
        // so open the server's web #settings/notion page directly in the browser.
        if let Some(profile) = self.active_profile() {
            let url = profile_web_url(&profile, Some("#settings/notion"));
            cx.open_url(&url);
        }
    }

    pub(crate) fn load_notion_sources_and_people(
        &mut self,
        connection_id: &str,
        _cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let cid = connection_id.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let sources = client.fetch_notion_sources(&cid).await;
            let people = client.fetch_notion_people(&cid).await;
            let cid_check = cid.clone();
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                let cur_cid = this
                    .project_settings_state
                    .project_draft
                    .notion
                    .as_ref()
                    .map(|n| n.connection_id.as_str());
                if cur_cid != Some(cid_check.as_str()) {
                    return;
                }
                match sources {
                    Ok(s) => this.project_settings_state.notion_sources = s,
                    Err(e) => this.project_settings_state.notion_error = Some(e.to_string()),
                }
                if let Ok(p) = people {
                    this.project_settings_state.notion_people = p;
                }
                cx.notify();
            }))));
        });
    }

    pub(crate) fn load_notion_properties(
        &mut self,
        connection_id: &str,
        data_source_id: &str,
        _cx: &mut Context<Self>,
    ) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let cid = connection_id.to_string();
        let ds = data_source_id.to_string();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_notion_properties(&cid, &ds).await;
            let cid_check = cid.clone();
            let ds_check = ds.clone();
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                let matches_current = this
                    .project_settings_state
                    .project_draft
                    .notion
                    .as_ref()
                    .is_some_and(|n| {
                        n.connection_id == cid_check && n.data_source_id == ds_check
                    });
                if !matches_current {
                    return;
                }
                match res {
                    Ok(props) => this.project_settings_state.notion_properties = props,
                    Err(e) => this.project_settings_state.notion_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
    }

    pub(crate) fn preview_project_notion(&mut self, project_id: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let draft = self.project_settings_state.effective_project_draft(cx);
        let Some(nf) = draft.notion else {
            return;
        };
        let repos: Vec<String> = draft.repos.iter().map(|r| r.repo.clone()).collect();
        let pid = project_id.to_string();
        self.project_settings_state.notion_preview_busy = true;
        self.project_settings_state.notion_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.preview_notion_tickets(&pid, &nf, &repos).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.project_settings_state.notion_preview_busy = false;
                match res {
                    Ok(prev) => this.project_settings_state.notion_preview = Some(prev),
                    Err(e) => this.project_settings_state.notion_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    // ------------------------------------------------------------ Start Owner Name

    pub(crate) fn save_start_owner_name(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let name = self
            .global_settings_state
            .inputs
            .start_owner_name
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() {
            return;
        }
        self.global_settings_state.start_name_saving = true;
        self.global_settings_state.start_name_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .post_config("global", serde_json::json!({ "owner_name": name }))
                .await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.start_name_saving = false;
                match res {
                    Ok(_) => this.load_global_config(cx),
                    Err(CoreError::ConfigValidation { errors, .. }) => {
                        this.global_settings_state.start_name_error = Some(errors.join("; "));
                    }
                    Err(e) => {
                        this.global_settings_state.start_name_error = Some(e.to_string());
                    }
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    // ------------------------------------------------------------ Server Update / LAN / Mode

    pub(crate) fn load_server_update(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.server_update_loading = true;
        self.global_settings_state.server_update_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_server_update(None).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.server_update_loading = false;
                match res {
                    Ok(info) => this.global_settings_state.server_update = Some(info),
                    Err(e) => this.global_settings_state.server_update_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn check_server_update_now(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.server_update_checking = true;
        self.global_settings_state.server_update_error = None;
        self.global_settings_state.server_update_result = None;
        self.global_settings_state.server_update_since = None;
        self.global_settings_state.server_update_job_id = None;
        self.global_settings_state.server_update_log.clear();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.check_server_update().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.server_update_checking = false;
                match res {
                    Ok(info) => {
                        this.global_settings_state.server_update = Some(info);
                        this.refresh_board_state(cx);
                    }
                    Err(e) => this.global_settings_state.server_update_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn start_server_update_action(&mut self, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        self.global_settings_state.server_update_starting = true;
        self.global_settings_state.server_update_error = None;
        self.global_settings_state.server_update_result = None;
        self.global_settings_state.server_update_log.clear();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.start_server_update().await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.server_update_starting = false;
                match res {
                    Ok(r) => {
                        if let Some(job) = r.job {
                            this.global_settings_state.server_update_job_id = Some(job.id.clone());
                            this.poll_server_update_loop(None, Some(job.id));
                        } else if let Some(since) = r.since {
                            this.global_settings_state.server_update_since = Some(since);
                            this.poll_server_update_loop(Some(since), None);
                        }
                    }
                    Err(e) => this.global_settings_state.server_update_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    fn poll_server_update_loop(&self, since: Option<u64>, job_id: Option<String>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            for _ in 0..450 {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let Ok(info) = client.fetch_server_update(since).await else {
                    continue; // server may be restarting mid-update
                };
                if let Some(ref jid) = job_id {
                    let st = info
                        .docker_update
                        .as_ref()
                        .filter(|d| d.id.as_deref() == Some(jid.as_str()))
                        .and_then(|d| d.state.as_deref())
                        .unwrap_or("");
                    let finished = st == "done" || st == "failed";
                    let done_state = st.to_string();
                    let info_clone = info.clone();
                    let pid = profile_id.clone();
                    let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                        if this.active_profile_id.as_deref() != Some(pid.as_str()) {
                            return;
                        }
                        this.global_settings_state.server_update = Some(info_clone);
                        if finished {
                            this.global_settings_state.server_update_job_id = None;
                            this.global_settings_state.server_update_result = Some(if done_state == "done" {
                                "ok".to_string()
                            } else {
                                "fail".to_string()
                            });
                            this.refresh_board_state(cx);
                        }
                        cx.notify();
                    }))));
                    if finished {
                        break;
                    }
                } else {
                    let log = info.log.clone().unwrap_or_default();
                    let end = parse_update_log_end(&log);
                    let info_clone = info.clone();
                    let pid = profile_id.clone();
                    let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                        if this.active_profile_id.as_deref() != Some(pid.as_str()) {
                            return;
                        }
                        this.global_settings_state.server_update_log = log;
                        if let Some(end_kind) = end {
                            this.global_settings_state.server_update_since = None;
                            this.global_settings_state.server_update = Some(info_clone);
                            this.global_settings_state.server_update_result = Some(match end_kind {
                                UpdateLogEnd::Ok => "ok".to_string(),
                                UpdateLogEnd::Fail => "fail".to_string(),
                            });
                            this.refresh_board_state(cx);
                        }
                        cx.notify();
                    }))));
                    if end.is_some() {
                        break;
                    }
                }
            }
        });
    }

    pub(crate) fn load_lan_and_tunnel(&mut self, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let lan = client.fetch_lan_status().await;
            let tun = client.fetch_lan_tunnel().await.ok();
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match lan {
                    Ok(st) => {
                        this.global_settings_state.lan_status = Some(st);
                        this.global_settings_state.lan_org_synced = false;
                        this.global_settings_state.lan_error = None;
                    }
                    Err(e) => this.global_settings_state.lan_error = Some(e.to_string()),
                }
                this.global_settings_state.tunnel = tun;
                cx.notify();
            }))));
        });
    }

    pub(crate) fn save_lan_share(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let org = self
            .global_settings_state
            .inputs
            .lan_org
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.global_settings_state.lan_busy = true;
        self.global_settings_state.lan_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.update_lan_share(enabled, &org).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.lan_busy = false;
                match res {
                    Ok(r) => {
                        this.global_settings_state.lan_msg = Some(
                            r.note.unwrap_or_else(|| {
                                if r.restart {
                                    "대시보드를 재시작하는 중이에요.".to_string()
                                } else {
                                    "저장했어요.".to_string()
                                }
                            }),
                        );
                        this.load_lan_and_tunnel(cx);
                    }
                    Err(e) => this.global_settings_state.lan_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn kick_lan_session(&mut self, session_id: i64, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.delete_lan_session(session_id).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                if let Err(e) = res {
                    this.global_settings_state.lan_error = Some(e.to_string());
                } else {
                    this.load_lan_and_tunnel(cx);
                }
                cx.notify();
            }))));
        });
    }

    pub(crate) fn load_mode_info(&mut self, _cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client.fetch_mode_info(None).await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                match res {
                    Ok(info) => {
                        this.global_settings_state.mode_info = Some(info);
                        this.global_settings_state.mode_error = None;
                    }
                    Err(e) => this.global_settings_state.mode_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
    }

    pub(crate) fn preview_mode_switch_action(&mut self, to: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let target = to.to_string();
        let admins = self
            .global_settings_state
            .inputs
            .mode_admins
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.global_settings_state.mode_busy = true;
        self.global_settings_state.mode_error = None;
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .preview_mode_switch(&target, (!admins.is_empty()).then_some(admins.as_str()))
                .await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.mode_busy = false;
                match res {
                    Ok(prev) => this.global_settings_state.mode_preview = Some(prev),
                    Err(e) => this.global_settings_state.mode_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    pub(crate) fn start_mode_switch_action(&mut self, to: &str, cx: &mut Context<Self>) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let target = to.to_string();
        let admins = self
            .global_settings_state
            .inputs
            .mode_admins
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.global_settings_state.mode_busy = true;
        self.global_settings_state.mode_error = None;
        self.global_settings_state.mode_result = None;
        self.global_settings_state.mode_log.clear();
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            let res = client
                .start_mode_switch(&target, (!admins.is_empty()).then_some(admins.as_str()))
                .await;
            let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                if this.active_profile_id.as_deref() != Some(profile_id.as_str()) {
                    return;
                }
                this.global_settings_state.mode_busy = false;
                match res {
                    Ok(r) => {
                        this.global_settings_state.mode_since = Some(r.since);
                        this.poll_mode_switch_loop(r.since);
                    }
                    Err(e) => this.global_settings_state.mode_error = Some(e.to_string()),
                }
                cx.notify();
            }))));
        });
        cx.notify();
    }

    fn poll_mode_switch_loop(&self, since: u64) {
        let Ok((profile_id, client)) = self.active_client() else {
            return;
        };
        let tx = self.event_tx.clone();
        self.runtime.spawn(async move {
            for _ in 0..300 {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let Ok(info) = client.fetch_mode_info(Some(since)).await else {
                    continue;
                };
                let log = info.log.clone().unwrap_or_default();
                let end = parse_mode_log_end(&log);
                let pid = profile_id.clone();
                let _ = tx.send(ShellAsyncEvent::SettingsCallback(SettingsCallback(Box::new(move |this, cx| {
                    if this.active_profile_id.as_deref() != Some(pid.as_str()) {
                        return;
                    }
                    this.global_settings_state.mode_log = log;
                    if let Some(end_kind) = end {
                        this.global_settings_state.mode_since = None;
                        this.global_settings_state.mode_result = Some(match end_kind {
                            UpdateLogEnd::Ok => "ok".to_string(),
                            UpdateLogEnd::Fail => "fail".to_string(),
                        });
                        this.load_mode_info(cx);
                    }
                    cx.notify();
                }))));
                if end.is_some() {
                    break;
                }
            }
        });
    }

    pub(crate) fn open_project_settings_tab(&mut self, project_id: String, cx: &mut Context<Self>) {
        self.open_project(project_id, ProjectTab::Settings, None, cx);
    }

    pub(crate) fn open_repo_garden_settings(
        &mut self,
        repo: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project_id = self
            .chat_state
            .projects
            .iter()
            .find(|p| p.repos.iter().any(|r| r.name == repo))
            .map(|p| p.id.clone());
        if let Some(pid) = project_id {
            self.open_project(pid, ProjectTab::Settings, None, cx);
            self.select_project_settings_repo(repo, window, cx);
            self.select_project_settings_section(ProjectSettingsSection::RepoGarden, window, cx);
        } else {
            self.open_global_settings_section(GlobalSettingsSection::Garden, cx);
        }
    }
}
