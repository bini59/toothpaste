use crate::automations::{
    RoutineBuilderApplyResponse, RoutineBuilderCreateResponse, RoutineBuilderMessagesResponse,
    RoutineBuilderSendResponse, RoutineBuilderStopResponse, RoutineCreatePayload,
    RoutineCreateResponse, RoutineDeleteResponse, RoutineDetailResponse, RoutineDraft,
    RoutineMutationResponse, RoutineRunDetailResponse, RoutineRunNowResponse,
    RoutineRunStopResponse, RoutineRunsResponse, RoutineUpdatePayload, RoutinesResponse,
};
use crate::capabilities::{
    CapabilityReport, EvaluateCapabilitiesOptions, evaluate_server_capabilities,
};
use crate::error::CoreError;
use crate::gardener::{
    GardenerFindingsResponse, GardenerFindingsUpdateResponse, GardenerOverviewResponse,
    GardenerProposalApproveResponse, GardenerProposalDismissResponse, GardenerProseAuditResponse,
    GardenerRunLogResponse, GardenerRunTriggerResponse, GardenerRunsResponse, ReviewFindingStatus,
};
use crate::global_chat::{
    GlobalChatChatResponse, GlobalChatConversationsResponse, GlobalChatDeleteResponse,
    GlobalChatMainResponse, GlobalChatMessagesResponse, GlobalChatNewResponse,
    GlobalChatResetResponse, GlobalChatSendResponse,
};
use crate::model_eval::{
    ModelEvalDays, ModelEvalLiveResponse, ModelEvalRole, ModelEvalRunDetail,
    ModelEvalRunsResponse, ModelEvalStartRequest, ModelEvalStartResponse, ModelEvalStopRequest,
    ModelEvalStopResponse, ModelEvalSuitesResponse,
};
use crate::monitoring::{
    ChatCompactionsResponse, ConfigHistoryResponse, EventsResponse, GuideResponse,
    MetricMarkRequest, MetricMarker, MetricsReport, SystemJobLog, SystemJobsResponse,
    TickAutomationsResponse,
};
use crate::onboard::{
    ConfigUpdateItem, OnboardAsanaProjectsResponse, OnboardCheckPathRequest, OnboardCloneJob,
    OnboardCloneRequest, OnboardCreateRepoRequest, OnboardCreateRepoResponse,
    OnboardGithubReposResponse, OnboardPathCheck,
};
use crate::profile::{ApiClientConfig, is_loopback_url, normalize_profile_url};
use crate::settings::{
    AgentAccounts, AgentFallbackClearResponse, AgentInstructionFileResponse, AgentLoginState,
    AgentModelsState, AgentPreviewRequest, AgentPreviewResponse, AsanaStatus,
    ConfigRepoInfo, ConfigSaveResponse, ConfigState, GitHubDevice, GitHubDevicePollResult,
    GitHubStatus, LanShareResponse, LanStatus, McpMutationRequest, McpServerList, ModeInfo,
    ModePreviewResponse, ModeStartResponse, NotionAccounts, NotionChoice, NotionConnectResponse,
    NotionFilters, NotionPreview, NotionProperty, ServerUpdateInfo, ServerUpdateStartResponse,
    SkillActionRequest, SkillDetail, SkillsInventory, TunnelStatus,
    extract_config_validation_errors,
};
use crate::sse::{ChatBtwStream, ChatStream, DashboardStream, GlobalChatStream, RunStream, SseStream};
use crate::types::{
    ApproveRequest, AssignRequest, ChatBtwDeleteResponse, ChatBtwPromoteRequest,
    ChatBtwPromoteResponse, ChatBtwSendResponse, ChatBtwStopResponse, ChatMainResponse,
    ChatMessagesResponse, ChatNewResponse, ChatReadAllRequest, ChatResetResponse,
    ChatSearchResponse, ChatSendFile, ChatSendResponse, ChatSetAgentResponse, CheckOverrideRequest,
    ConversationsResponse, DashboardState, DeployRequest, DevCheck, DevConflict, DevServer,
    DevStartRequest, DevStartResponse, DeviceLoginPollResult, DeviceLoginStart, DropRequest,
    ExternalMilestoneSubtask, FileTokenResponse, InboxResponse, LanMe, LanMeOutcome,
    MilestoneDoneRequest, NotificationPriority, OkResponse, ProjectMemory,
    ProjectMemorySaveResponse, ProjectsResponse, ReplyRequest, ReviewsResponse, ServerMeta,
    ServerMetaProbe, SkipRequest, ThemeList, TicketHistoryDetail, TicketPauseRequest,
    TicketPauseResponse, TicketResumeRequest, TicketResumeResponse, TicketSteerRequest,
    TicketSteerResponse, TicketSwitchAgentRequest, TicketSwitchAgentResponse,
};
use crate::usage::AgentUsage;
use reqwest::header::{ACCEPT, AUTHORIZATION, CACHE_CONTROL, HeaderMap, HeaderValue, ORIGIN};
use reqwest::{Method, Response, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone)]
pub struct TpClient {
    http: reqwest::Client,
    config: ApiClientConfig,
}

