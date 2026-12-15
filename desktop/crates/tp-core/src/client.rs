use crate::capabilities::{
    CapabilityReport, EvaluateCapabilitiesOptions, evaluate_server_capabilities,
};
use crate::error::CoreError;
use crate::profile::{ApiClientConfig, is_loopback_url, normalize_profile_url};
use crate::sse::{ChatStream, DashboardStream, SseStream};
use crate::types::{
    ApproveRequest, AssignRequest, ChatMessagesResponse, ChatNewResponse, ChatReadAllRequest,
    ChatSendFile, ChatSendResponse, CheckOverrideRequest, ConversationsResponse, DashboardState,
    DeployRequest, DevCheck, DevConflict, DevServer, DevStartRequest, DevStartResponse,
    DeviceLoginPollResult, DeviceLoginStart, DropRequest, ExternalMilestoneSubtask,
    FileTokenResponse, InboxResponse, LanMe, LanMeOutcome, MilestoneDoneRequest,
    NotificationPriority, OkResponse, ProjectsResponse, ReplyRequest, ReviewsResponse, ServerMeta,
    ServerMetaProbe, SkipRequest, TicketHistoryDetail,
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

    pub async fn fetch_messages(
        &self,
        conversation_id: &str,
    ) -> Result<ChatMessagesResponse, CoreError> {
        let path = format_query_path("/api/chat/messages", &[("id", conversation_id)])?;
        self.get_json(&path).await
    }

    pub async fn create_conversation(
        &self,
        project: &str,
        repo: Option<&str>,
    ) -> Result<ChatNewResponse, CoreError> {
        let mut body = json!({ "project": project });
        if let Some(repo) = repo.map(str::trim).filter(|s| !s.is_empty()) {
            body["repo"] = Value::String(repo.to_string());
        }
        self.post_json("/api/chat/new", &body).await
    }

    pub async fn send_chat_message(
        &self,
        conversation_id: &str,
        text: &str,
        files: &[ChatSendFile],
    ) -> Result<ChatSendResponse, CoreError> {
        self.post_json(
            "/api/chat/send",
            &json!({
                "id": conversation_id,
                "text": text,
                "files": files,
            }),
        )
        .await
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