impl TpClient {
    pub fn new(config: ApiClientConfig) -> Result<Self, CoreError> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()?;
        Self::with_http_client(config, http)
    }

    pub fn with_http_client(
        config: ApiClientConfig,
        http: reqwest::Client,
    ) -> Result<Self, CoreError> {
        let base_url = normalize_profile_url(&config.base_url)?;
        Ok(Self {
            http,
            config: ApiClientConfig::new(base_url, config.token),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.config.base_url
    }

    pub fn is_loopback(&self) -> bool {
        is_loopback_url(&self.config.base_url)
    }

    pub fn has_token(&self) -> bool {
        self.config.token.is_some()
    }

    pub fn with_token(&self, token: Option<String>) -> Self {
        Self {
            http: self.http.clone(),
            config: ApiClientConfig::new(self.config.base_url.clone(), token),
        }
    }

    pub fn resolve_url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            return path.to_string();
        }
        let clean = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        format!("{}{}", self.config.base_url.trim_end_matches('/'), clean)
    }

    fn build_request(
        &self,
        method: Method,
        path: &str,
    ) -> Result<reqwest::RequestBuilder, CoreError> {
        let url = self.resolve_url(path);
        let mut headers = HeaderMap::new();
        if let Some(token) = &self.config.token {
            let value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| {
                CoreError::InvalidUrl(
                    "Bearer 토큰에 사용할 수 없는 문자가 포함되어 있어요.".to_string(),
                )
            })?;
            headers.insert(AUTHORIZATION, value);
        }
        Ok(self.http.request(method, url).headers(headers))
    }

    async fn send_json<T: DeserializeOwned>(
        &self,
        req: reqwest::RequestBuilder,
    ) -> Result<T, CoreError> {
        let resp = req.timeout(Duration::from_secs(30)).send().await?;
        parse_json_response(resp).await
    }

    async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, CoreError> {
        let req = self.build_request(Method::GET, path)?;
        self.send_json(req).await
    }

    async fn post_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, CoreError> {
        let req = self.build_request(Method::POST, path)?.json(body);
        self.send_json(req).await
    }

    async fn put_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, CoreError> {
        let req = self.build_request(Method::PUT, path)?.json(body);
        self.send_json(req).await
    }

    async fn delete_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, CoreError> {
        let req = self.build_request(Method::DELETE, path)?;
        self.send_json(req).await
    }

    async fn post_json_with_origin<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, CoreError> {
        let mut req = self.build_request(Method::POST, path)?;
        if let Some(origin) = extract_origin(&self.resolve_url(path))
            && let Ok(value) = HeaderValue::from_str(&origin)
        {
            req = req.header(ORIGIN, value);
        }
        self.send_json(req.json(body)).await
    }

    // ------------------------------------------------------------ Meta & Auth

    /// Probe `GET /api/meta`; returns `ServerMetaProbe::Legacy` when the server returns HTTP 404.
    pub async fn fetch_meta(&self) -> Result<ServerMetaProbe, CoreError> {
        let resp = self
            .build_request(Method::GET, "/api/meta")?
            .timeout(Duration::from_secs(10))
            .send()
            .await?;
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(ServerMetaProbe::Legacy);
        }
        let meta: ServerMeta = parse_json_response(resp).await?;
        Ok(ServerMetaProbe::Ok(meta))
    }

    pub async fn check_compatibility(
        &self,
        app_version: &str,
    ) -> Result<CapabilityReport, CoreError> {
        let opts = EvaluateCapabilitiesOptions {
            is_remote: !self.is_loopback(),
            app_version: app_version.to_string(),
            ..EvaluateCapabilitiesOptions::default()
        };
        self.check_compatibility_with_options(&opts).await
    }

    pub async fn check_compatibility_with_options(
        &self,
        opts: &EvaluateCapabilitiesOptions,
    ) -> Result<CapabilityReport, CoreError> {
        match self.fetch_meta().await? {
            ServerMetaProbe::Ok(meta) => Ok(evaluate_server_capabilities(Some(&meta), opts)),
            ServerMetaProbe::Legacy => {
                let mut legacy_opts = opts.clone();
                legacy_opts.meta_legacy = true;
                Ok(evaluate_server_capabilities(None, &legacy_opts))
            }
        }
    }

    pub async fn lan_me(&self) -> Result<LanMeOutcome, CoreError> {
        let resp = self
            .build_request(Method::GET, "/api/lan/me")?
            .timeout(Duration::from_secs(10))
            .send()
            .await?;
        if resp.status() == StatusCode::UNAUTHORIZED {
            return Ok(LanMeOutcome::Unauthenticated);
        }
        let me: LanMe = parse_json_response(resp).await?;
        if me.local || me.login.as_deref().is_some_and(|s| !s.is_empty()) {
            Ok(LanMeOutcome::Authenticated(me))
        } else {
            Ok(LanMeOutcome::Unauthenticated)
        }
    }

    pub async fn login_start(&self) -> Result<DeviceLoginStart, CoreError> {
        self.post_json_with_origin("/api/lan/login", &json!({})).await
    }

    pub async fn login_poll(&self, pending_id: &str) -> Result<DeviceLoginPollResult, CoreError> {
        let value: Value = self
            .post_json_with_origin(
                "/api/lan/login/poll",
                &json!({ "id": pending_id, "return_token": true }),
            )
            .await?;
        if value.get("pending").and_then(Value::as_bool) == Some(true) {
            let interval = value.get("interval").and_then(Value::as_u64).unwrap_or(5);
            return Ok(DeviceLoginPollResult::Pending { interval });
        }
        let login = value
            .get("login")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::Login("로그인 응답에 login 정보가 없어요.".to_string()))?
            .to_string();
        let token = value
            .get("token")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Ok(DeviceLoginPollResult::Authenticated { login, token })
    }

    pub async fn logout(&self) -> Result<(), CoreError> {
        let _: Value = self.post_json("/api/lan/logout", &json!({})).await?;
        Ok(())
    }

    // ------------------------------------------------------------ Board & Tickets

    pub async fn fetch_state(&self) -> Result<DashboardState, CoreError> {
        self.get_json("/api/state").await
    }

    pub async fn fetch_projects(&self) -> Result<ProjectsResponse, CoreError> {
        self.get_json("/api/projects").await
    }

    pub async fn fetch_reviews(&self) -> Result<ReviewsResponse, CoreError> {
        self.get_json("/api/reviews").await
    }

    pub async fn fetch_ticket_history(
        &self,
        project: &str,
        ticket: &str,
    ) -> Result<TicketHistoryDetail, CoreError> {
        let path = format_query_path(
            "/api/tickets/history",
            &[("project", project), ("ticket", ticket)],
        )?;
        self.get_json(&path).await
    }

    pub async fn approve_ticket(&self, req: &ApproveRequest) -> Result<OkResponse, CoreError> {
        self.post_json("/api/approve", req).await
    }

    pub async fn reply_ticket(&self, req: &ReplyRequest) -> Result<OkResponse, CoreError> {
        self.post_json("/api/reply", req).await
    }

    pub async fn assign_repo(
        &self,
        ticket: &str,
        repo: Option<&str>,
    ) -> Result<OkResponse, CoreError> {
        let req = AssignRequest {
            ticket: ticket.to_string(),
            repo: repo.map(str::to_string),
        };
        self.post_json("/api/assign", &req).await
    }

    pub async fn skip_ticket(&self, ticket: &str, skip: bool) -> Result<OkResponse, CoreError> {
        let req = SkipRequest {
            ticket: ticket.to_string(),
            skip,
        };
        self.post_json("/api/skip", &req).await
    }

    pub async fn drop_ticket(&self, ticket: &str) -> Result<OkResponse, CoreError> {
        let req = DropRequest {
            ticket: ticket.to_string(),
        };
        self.post_json("/api/drop", &req).await
    }

    pub async fn pause_ticket(&self, ticket: &str) -> Result<TicketPauseResponse, CoreError> {
        let req = TicketPauseRequest {
            ticket: ticket.to_string(),
        };
        self.post_json("/api/tickets/pause", &req).await
    }

    pub async fn resume_ticket(
        &self,
        ticket: &str,
        text: Option<&str>,
    ) -> Result<TicketResumeResponse, CoreError> {
        let req = TicketResumeRequest::new(ticket, text);
        self.post_json("/api/tickets/resume", &req).await
    }

    pub async fn steer_ticket(
        &self,
        ticket: &str,
        text: &str,
    ) -> Result<TicketSteerResponse, CoreError> {
        let req = TicketSteerRequest {
            ticket: ticket.to_string(),
            text: text.to_string(),
        };
        self.post_json("/api/tickets/steer", &req).await
    }

    pub async fn switch_ticket_agent(
        &self,
        req: &TicketSwitchAgentRequest,
    ) -> Result<TicketSwitchAgentResponse, CoreError> {
        self.post_json("/api/tickets/switch-agent", req).await
    }

    pub async fn override_checks(
        &self,
        ticket: &str,
        reason: &str,
    ) -> Result<OkResponse, CoreError> {
        let req = CheckOverrideRequest {
            ticket: ticket.to_string(),
            reason: reason.to_string(),
        };
        self.post_json("/api/check-override", &req).await
    }

    pub async fn milestone_done(
        &self,
        parent: &str,
        cancel: bool,
        force: bool,
    ) -> Result<OkResponse, CoreError> {
        let req = MilestoneDoneRequest {
            parent: parent.to_string(),
            cancel,
            force,
        };
        let resp = self
            .build_request(Method::POST, "/api/milestone-done")?
            .timeout(Duration::from_secs(30))
            .json(&req)
            .send()
            .await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(resp.json::<OkResponse>().await?);
        }
        let body_text = resp.text().await.unwrap_or_default();
        if status == StatusCode::CONFLICT
            && let Ok(val) = serde_json::from_str::<Value>(&body_text)
            && val.get("code").and_then(Value::as_str) == Some("other_subtasks_in_progress")
        {
            let subtasks: Vec<ExternalMilestoneSubtask> = val
                .get("other_subtasks")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let count = val
                .get("count")
                .and_then(Value::as_u64)
                .map(|c| c as usize)
                .unwrap_or(subtasks.len());
            let message = val
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("다른 담당자 작업이 진행 중이에요.")
                .to_string();
            return Err(CoreError::OtherSubtasksInProgress {
                message,
                count,
                subtasks,
            });
        }
        Err(api_error_from_body(status, &body_text))
    }

    pub async fn deploy(&self, req: &DeployRequest) -> Result<OkResponse, CoreError> {
        self.post_json("/api/deploy", req).await
    }

    pub async fn cancel_deploy(&self, id: i64) -> Result<OkResponse, CoreError> {
        self.post_json("/api/deploy-cancel", &json!({ "id": id }))
            .await
    }

    pub async fn set_release_hold(&self, hold: bool) -> Result<OkResponse, CoreError> {
        self.post_json("/api/release-hold", &json!({ "hold": hold }))
            .await
    }

    pub async fn dev_check(&self, gid: &str) -> Result<DevCheck, CoreError> {
        self.post_json("/api/dev/check", &json!({ "gid": gid }))
            .await
    }

    pub async fn dev_start(
        &self,
        gid: &str,
        port: Option<u16>,
        kill: bool,
    ) -> Result<DevServer, CoreError> {
        let req = DevStartRequest {
            gid: gid.to_string(),
            port,
            kill,
        };
        let resp = self
            .build_request(Method::POST, "/api/dev/start")?
            .timeout(Duration::from_secs(30))
            .json(&req)
            .send()
            .await?;
        let status = resp.status();
        let body_text = resp.text().await.unwrap_or_default();
        if status.is_success() {
            let parsed: DevStartResponse = serde_json::from_str(&body_text)?;
            return Ok(parsed.server);
        }
        if status == StatusCode::CONFLICT
            && let Ok(val) = serde_json::from_str::<Value>(&body_text)
            && let Some(conflict_val) = val.get("conflict")
            && let Ok(conflict) = serde_json::from_value::<DevConflict>(conflict_val.clone())
        {
            let message = val
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("포트가 이미 사용 중이에요.")
                .to_string();
            return Err(CoreError::PortConflict { message, conflict });
        }
        Err(api_error_from_body(status, &body_text))
    }

    pub async fn dev_stop(&self, gid: &str) -> Result<OkResponse, CoreError> {
        self.post_json("/api/dev/stop", &json!({ "gid": gid }))
            .await
    }

    pub async fn refresh(&self) -> Result<OkResponse, CoreError> {
        self.post_json("/api/refresh", &json!({})).await
    }

    pub async fn fetch_agent_usage(&self) -> Result<AgentUsage, CoreError> {
        self.get_json("/api/agents/usage").await
    }

    pub async fn fetch_attachment_bytes(
        &self,
        url_or_path: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, CoreError> {
        let resp = self
            .build_request(Method::GET, url_or_path)?
            .timeout(Duration::from_secs(30))
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(api_error_from_body(status, &body));
        }
        if let Some(len) = resp.content_length()
            && len as usize > max_bytes
        {
            return Err(CoreError::Api {
                status: status.as_u16(),
                message: format!("파일 크기가 제한({max_bytes}B)을 초과했어요."),
            });
        }
        let bytes = resp.bytes().await?;
        if bytes.len() > max_bytes {
            return Err(CoreError::Api {
                status: status.as_u16(),
                message: format!("파일 크기가 제한({max_bytes}B)을 초과했어요."),
            });
        }
        Ok(bytes.to_vec())
    }

    // ------------------------------------------------------------ Chat & Inbox

    pub async fn fetch_inbox(
        &self,
        priorities: &[NotificationPriority],
        kinds: &[&str],
    ) -> Result<InboxResponse, CoreError> {
        let mut params: Vec<(&str, String)> = Vec::new();
        if !priorities.is_empty() {
            let joined = priorities
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join(",");
            params.push(("priority", joined));
        }
        if !kinds.is_empty() {
            params.push(("kind", kinds.join(",")));
        }
        let path = if params.is_empty() {
            "/api/chat/inbox".to_string()
        } else {
            let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
            format_query_path("/api/chat/inbox", &pairs)?
        };
        self.get_json(&path).await
    }

    pub async fn fetch_conversations(
        &self,
        project: &str,
    ) -> Result<ConversationsResponse, CoreError> {
        let path = format_query_path("/api/chat/conversations", &[("project", project)])?;
        self.get_json(&path).await
    }

    pub async fn fetch_main_conversation(
        &self,
        project: &str,
    ) -> Result<ChatMainResponse, CoreError> {
        let path = format_query_path("/api/chat/main", &[("project", project)])?;
        self.get_json(&path).await
    }

    pub async fn fetch_project_memory(&self, project: &str) -> Result<ProjectMemory, CoreError> {
        let path = format_query_path("/api/chat/memory", &[("project", project)])?;
        self.get_json(&path).await
    }

    pub async fn save_project_memory(
        &self,
        project: &str,
        content: &str,
    ) -> Result<ProjectMemorySaveResponse, CoreError> {
        self.put_json(
            "/api/chat/memory",
            &json!({ "project": project, "content": content }),
        )
        .await
    }

    pub async fn search_chat_messages(
        &self,
        project: &str,
        query: &str,
        limit: Option<usize>,
    ) -> Result<ChatSearchResponse, CoreError> {
        let mut params: Vec<(&str, String)> = vec![
            ("project", project.to_string()),
            ("q", query.to_string()),
        ];
        if let Some(limit) = limit.filter(|l| *l > 0) {
            params.push(("limit", limit.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/chat/search", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn reset_chat_session(
        &self,
        project: Option<&str>,
        conversation_id: Option<&str>,
    ) -> Result<ChatResetResponse, CoreError> {
        let mut body = serde_json::Map::new();
        if let Some(p) = project.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("project".to_string(), Value::String(p.to_string()));
        }
        if let Some(id) = conversation_id.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("id".to_string(), Value::String(id.to_string()));
        }
        self.post_json("/api/chat/reset", &Value::Object(body))
            .await
    }

    pub async fn send_btw_message(
        &self,
        project: Option<&str>,
        thread_id: Option<&str>,
        text: &str,
        files: &[ChatSendFile],
    ) -> Result<ChatBtwSendResponse, CoreError> {
        let mut body = serde_json::Map::new();
        if let Some(p) = project.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("project".to_string(), Value::String(p.to_string()));
        }
        if let Some(tid) = thread_id.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("thread_id".to_string(), Value::String(tid.to_string()));
        }
        body.insert("text".to_string(), Value::String(text.to_string()));
        if !files.is_empty() {
            body.insert("files".to_string(), json!(files));
        }
        self.post_json("/api/chat/btw/send", &Value::Object(body))
            .await
    }

    pub async fn stop_btw(&self, thread_id: &str) -> Result<ChatBtwStopResponse, CoreError> {
        self.post_json("/api/chat/btw/stop", &json!({ "thread_id": thread_id }))
            .await
    }

    pub async fn delete_btw(&self, thread_id: &str) -> Result<ChatBtwDeleteResponse, CoreError> {
        let path = format_query_path("/api/chat/btw", &[("thread_id", thread_id)])?;
        self.delete_json(&path).await
    }

    pub async fn promote_btw(
        &self,
        req: &ChatBtwPromoteRequest,
    ) -> Result<ChatBtwPromoteResponse, CoreError> {
        self.post_json("/api/chat/btw/promote", req).await
    }

    pub async fn fetch_messages(
        &self,
        conversation_id: &str,
    ) -> Result<ChatMessagesResponse, CoreError> {
        self.fetch_messages_page(conversation_id, None, None).await
    }

    pub async fn fetch_messages_page(
        &self,
        conversation_id: &str,
        limit: Option<usize>,
        before: Option<i64>,
    ) -> Result<ChatMessagesResponse, CoreError> {
        let mut owned: Vec<(&str, String)> = vec![("id", conversation_id.to_string())];
        if let Some(lim) = limit.filter(|&l| l > 0) {
            owned.push(("limit", lim.to_string()));
        }
        if let Some(cursor) = before.filter(|&b| b > 0) {
            owned.push(("before", cursor.to_string()));
        }
        let params: Vec<(&str, &str)> = owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/chat/messages", &params)?;
        self.get_json(&path).await
    }

    pub async fn create_conversation(
        &self,
        project: &str,
        repo: Option<&str>,
    ) -> Result<ChatNewResponse, CoreError> {
        self.create_conversation_with_agent(project, repo, None)
            .await
    }

    pub async fn create_conversation_with_agent(
        &self,
        project: &str,
        repo: Option<&str>,
        agent: Option<&crate::automations::AgentConf>,
    ) -> Result<ChatNewResponse, CoreError> {
        let mut body = json!({ "project": project });
        if let Some(repo) = repo.map(str::trim).filter(|s| !s.is_empty()) {
            body["repo"] = Value::String(repo.to_string());
        }
        if let Some(clean_agent) = agent.and_then(crate::automations::AgentConf::normalized) {
            body["agent"] = serde_json::to_value(clean_agent)?;
        }
        self.post_json("/api/chat/new", &body).await
    }

    pub async fn set_chat_agent(
        &self,
        conversation_id: Option<&str>,
        project: Option<&str>,
        agent: Option<&crate::automations::AgentConf>,
    ) -> Result<ChatSetAgentResponse, CoreError> {
        let mut body = serde_json::Map::new();
        if let Some(cid) = conversation_id.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("id".to_string(), Value::String(cid.to_string()));
        }
        if let Some(pid) = project.map(str::trim).filter(|s| !s.is_empty()) {
            body.insert("project".to_string(), Value::String(pid.to_string()));
        }
        let agent_val = match agent.and_then(crate::automations::AgentConf::normalized) {
            Some(clean) => serde_json::to_value(clean)?,
            None => Value::Null,
        };
        body.insert("agent".to_string(), agent_val);
        self.post_json("/api/chat/agent", &Value::Object(body))
            .await
    }

    pub async fn send_chat_message(
        &self,
        conversation_id: &str,
        text: &str,
        files: &[ChatSendFile],
    ) -> Result<ChatSendResponse, CoreError> {
        self.send_chat_message_with_agent(conversation_id, text, files, None)
            .await
    }

    pub async fn send_chat_message_with_agent(
        &self,
        conversation_id: &str,
        text: &str,
        files: &[ChatSendFile],
        agent: Option<&crate::automations::AgentConf>,
    ) -> Result<ChatSendResponse, CoreError> {
        let mut body = json!({
            "id": conversation_id,
            "text": text,
            "files": files,
        });
        if let Some(clean_agent) = agent.and_then(crate::automations::AgentConf::normalized) {
            body["agent"] = serde_json::to_value(clean_agent)?;
        }
        self.post_json("/api/chat/send", &body).await
    }

    pub async fn rename_conversation(
        &self,
        conversation_id: &str,
        title: &str,
    ) -> Result<OkResponse, CoreError> {
        self.post_json(
            "/api/chat/rename",
            &json!({ "id": conversation_id, "title": title }),
        )
        .await
    }

    pub async fn stop_chat(&self, conversation_id: &str) -> Result<OkResponse, CoreError> {
        self.post_json("/api/chat/stop", &json!({ "id": conversation_id }))
            .await
    }

    pub async fn delete_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<OkResponse, CoreError> {
        self.post_json("/api/chat/delete", &json!({ "id": conversation_id }))
            .await
    }

    pub async fn mark_chat_read(
        &self,
        conversation_id: &str,
        upto: Option<i64>,
    ) -> Result<OkResponse, CoreError> {
        let mut body = json!({ "id": conversation_id });
        if let Some(u) = upto {
            body["upto"] = json!(u);
        }
        self.post_json("/api/chat/read", &body).await
    }

    pub async fn mark_chat_read_all(
        &self,
        req: &ChatReadAllRequest,
    ) -> Result<OkResponse, CoreError> {
        self.post_json("/api/chat/read-all", req).await
    }

    pub async fn mark_notification_read(&self, id: i64) -> Result<OkResponse, CoreError> {
        self.post_json("/api/notifications/read", &json!({ "id": id }))
            .await
    }

    pub async fn mark_notifications_read_all(
        &self,
        upto: Option<i64>,
        priorities: &[NotificationPriority],
    ) -> Result<Value, CoreError> {
        let mut body = serde_json::Map::new();
        if let Some(u) = upto {
            body.insert("upto".to_string(), json!(u));
        }
        if !priorities.is_empty() {
            body.insert("priority".to_string(), json!(priorities));
        }
        self.post_json("/api/notifications/read-all", &Value::Object(body))
            .await
    }

    pub async fn issue_file_token(
        &self,
        conversation_id: &str,
        name: &str,
    ) -> Result<FileTokenResponse, CoreError> {
        self.post_json(
            "/api/chat/file-token",
            &json!({ "id": conversation_id, "name": name }),
        )
        .await
    }

    async fn post_config_json<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, CoreError> {
        let req = self.build_request(Method::POST, path)?.json(body);
        let resp = req.timeout(Duration::from_secs(30)).send().await?;
        let status = resp.status();
        if status == StatusCode::BAD_REQUEST {
            let text = resp.text().await.unwrap_or_default();
            let (message, errors) = extract_config_validation_errors(&text);
            return Err(CoreError::ConfigValidation { message, errors });
        }
        parse_json_response(resp).await
    }

    // ------------------------------------------------------------ Config (/api/config)

    pub async fn fetch_config(&self) -> Result<Value, CoreError> {
        self.get_json("/api/config").await
    }

    pub async fn fetch_config_state(&self) -> Result<ConfigState, CoreError> {
        self.get_json("/api/config").await
    }

    pub async fn post_config(&self, scope: &str, value: Value) -> Result<Value, CoreError> {
        self.post_config_json("/api/config", &json!({ "scope": scope, "value": value }))
            .await
    }

    pub async fn post_config_scoped(
        &self,
        scope: &str,
        value: Value,
        dry_run: bool,
    ) -> Result<ConfigSaveResponse, CoreError> {
        let body = if dry_run {
            json!({ "scope": scope, "value": value, "dry_run": true })
        } else {
            json!({ "scope": scope, "value": value })
        };
        self.post_config_json("/api/config", &body).await
    }

    pub async fn post_config_updates(
        &self,
        updates: &[ConfigUpdateItem],
        dry_run: bool,
    ) -> Result<ConfigSaveResponse, CoreError> {
        let body = json!({ "updates": updates, "dry_run": dry_run });
        self.post_config_json("/api/config", &body).await
    }

    pub async fn clear_agent_fallback_cooldown(
        &self,
        provider: Option<&str>,
    ) -> Result<AgentFallbackClearResponse, CoreError> {
        let body = match provider {
            Some(p) => json!({ "provider": p }),
            None => json!({}),
        };
        self.post_json("/api/agent-fallback/clear", &body).await
    }

    pub async fn preview_agents(
        &self,
        req: &AgentPreviewRequest,
    ) -> Result<AgentPreviewResponse, CoreError> {
        self.post_config_json("/api/config/agent-preview", req)
            .await
    }

    // ------------------------------------------------------------ Onboarding (/api/onboard/*)

    pub async fn fetch_onboard_github_repos(
        &self,
        refresh: bool,
    ) -> Result<OnboardGithubReposResponse, CoreError> {
        let path = if refresh {
            "/api/onboard/github-repos?refresh=1"
        } else {
            "/api/onboard/github-repos"
        };
        let req = self.build_request(Method::GET, path)?;
        let resp = req.timeout(Duration::from_secs(120)).send().await?;
        parse_json_response(resp).await
    }

    pub async fn fetch_onboard_asana_projects(
        &self,
        refresh: bool,
    ) -> Result<OnboardAsanaProjectsResponse, CoreError> {
        let path = if refresh {
            "/api/onboard/asana-projects?refresh=1"
        } else {
            "/api/onboard/asana-projects"
        };
        let req = self.build_request(Method::GET, path)?;
        let resp = req.timeout(Duration::from_secs(60)).send().await?;
        parse_json_response(resp).await
    }

    pub async fn check_onboard_path(
        &self,
        req: &OnboardCheckPathRequest,
    ) -> Result<OnboardPathCheck, CoreError> {
        self.post_json("/api/onboard/check-path", req).await
    }

    pub async fn start_onboard_clone(
        &self,
        req: &OnboardCloneRequest,
    ) -> Result<OnboardCloneJob, CoreError> {
        self.post_json("/api/onboard/clone", req).await
    }

    pub async fn fetch_onboard_clone(&self, id: i64) -> Result<OnboardCloneJob, CoreError> {
        let id_str = id.to_string();
        let path = format_query_path("/api/onboard/clone", &[("id", &id_str)])?;
        self.get_json(&path).await
    }

    pub async fn create_onboard_repo(
        &self,
        req: &OnboardCreateRepoRequest,
    ) -> Result<OnboardCreateRepoResponse, CoreError> {
        let http_req = self
            .build_request(Method::POST, "/api/onboard/create-repo")?
            .json(req);
        let resp = http_req.timeout(Duration::from_secs(120)).send().await?;
        parse_json_response(resp).await
    }

    // ------------------------------------------------------------ Global Chat (/api/global-chat/*)

    pub async fn fetch_global_chat_conversations(
        &self,
    ) -> Result<GlobalChatConversationsResponse, CoreError> {
        self.get_json("/api/global-chat/conversations").await
    }

    pub async fn fetch_global_chat_main(&self) -> Result<GlobalChatMainResponse, CoreError> {
        self.get_json("/api/global-chat/main").await
    }

    pub async fn fetch_global_chat_messages(
        &self,
        conversation_id: &str,
    ) -> Result<GlobalChatMessagesResponse, CoreError> {
        let path = format_query_path("/api/global-chat/messages", &[("id", conversation_id)])?;
        self.get_json(&path).await
    }

    pub async fn create_global_chat(
        &self,
        title: Option<&str>,
    ) -> Result<GlobalChatNewResponse, CoreError> {
        let body = match title.map(str::trim).filter(|s| !s.is_empty()) {
            Some(t) => json!({ "title": t }),
            None => json!({}),
        };
        self.post_json("/api/global-chat/new", &body).await
    }

    pub async fn send_global_chat_message(
        &self,
        conversation_id: &str,
        text: &str,
    ) -> Result<GlobalChatSendResponse, CoreError> {
        self.send_global_chat_message_with_files(conversation_id, text, &[])
            .await
    }

    pub async fn send_global_chat_message_with_files(
        &self,
        conversation_id: &str,
        text: &str,
        files: &[ChatSendFile],
    ) -> Result<GlobalChatSendResponse, CoreError> {
        let mut body = json!({ "id": conversation_id, "text": text });
        if !files.is_empty() {
            body["files"] = serde_json::to_value(files)?;
        }
        self.post_json("/api/global-chat/send", &body).await
    }

    pub async fn reset_global_chat(
        &self,
        conversation_id: &str,
        reason: Option<&str>,
    ) -> Result<GlobalChatResetResponse, CoreError> {
        let mut body = json!({ "id": conversation_id });
        if let Some(r) = reason.map(str::trim).filter(|s| !s.is_empty()) {
            body["reason"] = Value::String(r.to_string());
        }
        self.post_json("/api/global-chat/reset", &body).await
    }

    pub async fn issue_global_chat_file_token(
        &self,
        conversation_id: &str,
        name: &str,
    ) -> Result<FileTokenResponse, CoreError> {
        self.post_json(
            "/api/global-chat/file-token",
            &json!({ "id": conversation_id, "name": name }),
        )
        .await
    }

    pub fn global_chat_file_path(conversation_id: &str, name: &str) -> Result<String, CoreError> {
        format_query_path(
            "/api/global-chat/file",
            &[("id", conversation_id), ("name", name)],
        )
    }

    pub fn global_chat_file_url(
        &self,
        conversation_id: &str,
        name: &str,
    ) -> Result<String, CoreError> {
        let path = Self::global_chat_file_path(conversation_id, name)?;
        Ok(self.resolve_url(&path))
    }

    pub async fn stop_global_chat(
        &self,
        conversation_id: &str,
    ) -> Result<GlobalChatChatResponse, CoreError> {
        self.post_json("/api/global-chat/stop", &json!({ "id": conversation_id }))
            .await
    }

    pub async fn rename_global_chat(
        &self,
        conversation_id: &str,
        title: &str,
    ) -> Result<GlobalChatChatResponse, CoreError> {
        self.post_json(
            "/api/global-chat/rename",
            &json!({ "id": conversation_id, "title": title }),
        )
        .await
    }

    pub async fn delete_global_chat(
        &self,
        conversation_id: &str,
    ) -> Result<GlobalChatDeleteResponse, CoreError> {
        self.post_json("/api/global-chat/delete", &json!({ "id": conversation_id }))
            .await
    }

    pub async fn connect_global_chat_stream(
        &self,
        conversation_id: &str,
        turn: Option<i64>,
    ) -> Result<GlobalChatStream, CoreError> {
        let mut params: Vec<(&str, String)> = vec![("id", conversation_id.to_string())];
        if let Some(turn) = turn.filter(|t| *t > 0) {
            params.push(("turn", turn.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/global-chat/stream", &pairs)?;
        Ok(GlobalChatStream::new(self.open_sse(&path).await?))
    }

    pub async fn export_config(&self) -> Result<Value, CoreError> {
        self.get_json("/api/config/export").await
    }

    pub async fn import_config(
        &self,
        doc: Value,
        dry_run: bool,
    ) -> Result<ConfigSaveResponse, CoreError> {
        let body = if dry_run {
            json!({ "doc": doc, "dry_run": true })
        } else {
            json!({ "doc": doc })
        };
        self.post_config_json("/api/config/import", &body).await
    }

    pub async fn fetch_agent_models(&self, refresh: bool) -> Result<AgentModelsState, CoreError> {
        let path = if refresh {
            "/api/config/agent-models?refresh=1"
        } else {
            "/api/config/agent-models"
        };
        self.get_json(path).await
    }

    pub async fn fetch_repo_info(&self, repo: &str) -> Result<ConfigRepoInfo, CoreError> {
        let path = format_query_path("/api/config/repo-info", &[("repo", repo)])?;
        self.get_json(&path).await
    }

    pub async fn start_repo_check_run(&self, repo: &str) -> Result<Value, CoreError> {
        self.post_config_json("/api/config/check-run", &json!({ "repo": repo }))
            .await
    }

    pub async fn fetch_repo_check_log(
        &self,
        run_id: i64,
        name: Option<&str>,
    ) -> Result<String, CoreError> {
        let run_str = run_id.to_string();
        let mut params = vec![("run", run_str.as_str())];
        if let Some(check_name) = name.filter(|s| !s.is_empty()) {
            params.push(("name", check_name));
        }
        let path = format_query_path("/api/config/check-log", &params)?;
        let val: Value = self.get_json(&path).await?;
        Ok(val
            .get("log")
            .and_then(Value::as_str)
            .unwrap_or("(로그 없음)")
            .to_string())
    }

    pub async fn fetch_agent_instruction_files(
        &self,
        repo: Option<&str>,
    ) -> Result<Vec<String>, CoreError> {
        let path = match repo.filter(|r| !r.is_empty()) {
            Some(r) => format_query_path("/api/config/agent-instruction-file", &[("repo", r)])?,
            None => "/api/config/agent-instruction-file".to_string(),
        };
        let val: Value = self.get_json(&path).await?;
        Ok(val
            .get("files")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default())
    }

    pub async fn fetch_agent_instruction_file(
        &self,
        repo: Option<&str>,
        file: &str,
    ) -> Result<AgentInstructionFileResponse, CoreError> {
        let mut params = Vec::new();
        if let Some(r) = repo.filter(|r| !r.is_empty()) {
            params.push(("repo", r));
        }
        params.push(("file", file));
        let path = format_query_path("/api/config/agent-instruction-file", &params)?;
        self.get_json(&path).await
    }

    pub async fn save_agent_instruction_file(
        &self,
        repo: Option<&str>,
        file: &str,
        content: &str,
        revision: &str,
    ) -> Result<AgentInstructionFileResponse, CoreError> {
        let mut body = json!({
            "file": file,
            "content": content,
            "revision": revision,
        });
        if let Some(r) = repo.filter(|r| !r.is_empty()) {
            body["repo"] = json!(r);
        }
        self.post_config_json("/api/config/agent-instruction-file", &body)
            .await
    }

    pub async fn set_gardener_global_enabled(&self, enabled: bool) -> Result<Value, CoreError> {
        self.post_config("global", json!({ "garden": { "enabled": enabled } }))
            .await
    }

    // ------------------------------------------------------------ Agent Accounts, Skills & MCP

    pub async fn fetch_agent_accounts(&self, refresh: bool) -> Result<AgentAccounts, CoreError> {
        let path = if refresh {
            "/api/agents/accounts?refresh=1"
        } else {
            "/api/agents/accounts"
        };
        self.get_json(path).await
    }

    pub async fn start_agent_login(&self, tool: &str) -> Result<AgentLoginState, CoreError> {
        self.post_json(&format!("/api/agents/{tool}/login"), &json!({}))
            .await
    }

    pub async fn poll_agent_login(&self, tool: &str) -> Result<AgentLoginState, CoreError> {
        self.get_json(&format!("/api/agents/{tool}/login")).await
    }

    pub async fn cancel_agent_login(&self, tool: &str) -> Result<OkResponse, CoreError> {
        self.post_json(&format!("/api/agents/{tool}/login/cancel"), &json!({}))
            .await
    }

    pub async fn submit_agent_login_code(
        &self,
        tool: &str,
        code: &str,
    ) -> Result<OkResponse, CoreError> {
        self.post_json(
            &format!("/api/agents/{tool}/login/code"),
            &json!({ "code": code }),
        )
        .await
    }

    pub async fn save_agent_token(&self, tool: &str, token: &str) -> Result<OkResponse, CoreError> {
        self.post_json(
            &format!("/api/agents/{tool}/token"),
            &json!({ "token": token }),
        )
        .await
    }

    pub async fn save_agent_apikey(&self, tool: &str, key: &str) -> Result<OkResponse, CoreError> {
        self.post_json(
            &format!("/api/agents/{tool}/apikey"),
            &json!({ "key": key }),
        )
        .await
    }

    pub async fn logout_agent(&self, tool: &str) -> Result<OkResponse, CoreError> {
        self.post_json(&format!("/api/agents/{tool}/logout"), &json!({}))
            .await
    }

    pub async fn fetch_skills(
        &self,
        agent: &str,
        repo: Option<&str>,
    ) -> Result<SkillsInventory, CoreError> {
        let mut params = vec![("agent", agent)];
        if let Some(r) = repo.filter(|r| !r.is_empty()) {
            params.push(("repo", r));
        }
        let path = format_query_path("/api/agents/skills", &params)?;
        self.get_json(&path).await
    }

    pub async fn fetch_skill_detail(
        &self,
        agent: &str,
        repo: Option<&str>,
        location: &str,
        name: &str,
        enabled: bool,
    ) -> Result<SkillDetail, CoreError> {
        let enabled_str = enabled.to_string();
        let mut params = vec![
            ("agent", agent),
            ("location", location),
            ("name", name),
            ("enabled", enabled_str.as_str()),
        ];
        if let Some(r) = repo.filter(|r| !r.is_empty()) {
            params.push(("repo", r));
        }
        let path = format_query_path("/api/agents/skills", &params)?;
        self.get_json(&path).await
    }

    pub async fn mutate_skill(&self, req: &SkillActionRequest) -> Result<Value, CoreError> {
        self.post_json("/api/agents/skills", req).await
    }

    pub async fn fetch_mcp_servers(
        &self,
        tool: &str,
        repo: &str,
        claude_local: bool,
    ) -> Result<McpServerList, CoreError> {
        let cl = if claude_local { "1" } else { "0" };
        let path = format_query_path(
            "/api/agents/mcp",
            &[("tool", tool), ("repo", repo), ("claude_local", cl)],
        )?;
        self.get_json(&path).await
    }

    pub async fn mutate_mcp_server(
        &self,
        req: &McpMutationRequest,
    ) -> Result<McpServerList, CoreError> {
        self.post_json("/api/agents/mcp", req).await
    }

    // ------------------------------------------------------------ GitHub / Asana / Notion

    pub async fn fetch_github_status(&self) -> Result<GitHubStatus, CoreError> {
        self.get_json("/api/github/status").await
    }

    pub async fn start_github_device(&self) -> Result<GitHubDevice, CoreError> {
        self.post_json("/api/github/device", &json!({})).await
    }

    pub async fn poll_github_device(&self) -> Result<GitHubDevicePollResult, CoreError> {
        self.post_json("/api/github/device/poll", &json!({})).await
    }

    pub async fn disconnect_github(&self) -> Result<OkResponse, CoreError> {
        self.post_json("/api/github/disconnect", &json!({})).await
    }

    pub async fn fetch_asana_status(&self) -> Result<AsanaStatus, CoreError> {
        self.get_json("/api/asana/status").await
    }

    pub async fn save_asana_token(&self, token: &str) -> Result<OkResponse, CoreError> {
        self.post_json("/api/asana/token", &json!({ "token": token }))
            .await
    }

    pub async fn disconnect_asana(&self) -> Result<OkResponse, CoreError> {
        self.post_json("/api/asana/disconnect", &json!({})).await
    }

    pub async fn fetch_notion_accounts(&self) -> Result<NotionAccounts, CoreError> {
        self.post_json("/api/notion/accounts", &json!({})).await
    }

    pub async fn start_notion_connect(&self) -> Result<NotionConnectResponse, CoreError> {
        self.post_json("/api/notion/connect", &json!({})).await
    }

    pub async fn fetch_notion_sources(
        &self,
        connection_id: &str,
    ) -> Result<Vec<NotionChoice>, CoreError> {
        self.post_json(
            "/api/notion/sources",
            &json!({ "connection_id": connection_id }),
        )
        .await
    }

    pub async fn fetch_notion_people(
        &self,
        connection_id: &str,
    ) -> Result<Vec<NotionChoice>, CoreError> {
        self.post_json(
            "/api/notion/people",
            &json!({ "connection_id": connection_id }),
        )
        .await
    }

    pub async fn fetch_notion_properties(
        &self,
        connection_id: &str,
        data_source_id: &str,
    ) -> Result<Vec<NotionProperty>, CoreError> {
        self.post_json(
            "/api/notion/properties",
            &json!({ "connection_id": connection_id, "data_source_id": data_source_id }),
        )
        .await
    }

    pub async fn fetch_notion_rows(
        &self,
        connection_id: &str,
        data_source_id: &str,
    ) -> Result<Vec<NotionChoice>, CoreError> {
        self.post_json(
            "/api/notion/rows",
            &json!({ "connection_id": connection_id, "data_source_id": data_source_id }),
        )
        .await
    }

    pub async fn preview_notion_tickets(
        &self,
        project_id: &str,
        notion: &NotionFilters,
        repos: &[String],
    ) -> Result<NotionPreview, CoreError> {
        self.post_json(
            "/api/notion/preview",
            &json!({ "project_id": project_id, "notion": notion, "repos": repos }),
        )
        .await
    }

    // ------------------------------------------------------------ Server Update / LAN / Mode

    pub async fn fetch_server_update(
        &self,
        since: Option<u64>,
    ) -> Result<ServerUpdateInfo, CoreError> {
        let path = match since {
            Some(s) => {
                let s_str = s.to_string();
                format_query_path("/api/update", &[("since", s_str.as_str())])?
            }
            None => "/api/update".to_string(),
        };
        self.get_json(&path).await
    }

    pub async fn check_server_update(&self) -> Result<ServerUpdateInfo, CoreError> {
        self.post_json("/api/update/check", &json!({})).await
    }

    pub async fn start_server_update(&self) -> Result<ServerUpdateStartResponse, CoreError> {
        self.post_json("/api/update", &json!({})).await
    }

    pub async fn fetch_lan_status(&self) -> Result<LanStatus, CoreError> {
        self.get_json("/api/lan/status").await
    }

    pub async fn update_lan_share(
        &self,
        enabled: bool,
        org: &str,
    ) -> Result<LanShareResponse, CoreError> {
        self.post_json("/api/lan/share", &json!({ "enabled": enabled, "org": org }))
            .await
    }

    pub async fn delete_lan_session(&self, id: i64) -> Result<OkResponse, CoreError> {
        self.post_json("/api/lan/sessions/delete", &json!({ "id": id }))
            .await
    }

    pub async fn fetch_lan_tunnel(&self) -> Result<TunnelStatus, CoreError> {
        self.get_json("/api/lan/tunnel").await
    }

    pub async fn fetch_mode_info(&self, since: Option<u64>) -> Result<ModeInfo, CoreError> {
        let path = match since {
            Some(s) => {
                let s_str = s.to_string();
                format_query_path("/api/mode", &[("since", s_str.as_str())])?
            }
            None => "/api/mode".to_string(),
        };
        self.get_json(&path).await
    }

    pub async fn preview_mode_switch(
        &self,
        to: &str,
        admins: Option<&str>,
    ) -> Result<ModePreviewResponse, CoreError> {
        let mut body = json!({ "to": to });
        if let Some(a) = admins.map(str::trim).filter(|s| !s.is_empty()) {
            body["admins"] = json!(a);
        }
        self.post_json("/api/mode/preview", &body).await
    }

    pub async fn start_mode_switch(
        &self,
        to: &str,
        admins: Option<&str>,
    ) -> Result<ModeStartResponse, CoreError> {
        let mut body = json!({ "to": to });
        if let Some(a) = admins.map(str::trim).filter(|s| !s.is_empty()) {
            body["admins"] = json!(a);
        }
        self.post_json("/api/mode", &body).await
    }

    // ------------------------------------------------------------ Automations / Routines

    pub async fn fetch_routines(
        &self,
        enabled: Option<bool>,
        project_id: Option<&str>,
    ) -> Result<RoutinesResponse, CoreError> {
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(en) = enabled {
            params.push(("enabled", en.to_string()));
        }
        if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("project_id", pid.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/routines", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn fetch_routine_detail(
        &self,
        id: &str,
        limit: Option<u32>,
    ) -> Result<RoutineDetailResponse, CoreError> {
        let mut params: Vec<(&str, String)> = vec![("id", id.to_string())];
        if let Some(lim) = limit {
            params.push(("limit", lim.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/routines/detail", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn create_routine(
        &self,
        payload: &RoutineCreatePayload,
    ) -> Result<RoutineCreateResponse, CoreError> {
        self.post_json("/api/routines", payload).await
    }

    pub async fn update_routine(
        &self,
        payload: &RoutineUpdatePayload,
    ) -> Result<RoutineMutationResponse, CoreError> {
        self.post_json("/api/routines/update", payload).await
    }

    pub async fn toggle_routine(
        &self,
        id: &str,
        enabled: Option<bool>,
    ) -> Result<RoutineMutationResponse, CoreError> {
        let body = match enabled {
            Some(en) => json!({ "id": id, "enabled": en }),
            None => json!({ "id": id }),
        };
        self.post_json("/api/routines/toggle", &body).await
    }

    pub async fn delete_routine(&self, id: &str) -> Result<RoutineDeleteResponse, CoreError> {
        self.post_json("/api/routines/delete", &json!({ "id": id }))
            .await
    }

    pub async fn run_routine_now(&self, id: &str) -> Result<RoutineRunNowResponse, CoreError> {
        self.post_json("/api/routines/run", &json!({ "id": id }))
            .await
    }

    pub async fn fetch_routine_runs(
        &self,
        routine_id: Option<&str>,
        status: Option<&str>,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<RoutineRunsResponse, CoreError> {
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(rid) = routine_id.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("routine_id", rid.to_string()));
        }
        if let Some(st) = status.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("status", st.to_string()));
        }
        if let Some(lim) = limit {
            params.push(("limit", lim.to_string()));
        }
        if let Some(off) = offset {
            params.push(("offset", off.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/routines/runs", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn fetch_routine_run_detail(
        &self,
        id: i64,
        tail_bytes: Option<u64>,
    ) -> Result<RoutineRunDetailResponse, CoreError> {
        let mut params: Vec<(&str, String)> = vec![("id", id.to_string())];
        if let Some(tb) = tail_bytes {
            params.push(("tail_bytes", tb.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/routines/run-detail", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn stop_routine_run(&self, id: i64) -> Result<RoutineRunStopResponse, CoreError> {
        self.post_json("/api/routines/run-stop", &json!({ "id": id }))
            .await
    }

    pub async fn create_routine_builder(
        &self,
        routine_id: Option<&str>,
    ) -> Result<RoutineBuilderCreateResponse, CoreError> {
        let body = match routine_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(rid) => json!({ "routine_id": rid }),
            None => json!({}),
        };
        self.post_json("/api/routines/builder/create", &body).await
    }

    pub async fn fetch_routine_builder_messages(
        &self,
        id: &str,
    ) -> Result<RoutineBuilderMessagesResponse, CoreError> {
        let path = format_query_path("/api/routines/builder/messages", &[("id", id)])?;
        self.get_json(&path).await
    }

    pub async fn send_routine_builder_message(
        &self,
        id: &str,
        text: &str,
    ) -> Result<RoutineBuilderSendResponse, CoreError> {
        self.post_json("/api/routines/builder/send", &json!({ "id": id, "text": text }))
            .await
    }

    pub async fn stop_routine_builder(
        &self,
        id: &str,
    ) -> Result<RoutineBuilderStopResponse, CoreError> {
        self.post_json("/api/routines/builder/stop", &json!({ "id": id }))
            .await
    }

    pub async fn apply_routine_builder(
        &self,
        id: &str,
        overrides: Option<&RoutineDraft>,
        run_now: bool,
    ) -> Result<RoutineBuilderApplyResponse, CoreError> {
        let mut body = serde_json::Map::new();
        body.insert("id".to_string(), json!(id));
        body.insert("run_now".to_string(), json!(run_now));
        if let Some(ov) = overrides {
            body.insert("overrides".to_string(), serde_json::to_value(ov)?);
        }
        self.post_json("/api/routines/builder/apply", &Value::Object(body))
            .await
    }

    // ------------------------------------------------------------ Codebase Gardener

    pub async fn fetch_gardener_overview(
        &self,
        repo: Option<&str>,
        status: Option<&str>,
        limit: Option<u32>,
    ) -> Result<GardenerOverviewResponse, CoreError> {
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(r) = repo.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("repo", r.to_string()));
        }
        if let Some(st) = status.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("status", st.to_string()));
        }
        if let Some(lim) = limit {
            params.push(("limit", lim.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/gardener", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn fetch_gardener_runs(
        &self,
        repo: Option<&str>,
        status: Option<&str>,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<GardenerRunsResponse, CoreError> {
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(r) = repo.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("repo", r.to_string()));
        }
        if let Some(st) = status.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("status", st.to_string()));
        }
        if let Some(lim) = limit {
            params.push(("limit", lim.to_string()));
        }
        if let Some(off) = offset {
            params.push(("offset", off.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/gardener/runs", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn fetch_gardener_run_log(
        &self,
        id: i64,
        tail_bytes: Option<u64>,
    ) -> Result<GardenerRunLogResponse, CoreError> {
        let mut params: Vec<(&str, String)> = vec![("id", id.to_string())];
        if let Some(tb) = tail_bytes {
            params.push(("tail_bytes", tb.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/gardener/run-log", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn fetch_gardener_findings(
        &self,
        repo: Option<&str>,
        status: Option<&str>,
        category: Option<&str>,
        limit: Option<u32>,
    ) -> Result<GardenerFindingsResponse, CoreError> {
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(r) = repo.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("repo", r.to_string()));
        }
        if let Some(st) = status.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("status", st.to_string()));
        }
        if let Some(cat) = category.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("category", cat.to_string()));
        }
        if let Some(lim) = limit {
            params.push(("limit", lim.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/gardener/findings", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn update_gardener_findings(
        &self,
        ids: &[i64],
        status: ReviewFindingStatus,
        encoded_by: Option<&str>,
    ) -> Result<GardenerFindingsUpdateResponse, CoreError> {
        let mut body = serde_json::Map::new();
        body.insert("ids".to_string(), json!(ids));
        body.insert("status".to_string(), json!(status.as_str()));
        if let Some(enc) = encoded_by {
            body.insert("encoded_by".to_string(), json!(enc));
        }
        self.post_json("/api/gardener/findings/update", &Value::Object(body))
            .await
    }

    pub async fn trigger_gardener_run(
        &self,
        repo: &str,
        force: bool,
    ) -> Result<GardenerRunTriggerResponse, CoreError> {
        self.post_json("/api/gardener/run", &json!({ "repo": repo, "force": force }))
            .await
    }

    pub async fn trigger_gardener_prose_audit(
        &self,
        repo: &str,
        force: bool,
    ) -> Result<GardenerProseAuditResponse, CoreError> {
        let body = if force {
            json!({ "repo": repo, "force": true })
        } else {
            json!({ "repo": repo })
        };
        self.post_json("/api/gardener/prose-audit", &body).await
    }

    pub async fn approve_gardener_proposal(
        &self,
        id: i64,
    ) -> Result<GardenerProposalApproveResponse, CoreError> {
        self.post_json("/api/gardener/proposals/approve", &json!({ "id": id }))
            .await
    }

    pub async fn dismiss_gardener_proposal(
        &self,
        id: i64,
        reason: &str,
        mark_findings_wontfix: bool,
    ) -> Result<GardenerProposalDismissResponse, CoreError> {
        let mut body = serde_json::Map::new();
        body.insert("id".to_string(), json!(id));
        body.insert("reason".to_string(), json!(reason));
        if mark_findings_wontfix {
            body.insert("mark_findings_wontfix".to_string(), json!(true));
        }
        self.post_json("/api/gardener/proposals/dismiss", &Value::Object(body))
            .await
    }

    // ------------------------------------------------------------ SSE Streams

    async fn open_sse(&self, path: &str) -> Result<SseStream, CoreError> {
        let resp = self
            .build_request(Method::GET, path)?
            .header(ACCEPT, "text/event-stream")
            .header(CACHE_CONTROL, "no-cache")
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(api_error_from_body(status, &body));
        }
        Ok(SseStream::from_response(resp))
    }

    // ------------------------------------------------------------ Monitoring, Office & Help

    pub async fn fetch_metrics(
        &self,
        granularity: Option<&str>,
        marker: Option<i64>,
        days: Option<i64>,
    ) -> Result<MetricsReport, CoreError> {
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(g) = granularity.filter(|s| !s.is_empty()) {
            params.push(("granularity", g.to_string()));
        }
        if let Some(m) = marker {
            params.push(("marker", m.to_string()));
        }
        if let Some(d) = days {
            params.push(("days", d.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/metrics", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn create_metric_marker(&self, label: &str) -> Result<MetricMarker, CoreError> {
        let req = MetricMarkRequest {
            label: label.to_string(),
        };
        self.post_json("/api/metrics/mark", &req).await
    }

    pub async fn fetch_chat_compactions(
        &self,
        days: &str,
    ) -> Result<ChatCompactionsResponse, CoreError> {
        let path = format_query_path("/api/chat/compactions", &[("days", days)])?;
        self.get_json(&path).await
    }

    // ------------------------------------------------------------ Model Eval (/api/model-eval/*)

    pub async fn get_themes(&self) -> Result<ThemeList, CoreError> {
        self.get_json("/api/themes").await
    }

    pub async fn get_model_eval_live(
        &self,
        role: ModelEvalRole,
        days: ModelEvalDays,
    ) -> Result<ModelEvalLiveResponse, CoreError> {
        let days_str = days.as_query_param();
        let path = format_query_path(
            "/api/model-eval/live",
            &[("role", role.as_str()), ("days", &days_str)],
        )?;
        self.get_json(&path).await
    }

    pub async fn get_model_eval_suites(&self) -> Result<ModelEvalSuitesResponse, CoreError> {
        self.get_json("/api/model-eval/suites").await
    }

    pub async fn get_model_eval_runs(&self) -> Result<ModelEvalRunsResponse, CoreError> {
        self.get_json("/api/model-eval/runs").await
    }

    pub async fn get_model_eval_run(&self, id: i64) -> Result<ModelEvalRunDetail, CoreError> {
        let id_str = id.to_string();
        let path = format_query_path("/api/model-eval/run", &[("id", &id_str)])?;
        self.get_json(&path).await
    }

    pub async fn start_model_eval_run(
        &self,
        req: &ModelEvalStartRequest,
    ) -> Result<ModelEvalStartResponse, CoreError> {
        self.post_json("/api/model-eval/run", req).await
    }

    pub async fn stop_model_eval_run(&self, id: i64) -> Result<ModelEvalStopResponse, CoreError> {
        let req = ModelEvalStopRequest { id };
        self.post_json("/api/model-eval/stop", &req).await
    }

    pub async fn fetch_events(&self) -> Result<EventsResponse, CoreError> {
        self.get_json("/api/events").await
    }

    pub async fn fetch_tick_automations(&self) -> Result<TickAutomationsResponse, CoreError> {
        self.get_json("/api/automations").await
    }

    pub async fn fetch_system_automations(&self) -> Result<SystemJobsResponse, CoreError> {
        self.get_json("/api/system-automations").await
    }

    pub async fn fetch_system_automation_log(
        &self,
        id: &str,
        index: usize,
    ) -> Result<SystemJobLog, CoreError> {
        let idx = index.to_string();
        let path = format_query_path("/api/system-automations/log", &[("id", id), ("i", &idx)])?;
        self.get_json(&path).await
    }

    pub async fn fetch_config_history(
        &self,
        scope: Option<&str>,
        limit: Option<usize>,
    ) -> Result<ConfigHistoryResponse, CoreError> {
        let mut params: Vec<(&str, String)> = Vec::new();
        if let Some(s) = scope.filter(|s| !s.is_empty()) {
            params.push(("scope", s.to_string()));
        }
        if let Some(l) = limit {
            params.push(("limit", l.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/config/history", &pairs)?;
        self.get_json(&path).await
    }

    pub async fn fetch_guide(&self) -> Result<GuideResponse, CoreError> {
        self.get_json("/api/guide").await
    }

    pub async fn connect_dashboard_stream(&self) -> Result<DashboardStream, CoreError> {
        Ok(DashboardStream::new(self.open_sse("/api/stream").await?))
    }

    pub async fn connect_chat_stream(
        &self,
        conversation_id: &str,
        turn: Option<i64>,
    ) -> Result<ChatStream, CoreError> {
        let mut params: Vec<(&str, String)> = vec![("id", conversation_id.to_string())];
        if let Some(turn) = turn.filter(|t| *t > 0) {
            params.push(("turn", turn.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/chat/stream", &pairs)?;
        Ok(ChatStream::new(self.open_sse(&path).await?))
    }

    pub async fn connect_btw_stream(
        &self,
        thread_id: &str,
        message_id: Option<i64>,
    ) -> Result<ChatBtwStream, CoreError> {
        let mut params: Vec<(&str, String)> = vec![("thread_id", thread_id.to_string())];
        if let Some(mid) = message_id.filter(|m| *m > 0) {
            params.push(("message_id", mid.to_string()));
        }
        let pairs: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let path = format_query_path("/api/chat/btw/stream", &pairs)?;
        Ok(ChatBtwStream::new(self.open_sse(&path).await?))
    }

    pub async fn fetch_runs_activity(
        &self,
        ticket_gid: Option<&str>,
    ) -> Result<crate::types::RunsActivityMap, CoreError> {
        let path = match ticket_gid.map(str::trim).filter(|s| !s.is_empty()) {
            Some(gid) => format_query_path("/api/runs/activity", &[("ticket", gid)])?,
            None => "/api/runs/activity".to_string(),
        };
        self.get_json(&path).await
    }

    pub async fn connect_run_stream(&self, run_id: i64) -> Result<RunStream, CoreError> {
        if run_id <= 0 {
            return Err(CoreError::Api {
                status: 400,
                message: "잘못된 run_id예요".to_string(),
            });
        }
        let id_str = run_id.to_string();
        let path = format_query_path("/api/runs/stream", &[("run_id", id_str.as_str())])?;
        Ok(RunStream::new(self.open_sse(&path).await?))
    }
}

fn extract_origin(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url).ok()?;
    let origin = parsed.origin();
    if origin.is_tuple() {
        Some(origin.ascii_serialization())
    } else {
        None
    }
}

fn format_query_path(path: &str, params: &[(&str, &str)]) -> Result<String, CoreError> {
    let mut url = Url::parse(&format!("http://placeholder.invalid{path}"))
        .map_err(|e| CoreError::InvalidUrl(e.to_string()))?;
    {
        let mut pairs = url.query_pairs_mut();
        for (k, v) in params {
            pairs.append_pair(k, v);
        }
    }
    Ok(match url.query() {
        Some(q) => format!("{path}?{q}"),
        None => path.to_string(),
    })
}

async fn parse_json_response<T: DeserializeOwned>(resp: Response) -> Result<T, CoreError> {
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        return Err(api_error_from_body(status, &body));
    }
    Ok(serde_json::from_str(&body)?)
}

fn api_error_from_body(status: StatusCode, body: &str) -> CoreError {
    let parsed_message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
        .filter(|s| !s.trim().is_empty());
    let message = parsed_message.unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
    if status == StatusCode::UNAUTHORIZED {
        CoreError::Unauthorized { message }
    } else {
        CoreError::Api {
            status: status.as_u16(),
            message,
        }
    }
}
