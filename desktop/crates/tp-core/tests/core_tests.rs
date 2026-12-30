use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tp_core::{
    AGENT_ROLE_CHAT, ActiveProfileSession, ActiveProfileStreamEvent, AgentConf, AgentModel,
    AgentModelsState, ApiClientConfig, ApproveRequest, ChatDraftKey, ChatDraftStore,
    ChatEffectiveAgent, ChatLiveTurn, ChatReadAllItem, ChatReadAllRequest, ChatSendFile,
    ChatStreamConnection, ChatStreamEvent, ChatToolStatus, CompatibilityStatus, CoreError,
    DEFAULT_UI_SCALE_PERCENT, DashboardStreamEvent, DeployRequest, DeviceLoginPollResult,
    EvaluateCapabilitiesOptions, FileConfigBackend, FileTokenStore, GlobalChatConversation,
    GlobalChatMessagesResponse, GlobalChatStreamEvent, GlobalConf, InboxDestination, InboxFilter,
    InboxNotification, InboxPriorityFilter, InboxResponse, InboxScope, InboxTarget, LanMeOutcome,
    MAX_UI_SCALE_PERCENT, MIN_UI_SCALE_PERCENT, MemoryConfigBackend, MemoryTokenStore,
    MultiInboxHub, MultiInboxProfileInput, NotificationPriority, ProfileColor,
    ProfileConnectionStatus, ProfileInboxBadge, ProfileInboxState, ProfileStore, ReplyRequest,
    ServerMeta, ServerMetaProbe, ServerProfile, SseParser, TokenStore, TpClient,
    UpsertProfileInput, apply_done_to_global_thread, apply_global_stream_event_to_live_turn,
    build_compatibility_dismiss_key, chat_agent_select_effort, chat_agent_select_model,
    chat_agent_select_tool, compare_versions, evaluate_server_capabilities, is_loopback_url,
    mark_inbox_target_read, mark_multi_profile_all_read, mark_multi_profile_info_read,
    merge_multi_profile_inbox, merge_scoped_inbox, normalize_profile_url, normalize_theme_id,
    normalize_ui_scale_percent, notification_kind_label, parse_global_chat_event, parse_semver,
    plan_open_inbox_item, profile_web_url, resolve_inbox_destination,
    resolve_notification_priority, sanitize_inbox_href, step_ui_scale_down, step_ui_scale_up,
    summarize_profile_inbox, summarize_profile_switcher,
};

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

#[derive(Debug, Clone)]
enum MockReply {
    Json {
        status: u16,
        body: String,
    },
    Raw {
        status: u16,
        content_type: String,
        chunks: Vec<Vec<u8>>,
    },
}

impl MockReply {
    fn json(status: u16, val: serde_json::Value) -> Self {
        Self::Json {
            status,
            body: val.to_string(),
        }
    }

    fn sse(chunks: Vec<&[u8]>) -> Self {
        Self::Raw {
            status: 200,
            content_type: "text/event-stream; charset=utf-8".to_string(),
            chunks: chunks.into_iter().map(|c| c.to_vec()).collect(),
        }
    }
}

async fn spawn_mock_server<F>(
    handler: F,
) -> (
    String,
    Arc<Mutex<Vec<RecordedRequest>>>,
    tokio::task::JoinHandle<()>,
)
where
    F: Fn(&RecordedRequest) -> MockReply + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = recorded.clone();
    let handler = Arc::new(handler);

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let recorded = recorded_clone.clone();
            let handler = handler.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let header_end;
                loop {
                    let n = match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = pos + 4;
                        break;
                    }
                }

                let header_str = String::from_utf8_lossy(&buf[..header_end]);
                let mut lines = header_str.split("\r\n");
                let request_line = lines.next().unwrap_or("");
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();

                let mut headers = HashMap::new();
                let mut content_length = 0usize;
                for line in lines {
                    if line.is_empty() {
                        continue;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        let kl = k.trim().to_ascii_lowercase();
                        let val = v.trim().to_string();
                        if kl == "content-length" {
                            content_length = val.parse().unwrap_or(0);
                        }
                        headers.insert(kl, val);
                    }
                }

                while buf.len() < header_end + content_length {
                    let n = match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                }
                let body = String::from_utf8_lossy(
                    &buf[header_end..(header_end + content_length).min(buf.len())],
                )
                .to_string();

                let req = RecordedRequest {
                    method,
                    path,
                    headers,
                    body,
                };
                recorded.lock().expect("lock").push(req.clone());

                let reply = handler(&req);
                match reply {
                    MockReply::Json { status, body } => {
                        let reason = match status {
                            200 => "OK",
                            401 => "Unauthorized",
                            404 => "Not Found",
                            409 => "Conflict",
                            500 => "Internal Server Error",
                            _ => "OK",
                        };
                        let resp = format!(
                            "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    }
                    MockReply::Raw {
                        status,
                        content_type,
                        chunks,
                    } => {
                        let head = format!(
                            "HTTP/1.1 {status} OK\r\nContent-Type: {content_type}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n"
                        );
                        if socket.write_all(head.as_bytes()).await.is_err() {
                            return;
                        }
                        for chunk in chunks {
                            if socket.write_all(&chunk).await.is_err() {
                                return;
                            }
                            let _ = socket.flush().await;
                            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                        }
                    }
                }
            });
        }
    });

    (format!("http://{addr}"), recorded, handle)
}

#[test]
fn profile_url_normalization_and_loopback_detection() {
    assert_eq!(
        normalize_profile_url(" http://127.0.0.1:43032/ ").unwrap(),
        "http://127.0.0.1:43032"
    );
    assert_eq!(
        normalize_profile_url("https://tp.example.com/sub/").unwrap(),
        "https://tp.example.com/sub"
    );
    assert_eq!(
        normalize_profile_url("http://192.168.1.42:3032").unwrap(),
        "http://192.168.1.42:3032"
    );
    assert!(normalize_profile_url("").is_err());
    assert!(normalize_profile_url("ftp://example.com").is_err());
    assert!(normalize_profile_url("https://user:pass@example.com").is_err());

    assert!(is_loopback_url("http://127.0.0.1:43032"));
    assert!(is_loopback_url("http://localhost:3032"));
    assert!(is_loopback_url("http://[::1]:3032"));
    assert!(!is_loopback_url("http://192.168.1.42:3032"));
    assert!(!is_loopback_url("https://tp.example.com"));
}

#[test]
fn profile_store_crud_switching_and_secret_separation() {
    let config = Arc::new(MemoryConfigBackend::new());
    let tokens = Arc::new(MemoryTokenStore::new());
    let store = ProfileStore::open(config.clone(), tokens.clone()).expect("open");

    let local = store
        .upsert(UpsertProfileInput {
            id: Some("local".to_string()),
            name: "로컬 서버".to_string(),
            url: "http://127.0.0.1:43032/".to_string(),
            color: ProfileColor::Primary,
            token: None,
            login: None,
            meta: None,
            meta_legacy: None,
        })
        .expect("upsert local");
    assert_eq!(local.url, "http://127.0.0.1:43032");
    assert_eq!(store.active_profile_id().as_deref(), Some("local"));

    let remote = store
        .upsert(UpsertProfileInput {
            id: None,
            name: "오피스".to_string(),
            url: "https://office.example.com/".to_string(),
            color: ProfileColor::Info,
            token: Some("tok-office-secret-123".to_string()),
            login: Some("alice".to_string()),
            meta: None,
            meta_legacy: None,
        })
        .expect("upsert remote");
    assert!(remote.id.starts_with("srv-"));

    // Tokens must NEVER be serialized into profile JSON config.
    let persisted = config.snapshot().expect("persisted json");
    assert!(!persisted.contains("tok-office-secret-123"));
    assert_eq!(
        tokens.get(&remote.id).expect("get token").as_deref(),
        Some("tok-office-secret-123")
    );

    // Switch active profile and verify client config uses its token.
    store.set_active(&remote.id).expect("set active");
    let cfg = store.active_client_config().expect("cfg").expect("some");
    assert_eq!(cfg.base_url, "https://office.example.com");
    assert_eq!(cfg.token.as_deref(), Some("tok-office-secret-123"));

    // Changing URL clears stale auth/token/meta unless explicitly supplied.
    let updated = store
        .upsert(UpsertProfileInput {
            id: Some(remote.id.clone()),
            name: "오피스 변경".to_string(),
            url: "https://office-v2.example.com".to_string(),
            color: ProfileColor::Success,
            token: None,
            login: None,
            meta: None,
            meta_legacy: None,
        })
        .expect("update url");
    assert_eq!(updated.login, None);
    assert_eq!(tokens.get(&remote.id).expect("get"), None);

    // Update auth & meta, then delete active profile -> falls back to remaining profile.
    store
        .update_auth(&remote.id, Some("tok-new-456"), Some("bob"))
        .expect("update auth");
    assert_eq!(
        store.token(&remote.id).expect("token").as_deref(),
        Some("tok-new-456")
    );
    assert!(store.delete(&remote.id).expect("delete"));
    assert_eq!(store.token(&remote.id).expect("token deleted"), None);
    assert_eq!(store.active_profile_id().as_deref(), Some("local"));
}

#[test]
fn file_config_and_file_token_store_round_trip() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("tp-core-test-{nanos}"));
    let cfg_path = dir.join("profiles.json");
    let tok_path = dir.join("tokens.json");

    {
        let store = ProfileStore::open(
            Arc::new(FileConfigBackend::new(&cfg_path)),
            Arc::new(FileTokenStore::new(&tok_path)),
        )
        .expect("open file store");
        store
            .upsert(UpsertProfileInput {
                id: Some("p1".to_string()),
                name: "LAN".to_string(),
                url: "http://192.168.10.20:3032".to_string(),
                color: ProfileColor::Warning,
                token: Some("tok-lan-789".to_string()),
                login: Some("alice".to_string()),
                meta: None,
                meta_legacy: None,
            })
            .expect("upsert");
    }

    let reopened = ProfileStore::open(
        Arc::new(FileConfigBackend::new(&cfg_path)),
        Arc::new(FileTokenStore::new(&tok_path)),
    )
    .expect("reopen");
    assert_eq!(reopened.profiles().len(), 1);
    assert_eq!(
        reopened.token("p1").expect("tok").as_deref(),
        Some("tok-lan-789")
    );
    let raw_cfg = std::fs::read_to_string(&cfg_path).expect("read cfg");
    assert!(!raw_cfg.contains("tok-lan-789"));

    // Updating an existing profile must cleanly overwrite profiles.json (atomic replace on Unix & Windows).
    reopened
        .upsert(UpsertProfileInput {
            id: Some("p1".to_string()),
            name: "LAN Updated".to_string(),
            url: "http://192.168.10.20:3032".to_string(),
            color: ProfileColor::Success,
            token: Some("tok-lan-999".to_string()),
            login: Some("alice".to_string()),
            meta: None,
            meta_legacy: None,
        })
        .expect("overwrite existing profile");
    let reopened2 = ProfileStore::open(
        Arc::new(FileConfigBackend::new(&cfg_path)),
        Arc::new(FileTokenStore::new(&tok_path)),
    )
    .expect("reopen after overwrite");
    assert_eq!(reopened2.profiles()[0].name, "LAN Updated");
    assert_eq!(
        reopened2.token("p1").expect("tok2").as_deref(),
        Some("tok-lan-999")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn file_config_default_path_uses_toothpaste_profiles_json() {
    let path = FileConfigBackend::default_path().expect("default config path");
    assert_eq!(
        path.file_name().and_then(|s| s.to_str()),
        Some("profiles.json")
    );
    assert_eq!(
        path.parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str()),
        Some("toothpaste")
    );
}

#[test]
fn capabilities_and_version_evaluation() {
    let p = parse_semver("v0.5.50-14-gabc1234").expect("semver");
    assert_eq!((p.major, p.minor, p.patch), (0, 5, 50));
    assert_eq!(
        compare_versions("v0.5.49", "v0.5.50-2-gdeadbee"),
        Some(std::cmp::Ordering::Less)
    );

    let full_meta = ServerMeta {
        name: "office".to_string(),
        version: "v0.5.50".to_string(),
        api_version: 1,
        mode: "docker".to_string(),
        capabilities: vec![
            "bearer_auth".to_string(),
            "fetch_sse".to_string(),
            "file_token".to_string(),
            "web_push".to_string(),
        ],
    };

    let ok = evaluate_server_capabilities(
        Some(&full_meta),
        &EvaluateCapabilitiesOptions {
            is_remote: true,
            app_version: "v0.5.50".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(ok.status, CompatibilityStatus::Compatible);
    assert!(!ok.has_warning);
    assert!(ok.supports_bearer_auth && ok.supports_fetch_sse && ok.supports_file_token);

    let mut missing_cap = full_meta.clone();
    missing_cap.capabilities = vec!["bearer_auth".to_string()];
    let outdated = evaluate_server_capabilities(
        Some(&missing_cap),
        &EvaluateCapabilitiesOptions {
            is_remote: true,
            app_version: "v0.5.50".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(outdated.status, CompatibilityStatus::BackendOutdated);
    assert!(!outdated.supports_fetch_sse);
    assert!(!outdated.supports_file_token);
    assert_eq!(
        outdated.missing_required_capabilities,
        vec!["fetch_sse", "file_token"]
    );

    let mut newer_api = full_meta.clone();
    newer_api.api_version = 2;
    let frontend_outdated = evaluate_server_capabilities(
        Some(&newer_api),
        &EvaluateCapabilitiesOptions {
            is_remote: true,
            app_version: "v0.5.50".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(
        frontend_outdated.status,
        CompatibilityStatus::FrontendOutdated
    );

    let legacy = evaluate_server_capabilities(
        None,
        &EvaluateCapabilitiesOptions {
            is_remote: true,
            meta_legacy: true,
            app_version: "v0.5.50".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(legacy.status, CompatibilityStatus::MetaUnavailable);
    assert!(legacy.legacy_server);
    assert!(!legacy.supports_bearer_auth);
}

#[test]
fn sse_parser_handles_chunked_utf8_bom_crlf_comments_and_multiline_data() {
    let mut parser = SseParser::new();
    let korean = "안녕하세요";
    let sample = format!(
        "\u{FEFF}retry: 3000\r\n: keep-alive\r\nid: 42\r\nevent: delta\r\ndata: {korean}\r\ndata: second line\r\n\r\nid: bad\0id\r\nevent: done\rdata: ok\r"
    );
    let raw = sample.as_bytes();

    // Feed 3 bytes at a time to split multi-byte UTF-8 and \r\n boundaries!
    let mut frames = Vec::new();
    for chunk in raw.chunks(3) {
        frames.extend(parser.feed_bytes(chunk));
    }
    frames.extend(parser.flush());

    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].event, "delta");
    assert_eq!(frames[0].id.as_deref(), Some("42"));
    assert_eq!(frames[0].retry, Some(3000));
    assert_eq!(frames[0].data, format!("{korean}\nsecond line"));

    assert_eq!(frames[1].event, "done");
    // ID containing NUL must be ignored so previous ID remains.
    assert_eq!(frames[1].id.as_deref(), Some("42"));
    assert_eq!(frames[1].data, "ok");

    // Empty feed_str between `\r` and `\n` must preserve pending_cr so `\n` isn't treated as a blank line.
    let mut cr_parser = SseParser::new();
    assert!(cr_parser.feed_str("data: a\r").is_empty());
    assert!(cr_parser.feed_str("").is_empty());
    assert!(cr_parser.feed_str("\n").is_empty());
    let cr_frames = cr_parser.feed_str("\n");
    assert_eq!(cr_frames.len(), 1);
    assert_eq!(cr_frames[0].data, "a");
}

#[tokio::test]
async fn client_meta_device_flow_board_chat_and_sse_streaming() {
    let poll_calls = Arc::new(Mutex::new(0u32));
    let poll_calls_clone = poll_calls.clone();

    let (base_url, recorded, _srv) = spawn_mock_server(move |req| {
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/meta") => MockReply::json(
                200,
                serde_json::json!({
                    "name": "office",
                    "version": "v0.5.50",
                    "api_version": 1,
                    "mode": "docker",
                    "capabilities": ["bearer_auth", "fetch_sse", "file_token"]
                }),
            ),
            ("GET", "/api/lan/me") => {
                if req.headers.get("authorization").map(String::as_str) == Some("Bearer tok-issued-99") {
                    MockReply::json(
                        200,
                        serde_json::json!({"local": false, "login": "alice", "actor": "alice", "docker": true, "admin": true}),
                    )
                } else {
                    MockReply::json(
                        200,
                        serde_json::json!({"local": false, "login": null, "actor": null}),
                    )
                }
            }
            ("POST", "/api/lan/login") => MockReply::json(
                200,
                serde_json::json!({
                    "id": "pending-1",
                    "user_code": "ABCD-EFGH",
                    "verification_uri": "https://github.com/login/device",
                    "expires_in": 900,
                    "interval": 5
                }),
            ),
            ("POST", "/api/lan/login/poll") => {
                let mut count = poll_calls_clone.lock().unwrap();
                *count += 1;
                if *count == 1 {
                    MockReply::json(200, serde_json::json!({"pending": true, "interval": 5}))
                } else {
                    MockReply::json(
                        200,
                        serde_json::json!({"login": "alice", "token": "tok-issued-99"}),
                    )
                }
            }
            ("POST", "/api/lan/logout") => MockReply::json(200, serde_json::json!({"ok": true})),
            ("GET", "/api/state") => MockReply::json(
                200,
                serde_json::json!({
                    "meta": {"release_hold": false, "next_release_at": "2026-12-16T00:00:00Z", "version": {"current": "v0.5.50", "update": null}},
                    "tickets": [{"gid": "t1", "key": "TP-1", "name": "티켓", "url": "https://example.com/1", "stage": "reviewed"}],
                    "runs": [],
                    "prs": [{
                        "ticket_gid": "t1",
                        "repo": "app",
                        "url": "https://github.com/bini59/toothpaste/pull/1",
                        "number": 1,
                        "state": "OPEN",
                        "checks": {
                            "state": "pass",
                            "rows": [{"id": 1, "name": "test", "cmd": "pytest", "status": "pass", "duration_s": 12.3, "created_at": "2026-12-15T00:00:00Z"}]
                        }
                    }],
                    "repos": [{"name": "app", "path": null, "agent": {"tool": "claude", "model": null}, "checks": [], "ci": true, "max_rework": 2}],
                    "project_map": [],
                    "releases": []
                }),
            ),
            ("GET", "/api/reviews") => MockReply::json(
                200,
                serde_json::json!({
                    "reviews": [{"id": 1, "ticket_gid": null, "pr_url": "https://github.com/bini59/toothpaste/pull/1", "verdict": "approve", "summary": "ok", "body": "lgtm", "created_at": "2026-12-15T00:00:00Z"}]
                }),
            ),
            ("POST", "/api/approve") | ("POST", "/api/reply") | ("POST", "/api/assign")
            | ("POST", "/api/skip") | ("POST", "/api/drop") | ("POST", "/api/chat/read")
            | ("POST", "/api/chat/read-all") | ("POST", "/api/chat/rename")
            | ("POST", "/api/chat/stop") | ("POST", "/api/chat/delete")
            | ("POST", "/api/deploy") => MockReply::json(200, serde_json::json!({"ok": true})),
            ("POST", "/api/milestone-done") => {
                let body: serde_json::Value = serde_json::from_str(&req.body).unwrap();
                if body.get("force").and_then(|v| v.as_bool()) == Some(true) {
                    MockReply::json(200, serde_json::json!({"ok": true}))
                } else {
                    MockReply::json(
                        409,
                        serde_json::json!({
                            "error": "다른 담당자 작업 1개 진행 중",
                            "code": "other_subtasks_in_progress",
                            "count": 1,
                            "other_subtasks": [{"gid": "s2", "key": "TP-2", "title": "other", "assignees": ["bob"]}]
                        }),
                    )
                }
            }
            ("GET", "/api/chat/conversations?project=proj-1") => MockReply::json(
                200,
                serde_json::json!({"conversations": [{"id": "c1", "repo": "app", "project_id": "proj-1", "title": "대화", "created_at": "2026-12-15T00:00:00Z", "updated_at": "2026-12-15T00:01:00Z"}]}),
            ),
            ("POST", "/api/chat/new") => MockReply::json(200, serde_json::json!({"ok": true, "id": "c2"})),
            ("POST", "/api/chat/send") => MockReply::json(200, serde_json::json!({"ok": true, "turn": 7})),
            ("POST", "/api/chat/file-token") => MockReply::json(
                200,
                serde_json::json!({"token": "ft-123", "expires_in": 120, "url": "/api/chat/file?id=c1&name=a.png&ft=ft-123"}),
            ),
            ("GET", "/api/stream") => MockReply::sse(vec![
                b"retry: 3000\nevent: ready\ndata: {\"topics\":[\"state\",\"chat\"],\"version\":1}\n\n",
                b"id: 2\nevent: update\ndata: {\"topics\":[\"chat\"],\"version\":2}\n\n",
            ]),
            ("GET", "/api/chat/stream?id=c1&turn=7") => MockReply::sse(vec![
                b"event: ready\ndata: {\"conversation_id\":\"c1\",\"turn\":7,\"role\":\"assistant\",\"running\":true,\"text\":\"\",\"tools\":[],\"log\":\"\"}\n\n",
                b"event: delta\ndata: {\"text\":\"\xec\x95\x88\xeb\x85\x95\",\"turn\":7}\n\n",
                b"event: status\ndata: {\"turn\":7,\"phase\":\"working\",\"detail\":\"step\"}\n\n",
                b"event: done\ndata: {\"conversation_id\":\"c1\",\"turn\":7,\"status\":\"completed\",\"failed\":false,\"message\":{\"id\":7,\"role\":\"assistant\",\"text\":\"\xec\x95\x88\xeb\x85\x95\",\"ts\":\"2026-12-15T00:00:00Z\",\"failed\":false,\"attachments\":[]}}\n\n",
            ]),
            _ => MockReply::json(404, serde_json::json!({"error": "not found"})),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(&base_url, None)).expect("client");
    let meta = client.fetch_meta().await.expect("meta");
    assert!(matches!(meta, ServerMetaProbe::Ok(m) if m.name == "office"));

    assert_eq!(
        client.lan_me().await.expect("me"),
        LanMeOutcome::Unauthenticated
    );

    // Device Flow start + poll (pending -> authenticated)
    let start = client.login_start().await.expect("login_start");
    assert_eq!(start.user_code, "ABCD-EFGH");
    assert_eq!(
        client.login_poll(&start.id).await.expect("poll 1"),
        DeviceLoginPollResult::Pending { interval: 5 }
    );
    let authed = client.login_poll(&start.id).await.expect("poll 2");
    let token = match authed {
        DeviceLoginPollResult::Authenticated { login, token } => {
            assert_eq!(login, "alice");
            token.expect("token")
        }
        other => panic!("unexpected poll result: {other:?}"),
    };
    assert_eq!(token, "tok-issued-99");

    let authed_client = client.with_token(Some(token));
    assert!(matches!(
        authed_client.lan_me().await.expect("me"),
        LanMeOutcome::Authenticated(me) if me.login.as_deref() == Some("alice")
    ));

    // Board state, reviews & ticket actions
    let state = authed_client.fetch_state().await.expect("state");
    assert_eq!(state.tickets.len(), 1);
    assert_eq!(state.tickets[0].key, "TP-1");
    assert_eq!(
        state.prs[0].checks.as_ref().unwrap().rows[0].duration_s,
        Some(12.3)
    );
    assert_eq!(state.repos[0].path, None);
    let reviews = authed_client.fetch_reviews().await.expect("reviews");
    assert_eq!(reviews.reviews[0].ticket_gid, None);

    authed_client
        .approve_ticket(&ApproveRequest {
            ticket: "t1".to_string(),
            cancel: false,
            override_checks: Some("ok".to_string()),
            override_review: None,
        })
        .await
        .expect("approve");
    authed_client
        .reply_ticket(&ReplyRequest {
            ticket: "t1".to_string(),
            text: "진행하세요".to_string(),
            project: Some("proj-1".to_string()),
            record_id: Some("block:1".to_string()),
        })
        .await
        .expect("reply");
    authed_client
        .assign_repo("t1", Some("app"))
        .await
        .expect("assign");
    authed_client.skip_ticket("t1", true).await.expect("skip");
    authed_client.drop_ticket("t1").await.expect("drop");
    authed_client
        .deploy(&DeployRequest {
            mode: "staging".to_string(),
            ticket: Some("t1".to_string()),
            repo: None,
            pr_url: None,
            bump: None,
        })
        .await
        .expect("deploy");

    // 409 OtherSubtasksInProgress then force=true
    let conflict = authed_client
        .milestone_done("ms:1", false, false)
        .await
        .expect_err("409");
    assert!(matches!(
        conflict,
        CoreError::OtherSubtasksInProgress { count: 1, .. }
    ));
    authed_client
        .milestone_done("ms:1", false, true)
        .await
        .expect("force milestone done");

    // Chat actions
    let convs = authed_client
        .fetch_conversations("proj-1")
        .await
        .expect("convs");
    assert_eq!(convs.conversations.len(), 1);
    let created = authed_client
        .create_conversation("proj-1", None)
        .await
        .expect("new");
    assert_eq!(created.id, "c2");
    let sent = authed_client
        .send_chat_message(
            "c1",
            "hello",
            &[ChatSendFile {
                name: "note.txt".to_string(),
                data: "aGk=".to_string(),
            }],
        )
        .await
        .expect("send");
    assert_eq!(sent.turn, 7);
    let ft = authed_client
        .issue_file_token("c1", "a.png")
        .await
        .expect("ft");
    assert_eq!(ft.token, "ft-123");
    authed_client
        .mark_chat_read_all(&ChatReadAllRequest {
            items: Some(vec![ChatReadAllItem {
                id: "c1".to_string(),
                upto: 7,
            }]),
            notifications_upto: Some(10),
            notifications_priority: Some(vec![NotificationPriority::Info]),
        })
        .await
        .expect("read all");

    // Dashboard SSE stream
    let mut dash_stream = authed_client.connect_dashboard_stream().await.expect("sse");
    assert_eq!(
        dash_stream.next_event().await.unwrap().unwrap(),
        DashboardStreamEvent::Ready {
            topics: vec!["state".to_string(), "chat".to_string()],
            version: 1,
        }
    );
    assert_eq!(
        dash_stream.next_event().await.unwrap().unwrap(),
        DashboardStreamEvent::Update {
            topics: vec!["chat".to_string()],
            version: 2,
        }
    );

    // Chat SSE stream
    let mut chat_stream = authed_client
        .connect_chat_stream("c1", Some(7))
        .await
        .expect("chat sse");
    assert!(matches!(
        chat_stream.next_event().await.unwrap().unwrap(),
        ChatStreamEvent::Ready(r) if r.turn == Some(7) && r.running
    ));
    assert!(matches!(
        chat_stream.next_event().await.unwrap().unwrap(),
        ChatStreamEvent::Delta { text, turn: Some(7), .. } if text == "안녕"
    ));
    assert!(matches!(
        chat_stream.next_event().await.unwrap().unwrap(),
        ChatStreamEvent::Status(s) if s.phase == "working"
    ));
    assert!(matches!(
        chat_stream.next_event().await.unwrap().unwrap(),
        ChatStreamEvent::Done(d) if d.status == "completed" && !d.failed
    ));

    authed_client.logout().await.expect("logout");

    // Verify return_token: true was sent on poll and Bearer auth was included.
    let reqs = recorded.lock().unwrap();
    let poll_req = reqs
        .iter()
        .find(|r| r.path == "/api/lan/login/poll")
        .expect("poll req");
    let poll_body: serde_json::Value = serde_json::from_str(&poll_req.body).unwrap();
    assert_eq!(
        poll_body.get("return_token").and_then(|v| v.as_bool()),
        Some(true)
    );

    let state_req = reqs
        .iter()
        .find(|r| r.path == "/api/state")
        .expect("state req");
    assert_eq!(
        state_req.headers.get("authorization").map(String::as_str),
        Some("Bearer tok-issued-99")
    );
}

#[tokio::test]
async fn client_fetch_meta_legacy_404_and_401_handling() {
    let (base_url, _, _) =
        spawn_mock_server(|req| match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/meta") => MockReply::json(404, serde_json::json!({"error": "not found"})),
            ("GET", "/api/state") => {
                MockReply::json(401, serde_json::json!({"error": "로그인이 필요해요"}))
            }
            _ => MockReply::json(404, serde_json::json!({"error": "not found"})),
        })
        .await;

    let client = TpClient::new(ApiClientConfig::new(&base_url, None)).expect("client");
    assert_eq!(
        client.fetch_meta().await.expect("meta"),
        ServerMetaProbe::Legacy
    );
    let err = client.fetch_state().await.expect_err("401");
    assert!(matches!(err, CoreError::Unauthorized { .. }));
}

#[tokio::test]
async fn multi_profile_inbox_parallel_merge_priority_sort_and_failure_isolation() {
    let (url_a, _, _) = spawn_mock_server(|req| match req.path.as_str() {
        "/api/chat/inbox" => MockReply::json(
            200,
            serde_json::json!({
                "items": [
                    {"id": "c-a", "title": "A 채팅", "project_id": "p1", "project": "AppA", "unread": 2, "last_id": 5, "preview": "hi", "failed": false, "at": "2026-12-15T03:00:00Z"}
                ],
                "notifications": [
                    {"id": 1, "ts": "2026-12-15T01:00:00Z", "kind": "deploy_done", "title": "배포 완료", "body": "ok", "href": "#deploy"},
                    {"id": 2, "ts": "2026-12-15T02:00:00Z", "kind": "blocked", "priority": "urgent", "title": "답변 필요", "body": "?", "href": "#board"}
                ]
            }),
        ),
        _ => MockReply::json(404, serde_json::json!({})),
    })
    .await;

    let (url_b, _, _) = spawn_mock_server(|req| match req.path.as_str() {
        "/api/chat/inbox" => MockReply::json(
            200,
            serde_json::json!({
                "items": [
                    {"id": "c-b", "title": "B 채팅", "project_id": "p2", "project": "AppB", "unread": 1, "last_id": 3, "preview": "yo", "failed": false, "at": "2026-12-15T04:00:00Z"}
                ],
                "notifications": [
                    {"id": 10, "ts": "2026-12-15T05:00:00Z", "kind": "review_approved", "priority": "action", "title": "리뷰 승인", "body": "go", "href": "#board"}
                ]
            }),
        ),
        _ => MockReply::json(404, serde_json::json!({})),
    })
    .await;

    let (url_401, _, _) = spawn_mock_server(|_| {
        MockReply::json(401, serde_json::json!({"error": "세션이 만료됐어요"}))
    })
    .await;

    // Bind and immediately drop a TCP listener to get a guaranteed-refused port for offline testing.
    let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_url = format!("http://{}", dead_listener.local_addr().unwrap());
    drop(dead_listener);

    let profiles = vec![
        MultiInboxProfileInput::new(
            ServerProfile {
                id: "srv-a".to_string(),
                name: "서버 A".to_string(),
                url: url_a,
                color: ProfileColor::Primary,
                login: Some("alice".to_string()),
                meta: None,
                meta_legacy: false,
            },
            Some("tok-a".to_string()),
        ),
        MultiInboxProfileInput::new(
            ServerProfile {
                id: "srv-b".to_string(),
                name: "서버 B".to_string(),
                url: url_b,
                color: ProfileColor::Info,
                login: Some("alice".to_string()),
                meta: None,
                meta_legacy: false,
            },
            Some("tok-b".to_string()),
        ),
        MultiInboxProfileInput::new(
            ServerProfile {
                id: "srv-unauth".to_string(),
                name: "만료 서버".to_string(),
                url: url_401,
                color: ProfileColor::Danger,
                login: Some("alice".to_string()),
                meta: None,
                meta_legacy: false,
            },
            Some("tok-expired".to_string()),
        ),
        MultiInboxProfileInput::new(
            ServerProfile {
                id: "srv-offline".to_string(),
                name: "오프라인 서버".to_string(),
                url: dead_url,
                color: ProfileColor::Warning,
                login: None,
                meta: None,
                meta_legacy: false,
            },
            Some("tok-dead".to_string()),
        ),
    ];

    let hub = MultiInboxHub::new(profiles.clone()).expect("hub");
    hub.refresh_all().await;

    let snap = hub.snapshot().await;
    assert_eq!(snap.states["srv-a"].status, ProfileConnectionStatus::Online);
    assert_eq!(snap.states["srv-b"].status, ProfileConnectionStatus::Online);
    assert_eq!(
        snap.states["srv-unauth"].status,
        ProfileConnectionStatus::Unauthorized
    );
    assert_eq!(
        snap.states["srv-offline"].status,
        ProfileConnectionStatus::Offline
    );

    let merged = snap.merged(&InboxFilter {
        priority: InboxPriorityFilter::All,
        kind: "all".to_string(),
    });
    assert_eq!(merged.connected_profiles.len(), 2);
    assert_eq!(merged.unavailable_profiles.len(), 2);
    assert_eq!(merged.summary.total, 3);
    assert_eq!(merged.summary.urgent, 1);
    assert_eq!(merged.summary.action, 1);
    assert_eq!(merged.summary.info, 1);
    assert_eq!(merged.chat_unread, 3);

    // Urgent (srv-a) must sort before newer Action (srv-b) in attention_alerts.
    assert_eq!(merged.attention_alerts.len(), 2);
    assert_eq!(merged.attention_alerts[0].profile_id, "srv-a");
    assert_eq!(
        merged.attention_alerts[0].resolved_priority,
        NotificationPriority::Urgent
    );
    assert_eq!(merged.attention_alerts[1].profile_id, "srv-b");
    assert_eq!(
        merged.attention_alerts[1].resolved_priority,
        NotificationPriority::Action
    );

    // Chat items sorted newest-first across profiles (c-b at 04:00 before c-a at 03:00).
    assert_eq!(merged.chat_items.len(), 2);
    assert_eq!(merged.chat_items[0].item.id, "c-b");
    assert_eq!(merged.chat_items[1].item.id, "c-a");

    // Sanity check direct helper functions too.
    assert_eq!(
        resolve_notification_priority("review", "PR 막힘: 답변 필요", None),
        NotificationPriority::Urgent
    );
    let badge = summarize_profile_inbox(snap.states["srv-a"].data.as_ref());
    assert_eq!(badge.urgent, 1);
    assert_eq!(badge.info, 1);
    assert_eq!(badge.chat_unread, 2);
    assert_eq!(badge.total_badge_count, 3);

    let re_merged = merge_multi_profile_inbox(&profiles, &snap.states, &InboxFilter::default());
    assert_eq!(re_merged.attention_alerts.len(), 2);
}

#[tokio::test]
async fn multi_profile_inbox_sse_stream_triggers_refresh() {
    let inbox_hits = Arc::new(Mutex::new(0u32));
    let inbox_hits_clone = inbox_hits.clone();

    let (url, _, _srv) = spawn_mock_server(move |req| match req.path.as_str() {
        "/api/chat/inbox" => {
            let mut hits = inbox_hits_clone.lock().unwrap();
            *hits += 1;
            let unread = if *hits >= 2 { 5 } else { 1 };
            MockReply::json(
                200,
                serde_json::json!({
                    "items": [{"id": "c1", "title": "채팅", "project_id": "p1", "project": "App", "unread": unread, "last_id": unread, "preview": "msg", "failed": false, "at": "2026-12-15T05:00:00Z"}],
                    "notifications": []
                }),
            )
        }
        "/api/stream" => MockReply::sse(vec![
            b"event: ready\ndata: {\"topics\":[\"state\",\"chat\"],\"version\":1}\n\n",
            b"id: 2\nevent: update\ndata: {\"topics\":[\"chat\"],\"version\":2}\n\n",
        ]),
        _ => MockReply::json(404, serde_json::json!({})),
    })
    .await;

    let hub = MultiInboxHub::new(vec![MultiInboxProfileInput::new(
        ServerProfile {
            id: "local".to_string(),
            name: "로컬".to_string(),
            url,
            color: ProfileColor::Primary,
            login: None,
            meta: Some(ServerMeta {
                name: "local".to_string(),
                version: "v0.5.50".to_string(),
                api_version: 1,
                mode: "host".to_string(),
                capabilities: vec![
                    "bearer_auth".to_string(),
                    "fetch_sse".to_string(),
                    "file_token".to_string(),
                ],
            }),
            meta_legacy: false,
        },
        None,
    )])
    .expect("hub");

    let mut rx = hub.subscribe();
    hub.start_streams().await;

    let updated = tokio::time::timeout(std::time::Duration::from_secs(5), async move {
        loop {
            let snap = rx.borrow().clone();
            if let Some(st) = snap.states.get("local")
                && st.badge.chat_unread == 5
            {
                return st.clone();
            }
            rx.changed().await.expect("watch changed");
        }
    })
    .await
    .expect("timed out waiting for SSE-triggered inbox refresh");

    assert_eq!(updated.status, ProfileConnectionStatus::Online);
    assert_eq!(updated.badge.chat_unread, 5);
    hub.shutdown().await;
}

#[tokio::test]
async fn multi_profile_inbox_preserves_online_data_on_stream_503_and_syncs_workers() {
    let (url_503, _, _srv) = spawn_mock_server(|req| match req.path.as_str() {
        "/api/chat/inbox" => MockReply::json(
            200,
            serde_json::json!({
                "items": [{"id": "c1", "title": "채팅", "project_id": "p1", "project": "App", "unread": 3, "last_id": 3, "preview": "ok", "failed": false, "at": "2026-12-15T05:00:00Z"}],
                "notifications": []
            }),
        ),
        "/api/stream" => MockReply::json(503, serde_json::json!({"error": "limit reached"})),
        _ => MockReply::json(404, serde_json::json!({})),
    })
    .await;

    let profile = MultiInboxProfileInput::new(
        ServerProfile {
            id: "local".to_string(),
            name: "로컬".to_string(),
            url: url_503.clone(),
            color: ProfileColor::Primary,
            login: None,
            meta: Some(ServerMeta {
                name: "local".to_string(),
                version: "v0.5.50".to_string(),
                api_version: 1,
                mode: "host".to_string(),
                capabilities: vec![
                    "bearer_auth".to_string(),
                    "fetch_sse".to_string(),
                    "file_token".to_string(),
                ],
            }),
            meta_legacy: false,
        },
        None,
    );

    let hub = MultiInboxHub::new(vec![]).expect("hub");
    let mut rx = hub.subscribe();
    hub.start_streams().await;
    hub.sync_profiles(vec![profile]).await;

    let st = tokio::time::timeout(std::time::Duration::from_secs(5), async move {
        loop {
            let snap = rx.borrow().clone();
            if let Some(st) = snap.states.get("local")
                && st.status == ProfileConnectionStatus::Online
            {
                return st.clone();
            }
            rx.changed().await.expect("watch changed");
        }
    })
    .await
    .expect("timed out waiting for synced worker to go Online");

    // Give the 503 stream attempt a moment to fail and verify Online data stays intact.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let snap = hub.snapshot().await;
    let after = &snap.states["local"];
    assert_eq!(after.status, ProfileConnectionStatus::Online);
    assert_eq!(after.badge.chat_unread, 3);
    assert!(!after.stream_connected);
    assert_eq!(st.badge.chat_unread, 3);
    hub.shutdown().await;
}

#[tokio::test]
#[ignore = "requires live ticket_pilot server via TP_SMOKE_URL"]
async fn live_server_smoke_test() {
    let url = std::env::var("TP_SMOKE_URL").expect("TP_SMOKE_URL must be set");
    let client = TpClient::new(ApiClientConfig::new(url, None)).expect("client");

    let meta = client.fetch_meta().await.expect("fetch_meta");
    match meta {
        ServerMetaProbe::Ok(m) => {
            assert_eq!(m.api_version, 1);
            assert!(m.capabilities.iter().any(|c| c == "bearer_auth"));
            assert!(m.capabilities.iter().any(|c| c == "fetch_sse"));
        }
        ServerMetaProbe::Legacy => panic!("expected /api/meta from live server"),
    }

    let me = client.lan_me().await.expect("lan_me");
    assert!(matches!(me, LanMeOutcome::Authenticated(m) if m.local));

    let _state = client.fetch_state().await.expect("fetch_state");
    let _inbox = client.fetch_inbox(&[], &[]).await.expect("fetch_inbox");

    let mut stream = client
        .connect_dashboard_stream()
        .await
        .expect("connect_dashboard_stream");
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next_event())
        .await
        .expect("sse ready timeout")
        .expect("sse eof")
        .expect("sse parse");
    assert!(matches!(
        first,
        DashboardStreamEvent::Ready { topics, .. } if topics.iter().any(|t| t == "state")
    ));
}

#[test]
fn compatibility_restricted_features_tooltip_and_dismiss_key() {
    let partial_meta = ServerMeta {
        name: "legacy-remote".to_string(),
        version: "v0.5.10".to_string(),
        api_version: 1,
        mode: "docker".to_string(),
        capabilities: vec!["bearer_auth".to_string()],
    };
    let report = evaluate_server_capabilities(
        Some(&partial_meta),
        &EvaluateCapabilitiesOptions {
            is_remote: true,
            app_version: "v0.5.50".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(report.status, CompatibilityStatus::BackendOutdated);
    assert!(report.has_warning);
    assert!(
        report
            .tooltip
            .as_deref()
            .is_some_and(|t| t.contains("구버전 서버"))
    );
    assert_eq!(report.restricted_features.len(), 3);
    // Required capabilities come before optional (web_push).
    assert!(report.restricted_features[0].required);
    assert!(report.restricted_features[1].required);
    assert!(!report.restricted_features[2].required);
    assert_eq!(report.restricted_features[2].key, "web_push");

    let key = build_compatibility_dismiss_key("srv-1", &report).expect("dismiss key");
    assert!(
        key.contains(
            "srv-1|backend_outdated|app:v0.5.50|srv:v0.5.10|api:1|req:fetch_sse,file_token"
        )
    );

    let ok_meta = ServerMeta {
        name: "ok".to_string(),
        version: "v0.5.50".to_string(),
        api_version: 1,
        mode: "docker".to_string(),
        capabilities: vec![
            "bearer_auth".to_string(),
            "fetch_sse".to_string(),
            "file_token".to_string(),
        ],
    };
    let ok_report = evaluate_server_capabilities(
        Some(&ok_meta),
        &EvaluateCapabilitiesOptions {
            is_remote: true,
            app_version: "v0.5.50".to_string(),
            ..Default::default()
        },
    );
    assert!(!ok_report.has_warning);
    assert_eq!(build_compatibility_dismiss_key("srv-1", &ok_report), None);

    let meta_unavail = evaluate_server_capabilities(
        None,
        &EvaluateCapabilitiesOptions {
            is_remote: true,
            meta_legacy: true,
            app_version: "v0.5.50".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(meta_unavail.status, CompatibilityStatus::MetaUnavailable);
    assert!(build_compatibility_dismiss_key("srv-legacy", &meta_unavail).is_some());
}

#[test]
fn profile_switcher_summary_badges_and_compatibility() {
    let p_a = ServerProfile {
        id: "srv-a".to_string(),
        name: "알파".to_string(),
        url: "https://alpha.example.com".to_string(),
        color: ProfileColor::Primary,
        login: Some("alice".to_string()),
        meta: Some(ServerMeta {
            name: "alpha".to_string(),
            version: "v0.5.50".to_string(),
            api_version: 1,
            mode: "docker".to_string(),
            capabilities: vec![
                "bearer_auth".to_string(),
                "fetch_sse".to_string(),
                "file_token".to_string(),
            ],
        }),
        meta_legacy: false,
    };
    let p_b = ServerProfile {
        id: "srv-b".to_string(),
        name: "베타".to_string(),
        url: "https://beta.example.com".to_string(),
        color: ProfileColor::Info,
        login: Some("alice".to_string()),
        meta: Some(ServerMeta {
            name: "beta".to_string(),
            version: "v0.6.0".to_string(),
            api_version: 2,
            mode: "docker".to_string(),
            capabilities: vec![
                "bearer_auth".to_string(),
                "fetch_sse".to_string(),
                "file_token".to_string(),
            ],
        }),
        meta_legacy: false,
    };
    let p_c = ServerProfile {
        id: "srv-c".to_string(),
        name: "감마".to_string(),
        url: "https://gamma.example.com".to_string(),
        color: ProfileColor::Danger,
        login: None,
        meta: None,
        meta_legacy: true,
    };

    let inputs = vec![
        MultiInboxProfileInput::new(p_a, Some("tok-a".to_string())),
        MultiInboxProfileInput::new(p_b, Some("tok-b".to_string())),
        MultiInboxProfileInput::new(p_c, None),
    ];

    let mut states = HashMap::new();
    states.insert(
        "srv-a".to_string(),
        ProfileInboxState {
            profile_id: "srv-a".to_string(),
            status: ProfileConnectionStatus::Online,
            data: None,
            badge: ProfileInboxBadge {
                urgent: 0,
                action: 1,
                info: 2,
                actionable: 1,
                chat_unread: 0,
                chat_threads: 0,
                total_badge_count: 1,
            },
            error: String::new(),
            updated_at_ms: Some(100),
            stream_connected: true,
        },
    );
    states.insert(
        "srv-b".to_string(),
        ProfileInboxState {
            profile_id: "srv-b".to_string(),
            status: ProfileConnectionStatus::Online,
            data: None,
            badge: ProfileInboxBadge {
                urgent: 2,
                action: 1,
                info: 0,
                actionable: 3,
                chat_unread: 4,
                chat_threads: 1,
                total_badge_count: 7,
            },
            error: String::new(),
            updated_at_ms: Some(100),
            stream_connected: true,
        },
    );

    let summary = summarize_profile_switcher(&inputs, Some("srv-a"), &states, "v0.5.50");
    assert_eq!(summary.active_id.as_deref(), Some("srv-a"));
    assert!(summary.any_urgent);
    assert_eq!(summary.other_total, 7);
    assert_eq!(summary.other_urgent, 2);
    assert!(!summary.active_report.as_ref().unwrap().has_warning);

    assert_eq!(summary.entries[0].badge_tooltip, "조치 1");
    assert_eq!(summary.entries[1].badge_tooltip, "긴급 2 · 조치 1 · 채팅 4");
    assert_eq!(
        summary.entries[1].compatibility.status,
        CompatibilityStatus::FrontendOutdated
    );
    assert_eq!(
        summary.entries[1]
            .compatibility
            .short_badge_label
            .as_deref(),
        Some("앱 업데이트")
    );
    assert_eq!(
        summary.entries[2].status,
        ProfileConnectionStatus::Unauthorized
    );
    assert_eq!(
        summary.entries[2].status_label.as_deref(),
        Some("로그인 필요")
    );
    assert_eq!(
        summary.entries[2].compatibility.status,
        CompatibilityStatus::MetaUnavailable
    );
}

#[test]
fn scoped_inbox_filters_kind_chips_and_navigation_plans() {
    let p_a = ServerProfile {
        id: "srv-a".to_string(),
        name: "알파".to_string(),
        url: "https://alpha.example.com".to_string(),
        color: ProfileColor::Primary,
        login: None,
        meta: None,
        meta_legacy: false,
    };
    let p_b = ServerProfile {
        id: "srv-b".to_string(),
        name: "베타".to_string(),
        url: "https://beta.example.com".to_string(),
        color: ProfileColor::Success,
        login: None,
        meta: None,
        meta_legacy: false,
    };
    let inputs = vec![
        MultiInboxProfileInput::new(p_a.clone(), Some("tok-a".to_string())),
        MultiInboxProfileInput::new(p_b.clone(), Some("tok-b".to_string())),
    ];

    let mut states = HashMap::new();
    let resp_a = InboxResponse {
        items: vec![],
        notifications: vec![
            InboxNotification {
                id: 1,
                ts: "2026-12-15T01:00:00Z".to_string(),
                kind: "deploy_done".to_string(),
                priority: Some(NotificationPriority::Info),
                ticket_gid: None,
                title: "배포 완료".to_string(),
                body: String::new(),
                href: "#deploy".to_string(),
                pr_url: None,
                ticket_key: None,
                ticket_url: None,
            },
            InboxNotification {
                id: 2,
                ts: "2026-12-15T02:00:00Z".to_string(),
                kind: "blocked".to_string(),
                priority: Some(NotificationPriority::Urgent),
                ticket_gid: Some("gid-2".to_string()),
                title: "질문".to_string(),
                body: String::new(),
                href: "#board/TP-2".to_string(),
                pr_url: None,
                ticket_key: Some("TP-2".to_string()),
                ticket_url: None,
            },
        ],
        ..Default::default()
    };
    let resp_b = InboxResponse {
        items: vec![],
        notifications: vec![InboxNotification {
            id: 3,
            ts: "2026-12-15T03:00:00Z".to_string(),
            kind: "review_approved".to_string(),
            priority: Some(NotificationPriority::Action),
            ticket_gid: Some("gid-3".to_string()),
            title: "승인".to_string(),
            body: String::new(),
            href: "#board".to_string(),
            pr_url: None,
            ticket_key: Some("TP-3".to_string()),
            ticket_url: None,
        }],
        ..Default::default()
    };
    states.insert(
        "srv-a".to_string(),
        ProfileInboxState {
            profile_id: "srv-a".to_string(),
            status: ProfileConnectionStatus::Online,
            badge: summarize_profile_inbox(Some(&resp_a)),
            data: Some(resp_a),
            error: String::new(),
            updated_at_ms: Some(1),
            stream_connected: true,
        },
    );
    states.insert(
        "srv-b".to_string(),
        ProfileInboxState {
            profile_id: "srv-b".to_string(),
            status: ProfileConnectionStatus::Online,
            badge: summarize_profile_inbox(Some(&resp_b)),
            data: Some(resp_b),
            error: String::new(),
            updated_at_ms: Some(1),
            stream_connected: true,
        },
    );

    let all_merged = merge_scoped_inbox(
        InboxScope::All,
        Some("srv-a"),
        &inputs,
        &states,
        &InboxFilter::default(),
    );
    assert_eq!(all_merged.summary.total, 3);
    assert_eq!(all_merged.kind_chips.len(), 3);
    assert_eq!(all_merged.kind_chips[0].kind, "blocked");
    assert_eq!(notification_kind_label("blocked"), "답변 필요");
    assert!(!all_merged.auto_expand_info);

    let info_only_filter = merge_scoped_inbox(
        InboxScope::All,
        Some("srv-a"),
        &inputs,
        &states,
        &InboxFilter {
            priority: InboxPriorityFilter::All,
            kind: "deploy_done".to_string(),
        },
    );
    assert!(info_only_filter.auto_expand_info);
    assert_eq!(info_only_filter.info_alerts.len(), 1);
    assert!(info_only_filter.attention_alerts.is_empty());

    let current_only = merge_scoped_inbox(
        InboxScope::Current,
        Some("srv-a"),
        &inputs,
        &states,
        &InboxFilter::default(),
    );
    assert_eq!(current_only.summary.total, 2);
    assert_eq!(current_only.connected_profiles.len(), 1);

    // Navigation sanitization and routing
    assert_eq!(
        sanitize_inbox_href("javascript:alert(1)", "#board"),
        "#board"
    );
    assert_eq!(
        sanitize_inbox_href("https://github.com/org/repo/pull/1", "#board"),
        "https://github.com/org/repo/pull/1"
    );
    assert_eq!(
        profile_web_url(&p_a, Some("#board/TP-2")),
        "https://alpha.example.com/#board/TP-2"
    );

    let board_target = InboxTarget::Alert {
        profile_id: "srv-b".to_string(),
        alert_id: 3,
        href: "#projects/p1/blocked/gid-3".to_string(),
        ticket_gid: Some("gid-3".to_string()),
        ticket_key: Some("TP-3".to_string()),
    };
    let board_plan =
        plan_open_inbox_item(&board_target, Some("srv-a"), &[p_a.clone(), p_b.clone()]);
    assert!(board_plan.switched_profile);
    assert_eq!(board_plan.target_profile_id, "srv-b");
    assert!(matches!(
        board_plan.destination,
        InboxDestination::BoardTicket {
            ticket_gid: Some(ref g),
            project_id: Some(ref p),
            ..
        } if g == "gid-3" && p == "p1"
    ));

    let chat_target = InboxTarget::Chat {
        profile_id: "srv-b".to_string(),
        conversation_id: "c-9".to_string(),
        project_id: "p-2".to_string(),
        last_id: 14,
    };
    assert!(matches!(
        resolve_inbox_destination(&chat_target),
        InboxDestination::Chat {
            ref project_id,
            conversation_id: Some(ref cid),
            ..
        } if project_id == "p-2" && cid == "c-9"
    ));

    let ext_target = InboxTarget::Alert {
        profile_id: "srv-b".to_string(),
        alert_id: 9,
        href: "https://github.com/bini59/toothpaste/pull/1".to_string(),
        ticket_gid: None,
        ticket_key: None,
    };
    let ext_plan = plan_open_inbox_item(&ext_target, Some("srv-a"), &[p_a, p_b]);
    assert!(!ext_plan.switched_profile);
    assert!(ext_plan.external);
}

#[tokio::test]
async fn inbox_read_marks_and_sync_profiles_token_reset() {
    let (url_a, reqs_a, _) =
        spawn_mock_server(|req| match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/notifications/read") => {
                MockReply::json(200, serde_json::json!({"ok": true}))
            }
            ("POST", "/api/chat/read") => MockReply::json(200, serde_json::json!({"ok": true})),
            ("POST", "/api/notifications/read-all") => {
                MockReply::json(200, serde_json::json!({"ok": true}))
            }
            ("POST", "/api/chat/read-all") => MockReply::json(200, serde_json::json!({"ok": true})),
            ("GET", "/api/chat/inbox") => MockReply::json(
                200,
                serde_json::json!({
                    "items": [],
                    "notifications": []
                }),
            ),
            _ => MockReply::json(404, serde_json::json!({})),
        })
        .await;

    let http = reqwest::Client::new();
    let cfg = ApiClientConfig::new(&url_a, Some("tok-a".to_string()));

    mark_inbox_target_read(
        &http,
        &InboxTarget::Alert {
            profile_id: "srv-a".to_string(),
            alert_id: 42,
            href: "#board".to_string(),
            ticket_gid: None,
            ticket_key: None,
        },
        cfg.clone(),
    )
    .await
    .expect("read alert");

    mark_inbox_target_read(
        &http,
        &InboxTarget::Chat {
            profile_id: "srv-a".to_string(),
            conversation_id: "c1".to_string(),
            project_id: "p1".to_string(),
            last_id: 19,
        },
        cfg,
    )
    .await
    .expect("read chat");

    let profile_a = ServerProfile {
        id: "srv-a".to_string(),
        name: "서버 A".to_string(),
        url: url_a.clone(),
        color: ProfileColor::Primary,
        login: None,
        meta: None,
        meta_legacy: false,
    };
    let inputs = vec![MultiInboxProfileInput::new(
        profile_a,
        Some("tok-a".to_string()),
    )];
    let info_alert = tp_core::UnifiedInboxNotification {
        notification: InboxNotification {
            id: 77,
            ts: "2026-12-15T01:00:00Z".to_string(),
            kind: "deploy_done".to_string(),
            priority: Some(NotificationPriority::Info),
            ticket_gid: None,
            title: "배포 완료".to_string(),
            body: String::new(),
            href: "#deploy".to_string(),
            pr_url: None,
            ticket_key: None,
            ticket_url: None,
        },
        resolved_priority: NotificationPriority::Info,
        profile_id: "srv-a".to_string(),
        profile_name: "서버 A".to_string(),
        profile_color: ProfileColor::Primary,
        profile_host: "127.0.0.1".to_string(),
        composite_key: "srv-a:n:77".to_string(),
    };
    let info_res =
        mark_multi_profile_info_read(&http, std::slice::from_ref(&info_alert), &inputs).await;
    assert!(info_res.errors.is_empty());
    assert_eq!(info_res.succeeded_profile_ids, vec!["srv-a"]);

    let all_res = mark_multi_profile_all_read(&http, &[], &[info_alert], false, &inputs).await;
    assert!(all_res.errors.is_empty());

    {
        let recorded = reqs_a.lock().unwrap();
        assert!(
            recorded
                .iter()
                .any(|r| { r.path == "/api/notifications/read" && r.body.contains("\"id\":42") })
        );
        assert!(recorded.iter().any(|r| {
            r.path == "/api/chat/read"
                && r.body.contains("\"id\":\"c1\"")
                && r.body.contains("\"upto\":19")
        }));
        assert!(recorded.iter().any(|r| {
            r.path == "/api/notifications/read-all"
                && r.body.contains("\"upto\":77")
                && r.body.contains("\"info\"")
        }));
        assert!(recorded.iter().any(|r| {
            r.path == "/api/chat/read-all"
                && r.body.contains("\"notifications_upto\":77")
                && r.body.contains("\"action\"")
        }));
    }

    // Verify MultiInboxHub::sync_profiles resets stale Unauthorized state when token updates.
    let unauthorized_profile = ServerProfile {
        id: "srv-reauth".to_string(),
        name: "재인증".to_string(),
        url: "https://remote.example.com".to_string(),
        color: ProfileColor::Info,
        login: None,
        meta: None,
        meta_legacy: false,
    };
    let hub = MultiInboxHub::new(vec![MultiInboxProfileInput::new(
        unauthorized_profile.clone(),
        None,
    )])
    .expect("hub");
    assert_eq!(
        hub.snapshot().await.states["srv-reauth"].status,
        ProfileConnectionStatus::Unauthorized
    );
    hub.sync_profiles(vec![MultiInboxProfileInput::new(
        unauthorized_profile,
        Some("new-tok".to_string()),
    )])
    .await;
    assert_eq!(
        hub.snapshot().await.states["srv-reauth"].status,
        ProfileConnectionStatus::Idle
    );
}

#[tokio::test]
async fn active_profile_session_isolates_streams_across_switches() {
    let (url_a, _, _) = spawn_mock_server(|req| match req.path.as_str() {
        "/api/meta" => MockReply::json(
            200,
            serde_json::json!({
                "name": "Server A",
                "version": "v0.5.50",
                "api_version": 1,
                "mode": "host",
                "capabilities": ["bearer_auth", "fetch_sse", "file_token"]
            }),
        ),
        "/api/state" => MockReply::json(
            200,
            serde_json::json!({"tickets": [{"gid": "a1", "key": "TP-1", "name": "A"}]}),
        ),
        "/api/stream" => MockReply::sse(vec![
            b"event: ready\ndata: {\"topics\":[\"state\"],\"version\":1}\n\n",
        ]),
        _ => MockReply::json(404, serde_json::json!({})),
    })
    .await;

    let (url_b, _, _) = spawn_mock_server(|req| match req.path.as_str() {
        "/api/meta" => MockReply::json(
            200,
            serde_json::json!({
                "name": "Server B",
                "version": "v0.5.51",
                "api_version": 1,
                "mode": "docker",
                "capabilities": ["bearer_auth", "fetch_sse", "file_token"]
            }),
        ),
        "/api/state" => MockReply::json(
            200,
            serde_json::json!({"tickets": [{"gid": "b1", "key": "TP-2", "name": "B"}]}),
        ),
        "/api/stream" => MockReply::sse(vec![
            b"event: ready\ndata: {\"topics\":[\"state\"],\"version\":1}\n\n",
            b"event: update\ndata: {\"topics\":[\"projects\"],\"version\":2}\n\n",
        ]),
        _ => MockReply::json(404, serde_json::json!({})),
    })
    .await;

    let session = ActiveProfileSession::new().expect("session");
    let mut rx = session.subscribe();

    let input_a = MultiInboxProfileInput::new(
        ServerProfile {
            id: "srv-a".to_string(),
            name: "A".to_string(),
            url: url_a,
            color: ProfileColor::Primary,
            login: None,
            meta: None,
            meta_legacy: false,
        },
        Some("tok-a".to_string()),
    );
    let gen_a = session.switch_profile(Some(input_a)).await;
    assert_eq!(gen_a, 1);

    let input_b = MultiInboxProfileInput::new(
        ServerProfile {
            id: "srv-b".to_string(),
            name: "B".to_string(),
            url: url_b,
            color: ProfileColor::Info,
            login: None,
            meta: None,
            meta_legacy: false,
        },
        Some("tok-b".to_string()),
    );
    let gen_b = session.switch_profile(Some(input_b)).await;
    assert_eq!(gen_b, 2);
    assert!(!session.is_current_generation(gen_a));
    assert!(session.is_current_generation(gen_b));

    let state_b = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            match rx.recv().await {
                Ok(ActiveProfileStreamEvent::StateUpdated {
                    generation,
                    profile_id,
                    state,
                }) if session.is_current_generation(generation) && profile_id == "srv-b" => {
                    return state;
                }
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(e) => panic!("stream closed: {e}"),
            }
        }
    })
    .await
    .expect("timed out waiting for server B state");

    assert_eq!(state_b.tickets.len(), 1);
    assert_eq!(state_b.tickets[0].key, "TP-2");
    session.shutdown().await;
}

#[tokio::test]
async fn active_profile_session_refreshes_meta_on_sse_reconnect() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let meta_calls = Arc::new(AtomicUsize::new(0));
    let meta_calls_srv = meta_calls.clone();
    let (url, _, _) = spawn_mock_server(move |req| match req.path.as_str() {
        "/api/meta" => {
            let n = meta_calls_srv.fetch_add(1, Ordering::SeqCst);
            let version = if n == 0 { "v0.7.0" } else { "v0.7.1" };
            MockReply::json(
                200,
                serde_json::json!({
                    "name": "Server A",
                    "version": version,
                    "api_version": 1,
                    "mode": "host",
                    "capabilities": ["bearer_auth", "fetch_sse", "file_token"]
                }),
            )
        }
        "/api/state" => MockReply::json(200, serde_json::json!({"tickets": []})),
        "/api/stream" => MockReply::sse(vec![
            b"event: ready\ndata: {\"topics\":[\"state\"],\"version\":1}\n\n",
        ]),
        _ => MockReply::json(404, serde_json::json!({})),
    })
    .await;

    let session = ActiveProfileSession::new().expect("session");
    let mut rx = session.subscribe();

    let input = MultiInboxProfileInput::new(
        ServerProfile {
            id: "srv-reconnect".to_string(),
            name: "Reconnect".to_string(),
            url,
            color: ProfileColor::Primary,
            login: None,
            meta: None,
            meta_legacy: false,
        },
        Some("tok-1".to_string()),
    );
    let gen_id = session.switch_profile(Some(input)).await;

    let versions = tokio::time::timeout(std::time::Duration::from_secs(6), async {
        let mut seen = Vec::new();
        while seen.len() < 2 {
            match rx.recv().await {
                Ok(ActiveProfileStreamEvent::MetaUpdated {
                    generation,
                    profile_id,
                    probe: ServerMetaProbe::Ok(meta),
                }) if generation == gen_id && profile_id == "srv-reconnect" => {
                    seen.push(meta.version);
                }
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(e) => panic!("stream closed: {e}"),
            }
        }
        seen
    })
    .await
    .expect("timed out waiting for reconnect MetaUpdated");

    assert_eq!(versions, vec!["v0.7.0".to_string(), "v0.7.1".to_string()]);
    session.shutdown().await;
}

#[test]
fn ui_scale_normalization_stepping_and_persistence() {
    assert_eq!(normalize_ui_scale_percent(0), MIN_UI_SCALE_PERCENT);
    assert_eq!(normalize_ui_scale_percent(85), 90);
    assert_eq!(normalize_ui_scale_percent(90), 90);
    assert_eq!(normalize_ui_scale_percent(94), 90);
    assert_eq!(normalize_ui_scale_percent(95), 100);
    assert_eq!(normalize_ui_scale_percent(100), 100);
    assert_eq!(normalize_ui_scale_percent(116), 120);
    assert_eq!(normalize_ui_scale_percent(140), 140);
    assert_eq!(normalize_ui_scale_percent(250), MAX_UI_SCALE_PERCENT);

    assert_eq!(step_ui_scale_up(90), 100);
    assert_eq!(step_ui_scale_up(100), 110);
    assert_eq!(step_ui_scale_up(130), 140);
    assert_eq!(step_ui_scale_up(140), 140);

    assert_eq!(step_ui_scale_down(140), 130);
    assert_eq!(step_ui_scale_down(100), 90);
    assert_eq!(step_ui_scale_down(90), 90);

    let config = Arc::new(MemoryConfigBackend::new());
    let tokens = Arc::new(MemoryTokenStore::new());
    let store = ProfileStore::open(config.clone(), tokens.clone()).expect("open");
    assert_eq!(store.ui_scale_percent(), DEFAULT_UI_SCALE_PERCENT);

    assert_eq!(store.set_ui_scale_percent(120).expect("set 120"), 120);
    assert_eq!(store.ui_scale_percent(), 120);

    // Reload from same config backend simulates app restart.
    let reopened = ProfileStore::open(config.clone(), tokens.clone()).expect("reopen");
    assert_eq!(reopened.ui_scale_percent(), 120);

    // Resetting to 100% persists cleanly and omits the default field.
    assert_eq!(
        reopened
            .set_ui_scale_percent(DEFAULT_UI_SCALE_PERCENT)
            .expect("reset 100"),
        100
    );
    assert_eq!(reopened.ui_scale_percent(), 100);
    let json = config.snapshot().expect("persisted json");
    assert!(!json.contains("ui_scale_percent"));

    let reopened_again = ProfileStore::open(config, tokens).expect("reopen again");
    assert_eq!(reopened_again.ui_scale_percent(), 100);
}

#[test]
fn theme_id_normalizes_and_persists_in_profile_store() {
    assert_eq!(normalize_theme_id(None), None);
    assert_eq!(normalize_theme_id(Some("")), None);
    assert_eq!(normalize_theme_id(Some("  ")), None);
    assert_eq!(normalize_theme_id(Some("auto")), None);
    assert_eq!(normalize_theme_id(Some("AUTO")), None);
    assert_eq!(normalize_theme_id(Some("dark")), Some("dark".to_string()));
    assert_eq!(
        normalize_theme_id(Some("  corp-dark  ")),
        Some("corp-dark".to_string())
    );

    let config = Arc::new(MemoryConfigBackend::new());
    let tokens = Arc::new(MemoryTokenStore::new());
    let store = ProfileStore::open(config.clone(), tokens.clone()).expect("open");
    assert_eq!(store.theme_id(), None);

    assert_eq!(
        store.set_theme_id(Some("corp-dark")).expect("set corp-dark"),
        Some("corp-dark".to_string())
    );
    assert_eq!(store.theme_id(), Some("corp-dark".to_string()));

    let reopened = ProfileStore::open(config.clone(), tokens.clone()).expect("reopen");
    assert_eq!(reopened.theme_id(), Some("corp-dark".to_string()));

    // Resetting to auto omits the default field from persisted JSON.
    assert_eq!(reopened.set_theme_id(Some("auto")).expect("reset"), None);
    assert_eq!(reopened.theme_id(), None);
    let json = config.snapshot().expect("persisted json");
    assert!(!json.contains("theme_id"));
}

#[tokio::test]
async fn tp_client_fetches_and_filters_themes() {
    let (base_url, _recorded, _handle) = spawn_mock_server(|req| {
        if req.method == "GET" && req.path == "/api/themes" {
            MockReply::json(
                200,
                serde_json::json!({
                    "selected": "corp",
                    "user_dir": "/home/user/tp-work/themes",
                    "themes": [
                        {
                            "id": "light",
                            "file": "light.json",
                            "name": "Light",
                            "base": "light",
                            "builtin": true,
                            "tokens": {},
                            "warnings": [],
                            "ok": true
                        },
                        {
                            "id": "corp",
                            "file": "corp.json",
                            "name": "Corp Dark",
                            "base": "dark",
                            "builtin": false,
                            "tokens": { "color-primary": "#112233" },
                            "warnings": [],
                            "ok": true
                        },
                        {
                            "id": "broken",
                            "file": "broken.json",
                            "name": "broken",
                            "base": "light",
                            "builtin": false,
                            "tokens": {},
                            "warnings": ["JSON parse error"],
                            "ok": false
                        }
                    ]
                }),
            )
        } else {
            MockReply::json(404, serde_json::json!({ "error": "not found" }))
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, None)).expect("client");
    let list = client.get_themes().await.expect("get_themes");
    assert_eq!(list.selected, "corp");
    assert_eq!(list.user_dir, "/home/user/tp-work/themes");
    assert_eq!(list.themes.len(), 3);
    assert!(list.find_usable("corp").is_some());
    assert!(list.find_usable("broken").is_none());

    let custom: Vec<_> = list.custom_themes().collect();
    assert_eq!(custom.len(), 1);
    assert_eq!(custom[0].id, "corp");
    assert!(custom[0].is_dark_base());

    let warnings: Vec<_> = list.warning_themes().collect();
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].id, "broken");
}

#[tokio::test]
async fn tp_client_sends_origin_header_on_login_requests() {
    let (base_url, recorded, _handle) = spawn_mock_server(|req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/api/lan/login") | ("POST", "/prefix/api/lan/login") => MockReply::json(
            200,
            serde_json::json!({
                "id": "p-origin",
                "user_code": "WXYZ-1234",
                "verification_uri": "https://github.com/login/device",
                "interval": 5,
                "expires_in": 900
            }),
        ),
        ("POST", "/api/lan/login/poll") | ("POST", "/prefix/api/lan/login/poll") => {
            MockReply::json(200, serde_json::json!({"pending": true, "interval": 5}))
        }
        ("POST", "/api/refresh") => MockReply::json(200, serde_json::json!({"ok": true})),
        ("GET", "/api/lan/me") => {
            MockReply::json(200, serde_json::json!({"local": false, "login": null}))
        }
        _ => MockReply::json(404, serde_json::json!({"error": "not found"})),
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(&base_url, None)).expect("client");
    let start = client.login_start().await.expect("login_start");
    let poll = client.login_poll(&start.id).await.expect("login_poll");
    assert_eq!(poll, DeviceLoginPollResult::Pending { interval: 5 });
    let _ = client.lan_me().await.expect("lan_me");
    let _ = client
        .with_token(Some("tok-123".to_string()))
        .refresh()
        .await
        .expect("refresh");

    let prefixed_client =
        TpClient::new(ApiClientConfig::new(format!("{base_url}/prefix"), None)).expect("prefixed");
    let prefixed_start = prefixed_client
        .login_start()
        .await
        .expect("prefixed login_start");
    let _ = prefixed_client
        .login_poll(&prefixed_start.id)
        .await
        .expect("prefixed login_poll");

    let reqs = recorded.lock().unwrap();
    let find = |method: &str, path: &str| {
        reqs.iter()
            .find(|r| r.method == method && r.path == path)
            .unwrap_or_else(|| panic!("missing recorded request {method} {path}"))
    };

    assert_eq!(
        find("POST", "/api/lan/login").headers.get("origin").map(String::as_str),
        Some(base_url.as_str())
    );
    assert_eq!(
        find("POST", "/api/lan/login/poll")
            .headers
            .get("origin")
            .map(String::as_str),
        Some(base_url.as_str())
    );
    assert_eq!(find("GET", "/api/lan/me").headers.get("origin"), None);
    assert_eq!(find("POST", "/api/refresh").headers.get("origin"), None);
    assert_eq!(
        find("POST", "/prefix/api/lan/login")
            .headers
            .get("origin")
            .map(String::as_str),
        Some(base_url.as_str())
    );
    assert_eq!(
        find("POST", "/prefix/api/lan/login/poll")
            .headers
            .get("origin")
            .map(String::as_str),
        Some(base_url.as_str())
    );
}

#[test]
fn starred_projects_save_load_toggle_and_profile_isolation() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("tp-core-starred-{nanos}"));
    let config_path = dir.join("profiles.json");
    let config = Arc::new(FileConfigBackend::new(&config_path));
    let tokens = Arc::new(MemoryTokenStore::new());
    let store = ProfileStore::open(config.clone(), tokens.clone()).expect("open store");

    let prof_a = store
        .upsert(UpsertProfileInput {
            id: Some("srv-a".to_string()),
            name: "Server A".to_string(),
            url: "https://a.example.com".to_string(),
            color: ProfileColor::Primary,
            token: None,
            login: None,
            meta: None,
            meta_legacy: None,
        })
        .expect("upsert a");
    let prof_b = store
        .upsert(UpsertProfileInput {
            id: Some("srv-b".to_string()),
            name: "Server B".to_string(),
            url: "https://b.example.com".to_string(),
            color: ProfileColor::Info,
            token: None,
            login: None,
            meta: None,
            meta_legacy: None,
        })
        .expect("upsert b");

    assert!(store.starred_projects(&prof_a.id).is_empty());
    assert!(!store.is_project_starred(&prof_a.id, "proj-1"));

    // Toggle on
    assert!(store.toggle_starred_project(&prof_a.id, "proj-1").expect("star 1"));
    assert!(store.toggle_starred_project(&prof_a.id, "proj-2").expect("star 2"));
    assert!(store.is_project_starred(&prof_a.id, "proj-1"));
    assert_eq!(
        store.starred_projects(&prof_a.id),
        vec!["proj-1".to_string(), "proj-2".to_string()]
    );
    // Profile B is isolated
    assert!(store.starred_projects(&prof_b.id).is_empty());
    assert!(!store.is_project_starred(&prof_b.id, "proj-1"));

    // Star a different project in profile B
    assert!(store.toggle_starred_project(&prof_b.id, "proj-b").expect("star b"));
    assert_eq!(store.starred_projects(&prof_b.id), vec!["proj-b".to_string()]);

    // Toggle off
    assert!(!store.toggle_starred_project(&prof_a.id, "proj-1").expect("unstar 1"));
    assert!(!store.is_project_starred(&prof_a.id, "proj-1"));
    assert_eq!(store.starred_projects(&prof_a.id), vec!["proj-2".to_string()]);

    // Persistence round-trip via FileConfigBackend
    let reopened = ProfileStore::open(config.clone(), tokens.clone()).expect("reopen store");
    assert_eq!(reopened.starred_projects(&prof_a.id), vec!["proj-2".to_string()]);
    assert_eq!(reopened.starred_projects(&prof_b.id), vec!["proj-b".to_string()]);

    // Normalization on set_starred_projects (trim, dedup, skip empties)
    let normalized = reopened
        .set_starred_projects(
            &prof_a.id,
            vec![
                "  ".to_string(),
                " proj-3 ".to_string(),
                "proj-2".to_string(),
                "proj-3".to_string(),
            ],
        )
        .expect("set starred");
    assert_eq!(normalized, vec!["proj-3".to_string(), "proj-2".to_string()]);

    // Unknown profile returns ProfileNotFound
    assert!(matches!(
        reopened.toggle_starred_project("missing", "proj-1"),
        Err(CoreError::ProfileNotFound(_))
    ));

    // Deleting a profile removes its starred projects from persistence
    assert!(reopened.delete(&prof_a.id).expect("delete a"));
    assert!(reopened.starred_projects(&prof_a.id).is_empty());
    let after_delete = ProfileStore::open(config, tokens).expect("reopen after delete");
    assert!(after_delete.starred_projects(&prof_a.id).is_empty());
    assert_eq!(
        after_delete.starred_projects(&prof_b.id),
        vec!["proj-b".to_string()]
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sort_projects_with_stars_prioritizes_starred_and_recent_activity() {
    let make_proj = |id: &str, name: &str, last_at: Option<&str>| tp_core::Project {
        id: id.to_string(),
        name: name.to_string(),
        last_at: last_at.map(str::to_string),
        ..tp_core::Project::default()
    };
    let projects = vec![
        make_proj("p1", "Alpha", Some("2026-12-10T10:00:00Z")),
        make_proj("p2", "Beta", Some("2026-12-14T10:00:00Z")),
        make_proj("p3", "Gamma", None),
        make_proj("p4", "Delta", Some("2026-12-12T10:00:00Z")),
    ];

    let sorted = tp_core::sort_projects_with_stars(&projects, &["p3".to_string(), "p1".to_string()]);
    let ids: Vec<&str> = sorted.iter().map(|p| p.id.as_str()).collect();
    // Starred first (p1 has newer last_at than p3), then unstarred (p2 newer than p4)
    assert_eq!(ids, vec!["p1", "p3", "p2", "p4"]);
}

#[test]
fn project_board_snapshot_filters_by_project_map_and_repos() {
    let now = chrono::Utc::now();
    let project_a = tp_core::Project {
        id: "proj-a".to_string(),
        name: "Project A".to_string(),
        repos: vec![tp_core::ProjectRepo {
            name: "repo-a".to_string(),
            ..tp_core::ProjectRepo::default()
        }],
        ..tp_core::Project::default()
    };
    let project_b = tp_core::Project {
        id: "proj-b".to_string(),
        name: "Project B".to_string(),
        repos: vec![tp_core::ProjectRepo {
            name: "repo-b".to_string(),
            ..tp_core::ProjectRepo::default()
        }],
        ..tp_core::Project::default()
    };

    let state = tp_core::DashboardState {
        project_map: vec![tp_core::ProjectMapRow {
            project_id: "proj-a".to_string(),
            project_gid: Some("asana-a".to_string()),
            project_name: "Asana A".to_string(),
            repo: Some("repo-a".to_string()),
            ..tp_core::ProjectMapRow::default()
        }],
        tickets: vec![
            // Mapped to proj-a via project_gid
            tp_core::Ticket {
                gid: "t1".to_string(),
                key: "TP-1".to_string(),
                name: "Mapped A".to_string(),
                project_gid: Some("asana-a".to_string()),
                stage: "in_progress".to_string(),
                ..tp_core::Ticket::default()
            },
            // Unmapped GitHub ticket belonging to repo-a via repo_override
            tp_core::Ticket {
                gid: "t2".to_string(),
                key: "TP-2".to_string(),
                name: "Repo Override A".to_string(),
                repo_override: Some("repo-a".to_string()),
                stage: "queued".to_string(),
                ..tp_core::Ticket::default()
            },
            // Belongs to repo-b via run
            tp_core::Ticket {
                gid: "t3".to_string(),
                key: "TP-3".to_string(),
                name: "Run B".to_string(),
                stage: "pr_open".to_string(),
                ..tp_core::Ticket::default()
            },
        ],
        runs: vec![tp_core::Run {
            id: 1,
            ticket_gid: "t3".to_string(),
            repo: "repo-b".to_string(),
            ..tp_core::Run::default()
        }],
        ..tp_core::DashboardState::default()
    };

    let snap_a = tp_core::build_project_board_snapshot(&state, &project_a, now);
    assert!(snap_a.has_any_tracked_tickets);
    assert_eq!(snap_a.summary.tracked_total, 2);

    let snap_b = tp_core::build_project_board_snapshot(&state, &project_b, now);
    assert!(snap_b.has_any_tracked_tickets);
    assert_eq!(snap_b.summary.tracked_total, 1);
}

#[tokio::test]
async fn app_updater_checks_releases_streams_download_and_enforces_sha256() {
    let payload: Vec<u8> = b"toothpaste-desktop-binary-payload-for-sha256-test".repeat(64);
    let tmp_dir = std::env::temp_dir().join(format!(
        "tp-core-test-sha-{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let probe_file = tmp_dir.join("probe.bin");
    std::fs::write(&probe_file, &payload).expect("write probe");
    let valid_sha = tp_core::compute_file_sha256(&probe_file).expect("compute sha256");
    let _ = std::fs::remove_dir_all(&tmp_dir);

    let payload_for_server = payload.clone();
    let valid_sums = format!("{valid_sha}  toothpaste-v0.6.2-macos-arm64.app.tar.gz\n");
    let bad_sums = format!(
        "{}  toothpaste-v0.6.2-macos-arm64.app.tar.gz\n",
        "f".repeat(64)
    );

    let base_url_slot: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let base_url_for_handler = base_url_slot.clone();
    let (base_url, recorded, server_handle) = spawn_mock_server(move |req| {
        let base = base_url_for_handler.lock().unwrap().clone();
        match req.path.as_str() {
            "/repos/bini59/toothpaste/releases?per_page=20" => MockReply::json(
                200,
                serde_json::json!([
                    {
                        "tag_name": "v0.6.3",
                        "name": "Server only v0.6.3",
                        "body": "Backend change only",
                        "html_url": "https://github.com/bini59/toothpaste/releases/tag/v0.6.3",
                        "draft": false,
                        "prerelease": false,
                        "assets": [
                            {
                                "name": "web-dist.tar.gz",
                                "browser_download_url": format!("{base}/dl/web-dist.tar.gz"),
                                "size": 100
                            }
                        ]
                    },
                    {
                        "tag_name": "v0.6.2",
                        "name": "Desktop v0.6.2",
                        "body": "## Desktop\n- In-app updater",
                        "html_url": "https://github.com/bini59/toothpaste/releases/tag/v0.6.2",
                        "published_at": "2026-12-15T00:00:00Z",
                        "draft": false,
                        "prerelease": false,
                        "assets": [
                            {
                                "name": "toothpaste-v0.6.2-macos-arm64.app.tar.gz",
                                "browser_download_url": format!("{base}/dl/app.tar.gz"),
                                "size": payload_for_server.len()
                            },
                            {
                                "name": "desktop-SHA256SUMS.txt",
                                "browser_download_url": format!("{base}/dl/desktop-SHA256SUMS.txt"),
                                "size": valid_sums.len()
                            }
                        ]
                    }
                ]),
            ),
            "/dl/desktop-SHA256SUMS.txt" => MockReply::Raw {
                status: 200,
                content_type: "text/plain".to_string(),
                chunks: vec![valid_sums.as_bytes().to_vec()],
            },
            "/dl/bad-SHA256SUMS.txt" => MockReply::Raw {
                status: 200,
                content_type: "text/plain".to_string(),
                chunks: vec![bad_sums.as_bytes().to_vec()],
            },
            "/dl/app.tar.gz" => {
                let mid = payload_for_server.len() / 2;
                MockReply::Raw {
                    status: 200,
                    content_type: "application/octet-stream".to_string(),
                    chunks: vec![
                        payload_for_server[..mid].to_vec(),
                        payload_for_server[mid..].to_vec(),
                    ],
                }
            }
            _ => MockReply::json(404, serde_json::json!({"message": "not found"})),
        }
    })
    .await;
    *base_url_slot.lock().unwrap() = base_url.clone();

    let updater = tp_core::AppUpdater::with_endpoint(
        reqwest::Client::new(),
        base_url.clone(),
        "bini59/toothpaste",
    );

    let check = updater
        .check_for_update("v0.6.1", tp_core::DesktopPlatform::MacosArm64)
        .await
        .expect("check_for_update");
    assert!(check.update_available);
    let release = check.latest.expect("latest desktop release");
    assert_eq!(release.tag_name, "v0.6.2");

    // Same version -> not available
    let same = updater
        .check_for_update("v0.6.2", tp_core::DesktopPlatform::MacosArm64)
        .await
        .expect("same version check");
    assert!(!same.update_available);

    // Valid checksum streaming download
    let mut progress_points = Vec::new();
    let downloaded = updater
        .download_and_verify(&release, |p| progress_points.push(p))
        .await
        .expect("valid download");
    assert!(downloaded.verified);
    assert_eq!(downloaded.sha256, valid_sha);
    assert!(downloaded.archive_path.is_file());
    assert!(progress_points.len() >= 2);
    assert_eq!(
        progress_points.last().map(|p| p.downloaded_bytes),
        Some(payload.len() as u64)
    );
    let _ = std::fs::remove_dir_all(&downloaded.temp_dir);

    // Mismatched checksum must fail and clean up
    let mut tampered_release = release.clone();
    tampered_release.checksum_asset = Some(tp_core::ReleaseAssetInfo {
        name: "desktop-SHA256SUMS.txt".to_string(),
        download_url: format!("{base_url}/dl/bad-SHA256SUMS.txt"),
        size: 128,
    });
    let err = updater
        .download_and_verify(&tampered_release, |_| {})
        .await
        .expect_err("checksum mismatch must fail");
    assert!(err.to_string().contains("무결성 검증"));

    assert!(!recorded.lock().unwrap().is_empty());
    server_handle.abort();
}

#[tokio::test]
async fn dev_server_api_check_start_port_conflict_and_stop() {
    let (base_url, recorded, handle) = spawn_mock_server(|req| {
        let body_json: serde_json::Value =
            serde_json::from_str(&req.body).unwrap_or(serde_json::Value::Null);
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/dev/check") => MockReply::json(
                200,
                serde_json::json!({
                    "ok": true,
                    "path": "/tmp/wt/ms-406",
                    "repo": "toothpaste",
                    "notes": ["worktree ready"],
                    "env": {
                        "files": [".env"],
                        "copied": [".env"],
                        "missing": {},
                        "warnings": []
                    },
                    "cmd": "npm run dev -- --port {port}",
                    "how": "package.json",
                    "port": 5173,
                    "fixed": false,
                    "busy": [],
                    "ours": false,
                    "free": 5174
                }),
            ),
            ("POST", "/api/dev/start") => {
                let port = body_json.get("port").and_then(|v| v.as_u64()).unwrap_or(5173);
                let kill = body_json.get("kill").and_then(|v| v.as_bool()).unwrap_or(false);
                if port == 5173 && !kill {
                    MockReply::json(
                        409,
                        serde_json::json!({
                            "error": "5173 포트가 이미 열려 있어요",
                            "conflict": {
                                "port": 5173,
                                "busy": [{ "pid": 4242, "cmd": "vite --port 5173", "cwd": "/tmp/other" }],
                                "free": 5174
                            }
                        }),
                    )
                } else {
                    MockReply::json(
                        200,
                        serde_json::json!({
                            "ok": true,
                            "server": {
                                "gid": "ms:gh:acme/app#406:app",
                                "repo": "toothpaste",
                                "path": "/tmp/wt/ms-406",
                                "port": port,
                                "pid": 9001,
                                "log": "/tmp/dev.log",
                                "cmd": "npm run dev",
                                "started": "2026-12-15T12:00:00Z",
                                "alive": true,
                                "listening": true,
                                "tail": "ready"
                            }
                        }),
                    )
                }
            }
            ("POST", "/api/dev/stop") => MockReply::json(200, serde_json::json!({ "ok": true })),
            _ => MockReply::json(404, serde_json::json!({ "error": "not found" })),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, Some("tok".into()))).unwrap();
    let gid = "ms:gh:acme/app#406:app";

    let check = client.dev_check(gid).await.expect("dev_check");
    assert_eq!(check.repo, "toothpaste");
    assert_eq!(check.port, 5173);
    assert_eq!(check.free, Some(5174));
    assert_eq!(check.env.files, vec![".env"]);

    // 409 PortConflict when port 5173 is busy and kill=false
    let err = client
        .dev_start(gid, Some(5173), false)
        .await
        .expect_err("expected PortConflict");
    match err {
        CoreError::PortConflict { message, conflict } => {
            assert!(message.contains("5173"));
            assert_eq!(conflict.port, 5173);
            assert_eq!(conflict.free, 5174);
            assert_eq!(conflict.busy.len(), 1);
            assert_eq!(conflict.busy[0].pid, Some(4242));
        }
        other => panic!("expected PortConflict, got {other:?}"),
    }

    // Retry with kill=true succeeds
    let srv_killed = client
        .dev_start(gid, Some(5173), true)
        .await
        .expect("dev_start kill=true");
    assert_eq!(srv_killed.port, 5173);
    assert!(srv_killed.listening);

    // Retry on free port succeeds
    let srv_alt = client
        .dev_start(gid, Some(5174), false)
        .await
        .expect("dev_start alt port");
    assert_eq!(srv_alt.port, 5174);

    // Stop succeeds
    let stopped = client.dev_stop(gid).await.expect("dev_stop");
    assert!(stopped.ok);

    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 5);
    assert_eq!(reqs[0].path, "/api/dev/check");
    assert_eq!(reqs[4].path, "/api/dev/stop");
    handle.abort();
}

#[tokio::test]
async fn deploy_bump_serialization_and_milestone_done_conflict_force_cancel() {
    let (base_url, recorded, handle) = spawn_mock_server(|req| {
        let body_json: serde_json::Value =
            serde_json::from_str(&req.body).unwrap_or(serde_json::Value::Null);
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/deploy") => MockReply::json(200, serde_json::json!({ "ok": true })),
            ("POST", "/api/deploy-cancel") => {
                MockReply::json(200, serde_json::json!({ "ok": true }))
            }
            ("POST", "/api/release-hold") => {
                MockReply::json(200, serde_json::json!({ "ok": true }))
            }
            ("POST", "/api/milestone-done") => {
                let cancel = body_json.get("cancel").and_then(|v| v.as_bool()).unwrap_or(false);
                let force = body_json.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
                if !cancel && !force {
                    MockReply::json(
                        409,
                        serde_json::json!({
                            "error": "다른 담당자 작업 2개 진행 중",
                            "code": "other_subtasks_in_progress",
                            "count": 2,
                            "other_subtasks": [
                                {
                                    "gid": "notion:sub-1",
                                    "key": "SUB-1",
                                    "title": "결제 화면 연동",
                                    "url": "https://notion.so/sub-1",
                                    "status": "In Progress",
                                    "assignees": ["Alice"]
                                },
                                {
                                    "gid": "notion:sub-2",
                                    "key": "SUB-2",
                                    "title": "알림 권한 처리",
                                    "url": null,
                                    "status": null,
                                    "assignees": []
                                }
                            ]
                        }),
                    )
                } else {
                    MockReply::json(200, serde_json::json!({ "ok": true }))
                }
            }
            _ => MockReply::json(404, serde_json::json!({ "error": "not found" })),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, Some("tok".into()))).unwrap();

    // 1. Deploy without bump omits bump field
    client
        .deploy(&DeployRequest {
            mode: "staging".to_string(),
            ticket: Some("t1".to_string()),
            repo: None,
            pr_url: None,
            bump: None,
        })
        .await
        .expect("deploy staging");

    // 2. Deploy with minor bump serializes "bump":"minor"
    client
        .deploy(&DeployRequest {
            mode: "all".to_string(),
            ticket: None,
            repo: Some("toothpaste".to_string()),
            pr_url: None,
            bump: Some(tp_core::VersionBump::Minor),
        })
        .await
        .expect("deploy all minor");

    // 3. Deploy promote with major bump
    client
        .deploy(&DeployRequest {
            mode: "promote".to_string(),
            ticket: Some("t2".to_string()),
            repo: None,
            pr_url: Some("https://github.com/org/repo/pull/9".to_string()),
            bump: Some(tp_core::VersionBump::Major),
        })
        .await
        .expect("deploy promote major");

    client.cancel_deploy(77).await.expect("cancel deploy");
    client.set_release_hold(true).await.expect("hold true");

    // 4. milestone_done conflict -> force -> cancel
    let err = client
        .milestone_done("notion:ms-1", false, false)
        .await
        .expect_err("expected OtherSubtasksInProgress");
    match err {
        CoreError::OtherSubtasksInProgress {
            message,
            count,
            subtasks,
        } => {
            assert!(message.contains("2개"));
            assert_eq!(count, 2);
            assert_eq!(subtasks.len(), 2);
            assert_eq!(subtasks[0].assignees, vec!["Alice"]);
            assert_eq!(subtasks[1].url, None);
        }
        other => panic!("expected OtherSubtasksInProgress, got {other:?}"),
    }

    client
        .milestone_done("notion:ms-1", false, true)
        .await
        .expect("milestone_done force=true");
    client
        .milestone_done("notion:ms-1", true, false)
        .await
        .expect("milestone_done cancel=true");

    let reqs = recorded.lock().unwrap();
    let body0: serde_json::Value = serde_json::from_str(&reqs[0].body).unwrap();
    assert!(body0.get("bump").is_none());
    let body1: serde_json::Value = serde_json::from_str(&reqs[1].body).unwrap();
    assert_eq!(body1["mode"], "all");
    assert_eq!(body1["repo"], "toothpaste");
    assert_eq!(body1["bump"], "minor");
    let body2: serde_json::Value = serde_json::from_str(&reqs[2].body).unwrap();
    assert_eq!(body2["mode"], "promote");
    assert_eq!(body2["bump"], "major");
    let body5: serde_json::Value = serde_json::from_str(&reqs[5].body).unwrap();
    assert!(body5.get("force").is_none());
    let body6: serde_json::Value = serde_json::from_str(&reqs[6].body).unwrap();
    assert_eq!(body6["force"], true);
    let body7: serde_json::Value = serde_json::from_str(&reqs[7].body).unwrap();
    assert_eq!(body7["cancel"], true);

    handle.abort();
}

#[tokio::test]
async fn fetch_agent_usage_and_attachment_bytes_and_send_files() {
    let (base_url, recorded, handle) = spawn_mock_server(|req| {
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/agents/usage") => MockReply::json(
                200,
                serde_json::json!({
                    "claude": {
                        "five_hour": { "utilization": 33.5, "resets_at": "2026-12-15T20:00:00Z" },
                        "seven_day": { "utilization": 12.0, "resets_at": "2026-12-20T00:00:00Z" },
                        "fetched_at": "2026-12-15T17:15:00Z",
                        "checked_at": "2026-12-15T17:15:00Z",
                        "error": null
                    },
                    "codex": {
                        "buckets": [{
                            "id": "b1",
                            "name": "Primary",
                            "windows": [
                                { "window": "primary", "windowDurationMins": 300, "remainingPercent": 70.0, "resetAt": 1797364800 }
                            ]
                        }],
                        "fetched_at": "2026-12-15T17:15:00Z",
                        "checked_at": "2026-12-15T17:15:00Z",
                        "error": null
                    }
                }),
            ),
            ("GET", "/api/chat/file?id=c1&name=demo.html") => MockReply::Raw {
                status: 200,
                content_type: "text/html".to_string(),
                chunks: vec![b"<h1>hello</h1>".to_vec()],
            },
            ("POST", "/api/chat/send") => MockReply::json(200, serde_json::json!({ "ok": true, "turn": 3 })),
            _ => MockReply::json(404, serde_json::json!({ "error": "not found" })),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(&base_url, Some("tok-415".to_string())))
        .expect("client");

    let usage = client.fetch_agent_usage().await.expect("fetch_agent_usage");
    let rows = tp_core::build_usage_card_rows(&usage, chrono::Utc::now());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, "Claude");
    assert_eq!(rows[0].meters[0].used_percent, Some(33.5));
    assert_eq!(rows[1].name, "Codex");
    assert_eq!(rows[1].meters[0].used_percent, Some(30.0));

    let bytes = client
        .fetch_attachment_bytes("/api/chat/file?id=c1&name=demo.html", 1024)
        .await
        .expect("fetch_attachment_bytes");
    assert_eq!(bytes, b"<h1>hello</h1>");

    let too_big = client
        .fetch_attachment_bytes("/api/chat/file?id=c1&name=demo.html", 4)
        .await
        .expect_err("should enforce max_bytes");
    assert!(too_big.to_string().contains("초과"));

    let drafts = vec![tp_core::DraftAttachment {
        name: "note.txt".to_string(),
        content_type: "text/plain".to_string(),
        bytes: b"hello".to_vec(),
        is_image: false,
    }];
    let send_files = tp_core::build_chat_send_files(&drafts).expect("send files");
    let sent = client
        .send_chat_message("c1", "첨부 확인", &send_files)
        .await
        .expect("send_chat_message");
    assert_eq!(sent.turn, 3);

    let reqs = recorded.lock().unwrap();
    let send_req = reqs
        .iter()
        .find(|r| r.path == "/api/chat/send")
        .expect("send request recorded");
    let send_body: serde_json::Value = serde_json::from_str(&send_req.body).unwrap();
    assert_eq!(send_body["files"][0]["name"], "note.txt");
    assert_eq!(send_body["files"][0]["data"], "aGVsbG8=");

    handle.abort();
}

#[tokio::test]
async fn routines_and_builder_api_round_trip() {
    let sample_routine = serde_json::json!({
        "id": "rt-1",
        "name": "매일 PR 요약",
        "description": "열린 PR 점검",
        "enabled": true,
        "schedule_kind": "daily",
        "schedule_spec": { "hour": 9, "minute": 0 },
        "timezone": "Asia/Seoul",
        "prompt": "열린 PR을 요약해 줘",
        "project_id": "proj-1",
        "repo": "bini59/toothpaste",
        "agent": { "tool": "claude", "model": "sonnet", "effort": "high" },
        "timeout_min": 30,
        "notify_mode": "on_change",
        "builder_chat_id": "bc-1",
        "last_run_at": "2026-12-15T00:00:00Z",
        "next_run_at": "2026-12-16T00:00:00Z",
        "last_status": "completed",
        "created_at": "2026-12-01T00:00:00Z",
        "updated_at": "2026-12-15T00:00:00Z",
        "running": false
    });
    let sample_run = serde_json::json!({
        "id": 101,
        "routine_id": "rt-1",
        "routine_name": "매일 PR 요약",
        "trigger": "manual",
        "status": "running",
        "handle": "h-1",
        "log_path": "/tmp/run-101.log",
        "started_at": "2026-12-15T09:00:00Z",
        "finished_at": null,
        "duration_s": 12.5,
        "exit_code": null,
        "summary": "PR 2건 확인 중",
        "output": "## 요약\nPR 2건",
        "error": null,
        "notify_skipped": false,
        "tokens": { "input": 100, "output": 50, "total": 150 }
    });
    let sample_draft = serde_json::json!({
        "name": "매일 PR 요약",
        "description": "열린 PR 점검",
        "schedule_kind": "weekly",
        "schedule_spec": { "days": [1, 2, 3, 4, 5], "hour": 9, "minute": 0 },
        "timezone": "Asia/Seoul",
        "project_id": "proj-1",
        "repo": "bini59/toothpaste",
        "notify_mode": "on_change",
        "timeout_min": 30,
        "prompt": "열린 PR을 요약해 줘",
        "enabled": true
    });

    let r1 = sample_routine.clone();
    let r2 = sample_run.clone();
    let d1 = sample_draft.clone();

    let (base_url, recorded, handle) = spawn_mock_server(move |req| {
        let path_only = req.path.split('?').next().unwrap_or("");
        match (req.method.as_str(), path_only) {
            ("GET", "/api/routines") => MockReply::json(
                200,
                serde_json::json!({
                    "routines": [r1],
                    "stats": {
                        "total": 1,
                        "enabled": 1,
                        "running": 0,
                        "recent_24h_completed": 3,
                        "recent_24h_failed": 0
                    }
                }),
            ),
            ("GET", "/api/routines/detail") => MockReply::json(
                200,
                serde_json::json!({ "routine": r1, "runs": [r2] }),
            ),
            ("POST", "/api/routines") => MockReply::json(
                200,
                serde_json::json!({ "ok": true, "routine": r1, "run": r2 }),
            ),
            ("POST", "/api/routines/update") | ("POST", "/api/routines/toggle") => {
                MockReply::json(200, serde_json::json!({ "ok": true, "routine": r1 }))
            }
            ("POST", "/api/routines/delete") => {
                MockReply::json(200, serde_json::json!({ "ok": true, "id": "rt-1" }))
            }
            ("POST", "/api/routines/run") => MockReply::json(
                200,
                serde_json::json!({ "ok": true, "run": r2, "routine": r1 }),
            ),
            ("GET", "/api/routines/runs") => MockReply::json(
                200,
                serde_json::json!({ "runs": [r2], "total": 1 }),
            ),
            ("GET", "/api/routines/run-detail") => MockReply::json(
                200,
                serde_json::json!({
                    "run": r2,
                    "routine": r1,
                    "log_tail": {
                        "run_id": 101,
                        "log_path": "/tmp/run-101.log",
                        "stdout": "hello stdout",
                        "stderr": "",
                        "truncated": false,
                        "stdout_truncated": false,
                        "stderr_truncated": false
                    }
                }),
            ),
            ("POST", "/api/routines/run-stop") => {
                MockReply::json(200, serde_json::json!({ "ok": true, "run": r2 }))
            }
            ("POST", "/api/routines/builder/create") => MockReply::json(
                200,
                serde_json::json!({
                    "ok": true,
                    "id": "bc-1",
                    "chat": {
                        "id": "bc-1",
                        "routine_id": "rt-1",
                        "title": "루틴 빌더",
                        "running": false,
                        "draft": d1
                    },
                    "draft": d1
                }),
            ),
            ("GET", "/api/routines/builder/messages") => MockReply::json(
                200,
                serde_json::json!({
                    "chat": { "id": "bc-1", "routine_id": "rt-1", "title": "루틴 빌더", "running": false },
                    "messages": [
                        { "id": 1, "chat_id": "bc-1", "role": "user", "text": "평일 9시", "ts": "2026-12-15T09:00:00Z", "failed": false },
                        { "id": 2, "chat_id": "bc-1", "role": "assistant", "text": "초안을 만들었어요.", "ts": "2026-12-15T09:00:05Z", "failed": false }
                    ],
                    "draft": d1,
                    "busy": null
                }),
            ),
            ("POST", "/api/routines/builder/send") => MockReply::json(
                200,
                serde_json::json!({ "ok": true, "turn": 1, "chat_id": "bc-1" }),
            ),
            ("POST", "/api/routines/builder/stop") => MockReply::json(
                200,
                serde_json::json!({ "ok": true, "chat": { "id": "bc-1", "running": false } }),
            ),
            ("POST", "/api/routines/builder/apply") => MockReply::json(
                200,
                serde_json::json!({ "ok": true, "routine": r1, "run": r2 }),
            ),
            _ => MockReply::json(404, serde_json::json!({ "error": "not found" })),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(&base_url, Some("tok-416".to_string())))
        .expect("client");

    let list = client
        .fetch_routines(Some(true), Some("proj-1"))
        .await
        .expect("fetch_routines");
    assert_eq!(list.routines.len(), 1);
    assert_eq!(list.stats.enabled, 1);
    assert_eq!(list.routines[0].schedule_kind, tp_core::RoutineScheduleKind::Daily);

    let detail = client
        .fetch_routine_detail("rt-1", Some(10))
        .await
        .expect("fetch_routine_detail");
    assert_eq!(detail.routine.id, "rt-1");
    assert_eq!(detail.runs.len(), 1);

    let created = client
        .create_routine(&tp_core::RoutineCreatePayload {
            name: "매일 PR 요약".to_string(),
            prompt: "요약".to_string(),
            schedule_kind: tp_core::RoutineScheduleKind::Daily,
            schedule_spec: tp_core::RoutineScheduleSpec::daily(9, 0),
            description: Some("설명".to_string()),
            enabled: Some(true),
            timezone: Some("Asia/Seoul".to_string()),
            project_id: Some(Some("proj-1".to_string())),
            repo: Some(Some("bini59/toothpaste".to_string())),
            agent: None,
            timeout_min: Some(30),
            notify_mode: Some(tp_core::RoutineNotifyMode::OnChange),
            builder_chat_id: None,
            run_now: Some(true),
        })
        .await
        .expect("create_routine");
    assert!(created.ok);
    assert!(created.run.is_some());

    let updated = client
        .update_routine(&tp_core::RoutineUpdatePayload {
            id: "rt-1".to_string(),
            name: Some("새 이름".to_string()),
            description: None,
            enabled: Some(false),
            schedule_kind: None,
            schedule_spec: None,
            timezone: None,
            project_id: None,
            repo: None,
            agent: None,
            timeout_min: None,
            notify_mode: None,
            prompt: None,
        })
        .await
        .expect("update_routine");
    assert!(updated.ok);

    assert!(client.toggle_routine("rt-1", Some(false)).await.unwrap().ok);
    assert_eq!(client.delete_routine("rt-1").await.unwrap().id, "rt-1");
    assert_eq!(client.run_routine_now("rt-1").await.unwrap().run.id, 101);

    let runs = client
        .fetch_routine_runs(Some("rt-1"), Some("running"), Some(50), Some(0))
        .await
        .expect("fetch_routine_runs");
    assert_eq!(runs.total, 1);

    let run_detail = client
        .fetch_routine_run_detail(101, Some(65536))
        .await
        .expect("fetch_routine_run_detail");
    assert_eq!(run_detail.log_tail.stdout, "hello stdout");
    assert_eq!(run_detail.run.tokens.as_ref().and_then(|t| t.total), Some(150));

    assert!(client.stop_routine_run(101).await.unwrap().ok);

    let b_create = client
        .create_routine_builder(Some("rt-1"))
        .await
        .expect("create_routine_builder");
    assert_eq!(b_create.id, "bc-1");
    let b_msgs = client
        .fetch_routine_builder_messages("bc-1")
        .await
        .expect("fetch_routine_builder_messages");
    assert_eq!(b_msgs.messages.len(), 2);
    assert_eq!(
        client
            .send_routine_builder_message("bc-1", "평일 9시로 바꿔줘")
            .await
            .unwrap()
            .turn,
        1
    );
    assert!(client.stop_routine_builder("bc-1").await.unwrap().ok);
    let applied = client
        .apply_routine_builder("bc-1", b_msgs.draft.as_ref(), true)
        .await
        .expect("apply_routine_builder");
    assert!(applied.ok);
    assert!(applied.run.is_some());

    let reqs = recorded.lock().unwrap();
    assert!(reqs.iter().any(|r| r.path == "/api/routines?enabled=true&project_id=proj-1"));
    assert!(reqs.iter().any(|r| r.path == "/api/routines/runs?routine_id=rt-1&status=running&limit=50&offset=0"));
    assert!(reqs.iter().any(|r| r.path == "/api/routines/run-detail?id=101&tail_bytes=65536"));
    let stop_req = reqs
        .iter()
        .find(|r| r.path == "/api/routines/run-stop")
        .expect("run-stop request");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&stop_req.body).unwrap()["id"], 101);
    let apply_req = reqs
        .iter()
        .find(|r| r.path == "/api/routines/builder/apply")
        .expect("builder apply request");
    let apply_body: serde_json::Value = serde_json::from_str(&apply_req.body).unwrap();
    assert_eq!(apply_body["id"], "bc-1");
    assert_eq!(apply_body["run_now"], true);
    assert_eq!(apply_body["overrides"]["schedule_kind"], "weekly");

    handle.abort();
}

#[tokio::test]
async fn gardener_api_round_trip() {
    let sample_run = serde_json::json!({
        "id": 7,
        "repo": "bini59/toothpaste",
        "trigger": "manual",
        "status": "proposed",
        "summary": "반복 지적 1건 발견",
        "note": "",
        "tickets": ["TOOTHPASTE-416"],
        "proposal_ids": [12],
        "started_at": "2026-12-15T08:00:00Z",
        "duration_s": 42.0,
        "created_at": "2026-12-15T08:00:00Z"
    });
    let sample_proposal = serde_json::json!({
        "id": 12,
        "run_id": 7,
        "repo": "bini59/toothpaste",
        "title": "미사용 심볼 차단 규칙 추가",
        "body": "### 배경\n반복 지적됨",
        "category": "dead-code",
        "path": "desktop/crates/tp-core",
        "symbol": "foo",
        "pr_count": 3,
        "finding_ids": [101, 102],
        "evidence": {},
        "status": "pending",
        "created_at": "2026-12-15T08:01:00Z"
    });
    let sample_finding = serde_json::json!({
        "id": 101,
        "review_id": 55,
        "repo": "bini59/toothpaste",
        "pr_url": "https://github.com/bini59/toothpaste/pull/416",
        "head_sha": "abcdef1",
        "category": "dead-code",
        "path": "src/a.rs",
        "symbol": "unused_fn",
        "summary": "미사용 함수",
        "rule_candidate": "clippy dead_code",
        "status": "open",
        "encoded_by": null,
        "created_at": "2026-12-14T10:00:00Z"
    });

    let r1 = sample_run.clone();
    let p1 = sample_proposal.clone();
    let f1 = sample_finding.clone();

    let (base_url, recorded, handle) = spawn_mock_server(move |req| {
        let path_only = req.path.split('?').next().unwrap_or("");
        match (req.method.as_str(), path_only) {
            ("GET", "/api/gardener") => MockReply::json(
                200,
                serde_json::json!({
                    "global_enabled": true,
                    "garden": { "enabled": true },
                    "eligible_count": 1,
                    "pending_proposals_count": 1,
                    "repos": [{
                        "repo": "bini59/toothpaste",
                        "eligible": true,
                        "reasons": [],
                        "garden": {
                            "enabled": true,
                            "mode": "propose",
                            "interval": "weekly",
                            "max_prs": 1,
                            "min_occurrences": 2,
                            "min_merged_prs": 1,
                            "scope": ["findings"],
                            "prose_audit": true
                        },
                        "last_run_at": "2026-12-15T08:00:00Z",
                        "last_result": "proposed",
                        "last_tickets": [],
                        "last_run": r1,
                        "running_run": null,
                        "merged_prs_since": 4,
                        "open_findings_count": 2,
                        "new_open_findings": 1,
                        "open_gardener_tickets": [],
                        "open_gardener_prs": [],
                        "pending_proposals": [p1],
                        "pending_proposals_count": 1
                    }],
                    "proposals": [p1],
                    "runs": [r1],
                    "recurrence": {
                        "window_days": 30,
                        "summary": {
                            "completed_tickets": 1,
                            "before_findings": 4,
                            "after_findings": 0,
                            "before_prs": 2,
                            "after_prs": 0,
                            "no_recurrence_count": 1,
                            "improved_count": 1,
                            "recurred_count": 0,
                            "change_pct": -100.0
                        },
                        "categories": [],
                        "tickets": []
                    }
                }),
            ),
            ("GET", "/api/gardener/runs") => MockReply::json(
                200,
                serde_json::json!({ "runs": [r1], "total": 1 }),
            ),
            ("GET", "/api/gardener/run-log") => MockReply::json(
                200,
                serde_json::json!({
                    "run": r1,
                    "log_tail": {
                        "run_id": 7,
                        "log_path": "/tmp/g-7.log",
                        "stdout": "gardener out",
                        "stderr": "",
                        "truncated": false,
                        "stdout_truncated": false,
                        "stderr_truncated": false
                    }
                }),
            ),
            ("GET", "/api/gardener/findings") => MockReply::json(
                200,
                serde_json::json!({
                    "findings": [f1],
                    "summary": [{
                        "category": "dead-code",
                        "path": "src/a.rs",
                        "symbol": "unused_fn",
                        "pr_urls": ["https://github.com/bini59/toothpaste/pull/416"],
                        "pr_count": 2,
                        "finding_ids": [101],
                        "finding_count": 2,
                        "summaries": ["미사용 함수"],
                        "rule_candidates": ["clippy dead_code"],
                        "first_seen": "2026-12-10T00:00:00Z",
                        "last_seen": "2026-12-14T10:00:00Z"
                    }],
                    "counts": { "open": 1, "encoded": 0, "wontfix": 0, "total": 1 }
                }),
            ),
            ("POST", "/api/gardener/findings/update") => {
                MockReply::json(200, serde_json::json!({ "ok": true, "findings": [f1] }))
            }
            ("POST", "/api/gardener/run") => {
                MockReply::json(200, serde_json::json!({ "ok": true, "run": r1 }))
            }
            ("POST", "/api/gardener/prose-audit") => MockReply::json(
                200,
                serde_json::json!({
                    "ok": true,
                    "repo": "bini59/toothpaste",
                    "project_id": "proj-1",
                    "ticket": { "key": "TOOTHPASTE-500", "gid": "g-500", "url": "https://github.com/bini59/toothpaste/issues/500", "source": "github" }
                }),
            ),
            ("POST", "/api/gardener/proposals/approve") => MockReply::json(
                200,
                serde_json::json!({
                    "ok": true,
                    "proposal": p1,
                    "ticket": { "key": "TOOTHPASTE-501", "gid": "g-501", "url": "https://github.com/bini59/toothpaste/issues/501", "source": "github" }
                }),
            ),
            ("POST", "/api/gardener/proposals/dismiss") => MockReply::json(
                200,
                serde_json::json!({
                    "ok": true,
                    "proposal": p1,
                    "wontfix_finding_ids": [101, 102]
                }),
            ),
            ("GET", "/api/config") => MockReply::json(
                200,
                serde_json::json!({
                    "config": {
                        "global": { "garden": { "enabled": true } },
                        "repo": { "bini59/toothpaste": { "path": "/repo/tp", "links": [] } }
                    }
                }),
            ),
            ("POST", "/api/config") => MockReply::json(200, serde_json::json!({ "ok": true })),
            _ => MockReply::json(404, serde_json::json!({ "error": "not found" })),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(&base_url, Some("tok-416".to_string())))
        .expect("client");

    let ov = client
        .fetch_gardener_overview(Some("bini59/toothpaste"), Some("pending"), Some(20))
        .await
        .expect("fetch_gardener_overview");
    assert!(ov.global_enabled);
    assert_eq!(ov.pending_proposals_count, 1);
    assert_eq!(ov.repos.len(), 1);
    assert!(ov.repos[0].garden.prose_audit);

    let runs = client
        .fetch_gardener_runs(Some("bini59/toothpaste"), Some("proposed"), Some(50), Some(0))
        .await
        .expect("fetch_gardener_runs");
    assert_eq!(runs.total, 1);

    let log = client
        .fetch_gardener_run_log(7, Some(32768))
        .await
        .expect("fetch_gardener_run_log");
    assert_eq!(log.log_tail.stdout, "gardener out");

    let findings = client
        .fetch_gardener_findings(Some("bini59/toothpaste"), Some("open"), Some("dead-code"), Some(200))
        .await
        .expect("fetch_gardener_findings");
    assert_eq!(findings.counts.open, 1);
    assert_eq!(findings.findings[0].id, 101);

    let upd = client
        .update_gardener_findings(&[101], tp_core::ReviewFindingStatus::Wontfix, None)
        .await
        .expect("update_gardener_findings");
    assert!(upd.ok);

    let trig = client
        .trigger_gardener_run("bini59/toothpaste", true)
        .await
        .expect("trigger_gardener_run");
    assert_eq!(trig.run.id, 7);

    let audit = client
        .trigger_gardener_prose_audit("bini59/toothpaste", false)
        .await
        .expect("trigger_gardener_prose_audit");
    assert_eq!(audit.ticket.key, "TOOTHPASTE-500");

    let approved = client
        .approve_gardener_proposal(12)
        .await
        .expect("approve_gardener_proposal");
    assert_eq!(approved.ticket.key, "TOOTHPASTE-501");

    let dismissed = client
        .dismiss_gardener_proposal(12, "중복 제안", true)
        .await
        .expect("dismiss_gardener_proposal");
    assert_eq!(dismissed.wontfix_finding_ids, vec![101, 102]);

    let cfg = client.fetch_config().await.expect("fetch_config");
    let patched = tp_core::build_repo_garden_patch(
        &cfg["config"]["repo"]["bini59/toothpaste"],
        Some(true),
        Some(tp_core::GardenMode::AutoTicket),
    );
    client
        .post_config("repo.bini59/toothpaste", patched)
        .await
        .expect("post_config");

    let reqs = recorded.lock().unwrap();
    let dismiss_req = reqs
        .iter()
        .find(|r| r.path == "/api/gardener/proposals/dismiss")
        .expect("dismiss request");
    let dismiss_body: serde_json::Value = serde_json::from_str(&dismiss_req.body).unwrap();
    assert_eq!(dismiss_body["id"], 12);
    assert_eq!(dismiss_body["reason"], "중복 제안");
    assert_eq!(dismiss_body["mark_findings_wontfix"], true);

    let upd_req = reqs
        .iter()
        .find(|r| r.path == "/api/gardener/findings/update")
        .expect("findings update request");
    let upd_body: serde_json::Value = serde_json::from_str(&upd_req.body).unwrap();
    assert_eq!(upd_body["ids"], serde_json::json!([101]));
    assert_eq!(upd_body["status"], "wontfix");

    handle.abort();
}

#[tokio::test]
async fn monitoring_system_jobs_history_and_guide_api_round_trip() {
    let (base_url, recorded, handle) = spawn_mock_server(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", p) if p == "/api/metrics" || p.starts_with("/api/metrics?") => {
            if p.contains("marker=7") {
                MockReply::json(
                    200,
                    serde_json::json!({
                        "granularity": "week",
                        "period": {
                            "start": "2026-11-15T00:00:00Z",
                            "end": "2026-12-15T00:00:00Z",
                            "observed_until": "2026-12-15T00:00:00Z",
                            "values": {},
                            "tools": {}
                        },
                        "buckets": [],
                        "markers": [
                            { "id": 7, "at": "2026-12-01T00:00:00Z", "label": "v0.9.0", "kind": "version" }
                        ],
                        "pending": 0,
                        "initialized": true,
                        "comparison": {
                            "complete": false,
                            "before": {
                                "start": "2026-11-17T00:00:00Z",
                                "end": "2026-12-01T00:00:00Z",
                                "observed_until": "2026-12-01T00:00:00Z",
                                "values": {
                                    "intervention_free": { "value": 0.72, "n": 18 }
                                },
                                "tools": {}
                            },
                            "after": {
                                "start": "2026-12-01T00:00:00Z",
                                "end": "2026-12-15T00:00:00Z",
                                "observed_until": "2026-12-14T12:00:00Z",
                                "values": {
                                    "intervention_free": { "value": 0.85, "n": 20 }
                                },
                                "tools": {}
                            }
                        }
                    }),
                )
            } else {
                MockReply::json(
                    200,
                    serde_json::json!({
                        "granularity": "day",
                        "period": {
                            "start": "2026-11-15T00:00:00Z",
                            "end": "2026-12-15T00:00:00Z",
                            "observed_until": "2026-12-15T00:00:00Z",
                            "token_sources": ["claude", "codex"],
                            "token_runs": 18,
                            "linked_runs": 20,
                            "execution_count": 25,
                            "work_execution_count": 20,
                            "values": {
                                "intervention_free": { "value": 0.8, "n": 15 },
                                "tokens_per_ticket": { "value": 42500.0, "n": 12 },
                                "work_minutes_ticket_mean": { "value": 12.5, "n": 15 },
                                "work_minutes_ticket_p50": { "value": 10.0, "n": 15 },
                                "work_minutes_ticket_p75": { "value": 15.0, "n": 15 },
                                "work_minutes_ticket_p99": { "value": 24.0, "n": 15 },
                                "review_minutes_ticket_mean": { "value": 3.2, "n": 15 }
                            },
                            "tools": {
                                "claude": {
                                    "token_sources": ["claude"],
                                    "token_runs": 10,
                                    "linked_runs": 11,
                                    "execution_count": 14,
                                    "work_execution_count": 11
                                }
                            },
                            "ci": {
                                "status": "ok",
                                "message": null,
                                "failed": [],
                                "measures": {
                                    "ci_per_ticket": { "mean": 4.5, "p50": 4.0, "p75": 5.5, "p99": 9.0, "n": 12 }
                                },
                                "workflows": [
                                    {
                                        "repo": "bini59/toothpaste",
                                        "workflow": "staging-ci",
                                        "kinds": ["ci"],
                                        "mean": 3.5,
                                        "p50": 3.1,
                                        "p75": 4.0,
                                        "p99": 6.2,
                                        "n": 10,
                                        "queue": { "mean": 0.4, "p50": 0.3, "p75": 0.5, "p99": 1.2, "n": 10 }
                                    }
                                ]
                            }
                        },
                        "buckets": [
                            {
                                "start": "2026-12-13T00:00:00Z",
                                "end": "2026-12-14T00:00:00Z",
                                "observed_until": "2026-12-14T00:00:00Z",
                                "execution_count": 4,
                                "values": {
                                    "intervention_free": { "value": 0.75, "n": 4 },
                                    "tokens_per_ticket": { "value": 50000.0, "n": 4 }
                                }
                            },
                            {
                                "start": "2026-12-14T00:00:00Z",
                                "end": "2026-12-15T00:00:00Z",
                                "observed_until": "2026-12-15T00:00:00Z",
                                "execution_count": 5,
                                "values": {
                                    "intervention_free": { "value": 0.85, "n": 5 },
                                    "tokens_per_ticket": { "value": 40000.0, "n": 5 }
                                }
                            }
                        ],
                        "markers": [
                            { "id": 7, "at": "2026-12-01T00:00:00Z", "label": "v0.9.0", "kind": "version" }
                        ],
                        "pending": 1,
                        "initialized": true,
                        "comparison": null
                    }),
                )
            }
        }
        ("POST", "/api/metrics/mark") => MockReply::json(
            201,
            serde_json::json!({
                "id": 8,
                "at": "2026-12-15T10:00:00Z",
                "label": "GPUI 출시",
                "kind": "manual"
            }),
        ),
        ("GET", p) if p.starts_with("/api/chat/compactions") => MockReply::json(
            200,
            serde_json::json!({
                "rows": [
                    {
                        "id": 1,
                        "title": "아키텍처 논의",
                        "finished_at": "2026-12-14T08:30:00Z",
                        "failed": false,
                        "continued": true,
                        "before_context_tokens": 120000,
                        "first_context_tokens": 25000,
                        "first_savings_tokens": 95000,
                        "cost_tokens": 6000,
                        "net_savings_tokens": 89000,
                        "turns": 4,
                        "measured": 4
                    },
                    {
                        "id": 2,
                        "title": null,
                        "finished_at": "2026-12-14T12:00:00Z",
                        "failed": false,
                        "continued": false,
                        "cost_tokens": 4000,
                        "net_savings_tokens": null,
                        "turns": 0,
                        "measured": 0
                    }
                ],
                "resets": {
                    "total": 3,
                    "manual": 2,
                    "auto": 1,
                    "avg_before_context_tokens": 42000
                },
                "btw": {
                    "total": 4,
                    "fork": 3,
                    "lightweight": 1,
                    "failed": 0,
                    "fork_ratio": 0.75,
                    "lightweight_ratio": 0.25,
                    "measured": 4,
                    "total_tokens": 9200,
                    "fork_tokens": 8400,
                    "lightweight_tokens": 800,
                    "cache_read_tokens": 7500,
                    "fork_cache_read_tokens": 7500,
                    "lightweight_cache_read_tokens": 0,
                    "non_cache_tokens": 1700,
                    "fork_non_cache_tokens": 900,
                    "lightweight_non_cache_tokens": 800
                }
            }),
        ),
        ("GET", "/api/events") => MockReply::json(
            200,
            serde_json::json!({
                "events": [
                    {
                        "id": 401,
                        "ts": "2026-12-15T09:00:00Z",
                        "kind": "dispatch",
                        "ticket_gid": "gh:1",
                        "actor": "tp",
                        "message": "dispatched TOOTHPASTE-417"
                    },
                    {
                        "id": 400,
                        "ts": "2026-12-15T08:50:00Z",
                        "kind": "error",
                        "message": "rate limit"
                    }
                ]
            }),
        ),
        ("GET", "/api/automations") => MockReply::json(
            200,
            serde_json::json!({
                "captured_at": "2026-12-15T09:01:00Z",
                "automations": [
                    {
                        "id": "dispatch",
                        "name": "ticket-pilot dispatch",
                        "rrule": "FREQ=MINUTELY;INTERVAL=1",
                        "enabled": true,
                        "nextRunAt": 1765789320000_i64,
                        "lastRunAt": "2026-12-15T09:00:00Z"
                    }
                ],
                "items": [
                    {
                        "automationId": "dispatch",
                        "usageSummary": {
                            "lastRunStatus": "completed",
                            "knownRuns": 42,
                            "estimatedCostUsd": 1.25
                        }
                    }
                ]
            }),
        ),
        ("GET", "/api/system-automations") => MockReply::json(
            200,
            serde_json::json!({
                "collected_at": "2026-12-15T09:02:00Z",
                "errors": [],
                "jobs": [
                    {
                        "id": "launchd:com.tp.tick",
                        "source": "launchd",
                        "name": "com.tp.tick",
                        "file": "~/Library/LaunchAgents/com.tp.tick.plist",
                        "command": "/opt/tp/bin/tp tick",
                        "schedule": "매 1분",
                        "status": "running",
                        "pid": 1234,
                        "app_item": false,
                        "logs": [
                            { "label": "stdout", "path": "/tmp/tick.log", "size": 2048, "mtime": "2026-12-15T09:01:00Z" }
                        ]
                    }
                ]
            }),
        ),
        ("GET", p) if p.starts_with("/api/system-automations/log") => MockReply::json(
            200,
            serde_json::json!({
                "label": "stdout",
                "path": "/tmp/tick.log",
                "size": 2048,
                "mtime": "2026-12-15T09:01:00Z",
                "log": "tick ok\n",
                "truncated": false
            }),
        ),
        ("GET", p) if p == "/api/config/history" || p.starts_with("/api/config/history?") => MockReply::json(
            200,
            serde_json::json!({
                "rows": [
                    {
                        "id": 10,
                        "ts": "2026-12-15T08:00:00Z",
                        "actor": "dashboard",
                        "scope": "global",
                        "key": "max_active_runs",
                        "old": 2,
                        "new": 4
                    },
                    {
                        "id": 9,
                        "ts": "2026-12-14T10:00:00Z",
                        "actor": "cli",
                        "scope": "project:p1",
                        "key": "name",
                        "old": "old",
                        "new": "new"
                    }
                ]
            }),
        ),
        ("GET", "/api/guide") => MockReply::json(
            200,
            serde_json::json!({
                "text": "# toothpaste 설명서\n\n소개 본문\n\n## start · 시작하기\n\n시작 안내\n\n## metrics · 지표\n\n지표 설명\n"
            }),
        ),
        _ => MockReply::json(404, serde_json::json!({ "error": "not found" })),
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, Some("tok".into()))).unwrap();

    // 1. Metrics report & delta
    let report = client
        .fetch_metrics(Some("day"), None, None)
        .await
        .expect("fetch_metrics");
    assert!(report.initialized);
    assert_eq!(report.pending, 1);
    assert_eq!(report.all_buckets().len(), 2);
    assert_eq!(
        tp_core::format_metric_value(
            report.period.value_of("intervention_free"),
            tp_core::MetricsUnit::Percent,
            false
        ),
        "80%"
    );
    assert_eq!(
        tp_core::format_metric_value(
            report.period.value_of("tokens_per_ticket"),
            tp_core::MetricsUnit::Tokens,
            false
        ),
        "42,500"
    );
    let delta = tp_core::compute_period_delta(
        report.all_buckets(),
        "intervention_free",
        tp_core::MetricsUnit::Percent,
        Some(tp_core::MetricsBetter::Up),
    )
    .expect("period delta");
    assert_eq!(delta.text, "+10%p");
    assert_eq!(delta.tone, tp_core::MetricsDeltaTone::Success);

    let tok_delta = tp_core::compute_period_delta(
        report.all_buckets(),
        "tokens_per_ticket",
        tp_core::MetricsUnit::Tokens,
        Some(tp_core::MetricsBetter::Down),
    )
    .expect("token delta");
    assert_eq!(tok_delta.text, "-20%");
    assert_eq!(tok_delta.tone, tp_core::MetricsDeltaTone::Success);

    assert_eq!(
        tp_core::spread_summary_line(
            &report.period,
            "work_minutes_ticket",
            None,
            tp_core::MetricsUnit::Minutes
        ),
        "p50 10분 · p75 15분 · p99 24분"
    );

    // 2. Metrics comparison & marker creation
    let cmp_report = client
        .fetch_metrics(None, Some(7), Some(14))
        .await
        .expect("fetch_metrics comparison");
    let cmp = cmp_report.comparison.expect("comparison");
    assert!(!cmp.complete);
    assert_eq!(cmp.before.value_of("intervention_free"), Some(0.72));
    assert_eq!(cmp.after.value_of("intervention_free"), Some(0.85));

    let marker = client
        .create_metric_marker("GPUI 출시")
        .await
        .expect("create_metric_marker");
    assert_eq!(marker.id, 8);
    assert_eq!(marker.kind, "manual");

    // 3. Chat compactions
    let compactions = client
        .fetch_chat_compactions("30")
        .await
        .expect("fetch_chat_compactions");
    assert_eq!(compactions.rows.len(), 2);
    let resets = compactions.resets.as_ref().expect("resets metrics");
    assert_eq!(resets.total, 3);
    assert_eq!(resets.manual, 2);
    assert_eq!(resets.auto, 1);
    assert_eq!(resets.avg_before_context_tokens, Some(42_000));
    let btw = compactions.btw.as_ref().expect("btw metrics");
    assert_eq!(btw.total, 4);
    assert_eq!(btw.fork, 3);
    assert_eq!(btw.lightweight, 1);
    assert_eq!(btw.fork_ratio, Some(0.75));
    assert_eq!(btw.total_tokens, Some(9_200));
    assert_eq!(btw.non_cache_tokens, Some(1_700));
    let legacy_comp: tp_core::ChatCompactionsResponse =
        serde_json::from_str(r#"{"rows":[]}"#).expect("legacy compactions json");
    assert!(legacy_comp.resets.is_none());
    assert!(legacy_comp.btw.is_none());
    let csum = tp_core::summarize_compactions(&compactions.rows);
    assert_eq!(csum.total, 2);
    assert_eq!(csum.successes, 2);
    assert_eq!(csum.no_followup, 1);
    assert_eq!(csum.cost_tokens, Some(10_000));
    assert_eq!(csum.net_savings_tokens, Some(89_000));
    let cbuckets = tp_core::bucket_compactions(&compactions.rows, tp_core::CompactionPeriod::Days30);
    assert_eq!(cbuckets.len(), 1);
    assert_eq!(cbuckets[0].count, 2);

    // Year-boundary compaction buckets sort chronologically (Dec before Jan) and UTF-8 short_utc_day is panic-free
    let cross_year = vec![
        tp_core::ChatCompactionRow {
            id: 11,
            finished_at: "2027-01-02T05:00:00Z".to_string(),
            ..Default::default()
        },
        tp_core::ChatCompactionRow {
            id: 10,
            finished_at: "2026-12-30T05:00:00Z".to_string(),
            ..Default::default()
        },
    ];
    let cross_buckets = tp_core::bucket_compactions(&cross_year, tp_core::CompactionPeriod::Days30);
    assert_eq!(cross_buckets.len(), 2);
    assert_eq!(cross_buckets[0].label, "12-30");
    assert_eq!(cross_buckets[1].label, "01-02");
    assert_eq!(tp_core::short_utc_day("한글문자열테스트입니다"), "한글문자열테스트입니다");

    // 4. Events & tick automations
    let evs = client.fetch_events().await.expect("fetch_events");
    assert_eq!(evs.events.len(), 2);
    assert_eq!(evs.events[0].kind, "dispatch");

    let autos = client
        .fetch_tick_automations()
        .await
        .expect("fetch_tick_automations");
    assert_eq!(autos.automations.len(), 1);
    assert_eq!(autos.items[0].automation_id, "dispatch");

    // 5. System automations & log
    let sys = client
        .fetch_system_automations()
        .await
        .expect("fetch_system_automations");
    assert_eq!(sys.jobs.len(), 1);
    assert_eq!(tp_core::format_byte_size(sys.jobs[0].logs[0].size), "2.0 KB");
    let (status_label, status_tone) = tp_core::system_job_status_label(&sys.jobs[0]);
    assert_eq!(status_label, "실행 중 · pid 1234");
    assert_eq!(status_tone, "success");

    let slog = client
        .fetch_system_automation_log("launchd:com.tp.tick", 0)
        .await
        .expect("fetch_system_automation_log");
    assert_eq!(slog.log, "tick ok\n");

    // 6. Config history
    let hist = client
        .fetch_config_history(None, None)
        .await
        .expect("fetch_config_history");
    assert_eq!(hist.rows.len(), 2);
    assert_eq!(
        tp_core::config_scope_kind(&hist.rows[0].scope),
        tp_core::ConfigHistoryKind::Global
    );
    assert_eq!(
        tp_core::config_scope_kind(&hist.rows[1].scope),
        tp_core::ConfigHistoryKind::Project
    );
    assert_eq!(tp_core::config_actor_label(&hist.rows[0].actor), "대시보드");
    assert_eq!(tp_core::format_config_value(&hist.rows[0].new), "4");

    // 7. Guide & TOC parsing
    let guide = client.fetch_guide().await.expect("fetch_guide");
    let sections = tp_core::parse_guide_sections(&guide.text);
    assert_eq!(sections.len(), 3);
    assert_eq!(sections[0].slug, "overview");
    assert_eq!(sections[1].slug, "start");
    assert_eq!(sections[1].title, "시작하기");
    assert_eq!(sections[2].slug, "metrics");
    assert_eq!(sections[2].title, "지표");

    // 8. Office scene builder
    let state: tp_core::DashboardState = serde_json::from_value(serde_json::json!({
        "meta": {
            "release_hold": false,
            "next_release_at": "2026-12-16T00:00:00Z",
            "settings": { "max_active_runs": 3 }
        },
        "repos": [
            {
                "name": "toothpaste",
                "agent": { "tool": "claude", "model": "sonnet" },
                "checks": ["ruff"],
                "ci": true,
                "deploy": { "train": true },
                "max_rework": 3
            }
        ],
        "tickets": [
            { "gid": "t1", "key": "TP-1", "name": "Queued", "stage": "queued" },
            { "gid": "t2", "key": "TP-2", "name": "Blocked task", "stage": "blocked" },
            { "gid": "t3", "key": "TP-3", "name": "PR open", "stage": "pr_open" },
            { "gid": "t4", "key": "TP-4", "name": "Milestone wait", "stage": "milestone" },
            { "gid": "t5", "key": "TP-5", "name": "Deploying", "stage": "deploying" }
        ],
        "runs": [
            { "id": 1, "ticket_gid": "t2", "repo": "toothpaste", "worktree_name": "tp-2", "state": "active", "ws_comment": "질문 있어요", "created_at": "2026-12-15T08:00:00Z" }
        ],
        "prs": [
            { "id": 10, "ticket_gid": "t3", "repo": "toothpaste", "number": 42, "url": "https://github.com/bini59/toothpaste/pull/42", "checks": { "rows": [{ "name": "ruff", "status": "pass" }] } },
            { "id": 11, "ticket_gid": "t4", "repo": "toothpaste", "number": 43, "url": "https://github.com/bini59/toothpaste/pull/43" },
            { "id": 12, "ticket_gid": "t5", "repo": "toothpaste", "number": 44, "url": "https://github.com/bini59/toothpaste/pull/44" }
        ],
        "releases": []
    }))
    .expect("dashboard state");
    let scene = tp_core::build_office_scene(&state, Some(&autos));
    assert_eq!(scene.max_runs, 3);
    assert_eq!(scene.pending.len(), 1);
    assert_eq!(scene.active_benches.len(), 1);
    assert_eq!(scene.attention.len(), 1);
    assert_eq!(scene.attention[0].reason, "막힘");
    assert_eq!(scene.repo_lines.len(), 1);
    assert_eq!(scene.repo_lines[0].working.len(), 1);
    assert_eq!(scene.repo_lines[0].review.len(), 1);
    assert_eq!(scene.repo_lines[0].review[0].checks_status, "pass");
    assert_eq!(scene.repo_lines[0].milestone.len(), 1);
    assert_eq!(scene.repo_lines[0].deploy.len(), 1);
    assert_eq!(scene.crew.len(), 5);
    assert_eq!(scene.crew[0].note, "완료");

    let reqs = recorded.lock().unwrap();
    assert!(reqs.iter().any(|r| r.path.starts_with("/api/metrics/mark")));
    assert!(reqs.iter().any(|r| r.path.starts_with("/api/system-automations/log")));
    assert!(reqs.iter().any(|r| r.path.starts_with("/api/config/history")));
    assert!(reqs.iter().any(|r| r.path.starts_with("/api/guide")));

    handle.abort();
}

#[test]
fn review_verdict_filters_and_pr_url_parsing_match_backend_contract() {
    assert_eq!(
        tp_core::REVIEW_VERDICT_FILTERS,
        &[
            None,
            Some(tp_core::ReviewVerdict::Approve),
            Some(tp_core::ReviewVerdict::Changes),
            Some(tp_core::ReviewVerdict::Blocked),
        ]
    );
    for &verdict in tp_core::REVIEW_VERDICT_FILTERS {
        let Some(v) = verdict else {
            continue;
        };
        let (meta_label, _) = tp_core::verdict_meta(v.as_str())
            .unwrap_or_else(|| panic!("verdict filter `{}` must exist in verdict_meta", v.as_str()));
        assert_eq!(meta_label, tp_core::review_verdict_meta(v).0);
    }
    assert_eq!(tp_core::ReviewVerdict::parse("request_changes"), None);
    assert_eq!(tp_core::ReviewVerdict::parse("block"), None);

    assert_eq!(
        tp_core::pr_number_from_url("https://github.com/bini59/toothpaste/pull/428"),
        Some(428)
    );
    assert_eq!(
        tp_core::pr_number_from_url("https://github.com/bini59/toothpaste/pull/428/?w=1#diff"),
        Some(428)
    );
    assert_eq!(
        tp_core::pr_number_from_url("https://github.com/bini59/toothpaste/issues/417"),
        None
    );
    assert_eq!(tp_core::pr_number_from_url(""), None);
}

#[test]
fn metrics_compare_series_and_ci_measure_specs_expand_per_tool() {
    let tokens_spec = tp_core::CORE_OVERVIEW_SPECS[1];
    assert_eq!(tokens_spec.key, "tokens_per_ticket");

    let all_series = tokens_spec.series_for(tp_core::MetricsToolFilter::All);
    assert_eq!(all_series.len(), 1);
    assert_eq!(all_series[0].key, "tokens_per_ticket");

    let codex_series = tokens_spec.series_for(tp_core::MetricsToolFilter::Codex);
    assert_eq!(codex_series.len(), 1);
    assert_eq!(codex_series[0].key, "tokens_per_ticket_codex");

    let compare_series = tokens_spec.series_for(tp_core::MetricsToolFilter::Compare);
    let keys: Vec<&str> = compare_series.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "tokens_per_ticket_codex",
            "tokens_per_ticket_claude",
            "tokens_per_ticket_agy",
        ]
    );

    let errors_spec = tp_core::TREND_METRIC_SPECS
        .iter()
        .find(|s| s.key == "errors")
        .expect("errors spec");
    assert!(errors_spec.total_only);
    let errors_compare = errors_spec.series_for(tp_core::MetricsToolFilter::Compare);
    assert_eq!(errors_compare.len(), 1);
    assert_eq!(errors_compare[0].key, "errors");

    let ci_all = tp_core::ci_measure_specs_for(tp_core::MetricsToolFilter::All);
    assert_eq!(ci_all.len(), 5);
    assert_eq!(ci_all[0].id, "ci_per_ticket");
    assert_eq!(ci_all[3].label, "릴리스 PR당 CD 시간");

    let ci_claude = tp_core::ci_measure_specs_for(tp_core::MetricsToolFilter::Claude);
    assert_eq!(ci_claude.len(), 5);
    assert_eq!(ci_claude[0].id, "ci_per_ticket_claude");
    assert!(ci_claude[3].label.ends_with("(전체만)"));

    let ci_compare = tp_core::ci_measure_specs_for(tp_core::MetricsToolFilter::Compare);
    assert_eq!(ci_compare.len(), 14);
    assert_eq!(ci_compare[0].id, "ci_per_ticket");
    assert_eq!(ci_compare[1].id, "ci_per_ticket_codex");
    assert_eq!(ci_compare[2].id, "ci_per_ticket_claude");
    assert_eq!(ci_compare[3].id, "ci_per_ticket_agy");
    assert_eq!(ci_compare[12].id, "cd_per_release");
    assert_eq!(ci_compare[13].id, "cd_queue_per_release");
}

#[tokio::test]
async fn settings_config_fetch_save_and_400_validation_error_mapping() {
    let (base_url, recorded, _handle) = spawn_mock_server(|req| {
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/config") => MockReply::json(
                200,
                serde_json::json!({
                    "config": {
                        "global": {
                            "max_active_runs": 3,
                            "agent": "codex",
                            "agents": { "work": { "tool": "claude", "model": "claude-opus-4-6" } },
                            "agent_instructions": "Be concise",
                            "git_user": "tp-bot",
                            "worktree_root": "~/tp-work/worktrees",
                            "clone_root": "~/tp-work/repos",
                            "branch_prefix": "tp/",
                            "agent_max_min": 45,
                            "agent_max_tool_calls": 200,
                            "agent_max_tokens": 500000,
                            "agent_asana_write": true,
                            "asana_tag": "orca",
                            "milestone_tag": "milestone",
                            "owner_name": "Alice",
                            "theme": "auto",
                            "review": { "max_rework_rounds": 3, "max_parallel": 2 },
                            "check": { "timeout_min": 15, "max_parallel": 2 },
                            "release": {
                                "weekdays": [1, 3],
                                "at": "10:00",
                                "window_min": 60,
                                "timezone": "Asia/Seoul",
                                "staging_branch": "staging",
                                "main_branch": "main"
                            },
                            "deploy": { "deploy_timeout_min": 30 },
                            "update": { "auto": false, "check_min": 360 },
                            "garden": { "enabled": true },
                            "notifications": { "push_min_priority": "action" },
                            "github_issues": { "toothpaste": "TOOTHPASTE" },
                            "hidden_projects": {},
                            "cors_origins": ["https://pwa.example.com"]
                        },
                        "repo": {
                            "toothpaste": {
                                "path": "/repo/toothpaste",
                                "github": "acme/toothpaste",
                                "description": "tp",
                                "checks": [{ "name": "pytest", "cmd": "pytest" }],
                                "ci": true,
                                "review": { "max_rework_rounds": 4 },
                                "deploy": {
                                    "modes": ["staging", "promote"],
                                    "merge": "squash",
                                    "train": true,
                                    "staging": { "branch": "staging" },
                                    "prod": { "branch": "main", "release": true }
                                },
                                "links": []
                            }
                        },
                        "project": {
                            "toothpaste": {
                                "name": "Toothpaste",
                                "source": "github",
                                "asana_gid": null,
                                "repos": [{ "repo": "toothpaste", "role": "app", "default": true }]
                            }
                        }
                    },
                    "read_only": ["db_path"],
                    "modes": ["staging", "direct", "promote", "all", "preview"],
                    "merges": ["merge", "squash"],
                    "versions": ["package.json"],
                    "agents": ["codex", "claude", "agy"],
                    "agent_efforts": { "codex": ["low", "medium", "high"] },
                    "notification_priorities": ["info", "action", "urgent"],
                    "check_runs": {},
                    "projects": { "123": "AsanaProj" },
                    "imported_at": null,
                    "backups": { "dir": "/tmp/backups", "count": 2 }
                }),
            ),
            ("POST", "/api/config") => {
                let body: serde_json::Value =
                    serde_json::from_str(&req.body).unwrap_or(serde_json::Value::Null);
                if body.get("value").and_then(|v| v.get("max_active_runs"))
                    == Some(&serde_json::json!(99))
                {
                    MockReply::json(
                        400,
                        serde_json::json!({
                            "error": "유효하지 않은 설정이 있어요",
                            "errors": [
                                "global.max_active_runs: 1~10 사이여야 해요",
                                "global.cors_origins: 올바른 http/https Origin 형식이 아니에요"
                            ]
                        }),
                    )
                } else {
                    MockReply::json(
                        200,
                        serde_json::json!({
                            "changes": [{
                                "scope": "global",
                                "key": "owner_name",
                                "old": "Alice",
                                "new": "Bob"
                            }]
                        }),
                    )
                }
            }
            ("GET", "/api/config/agent-models?refresh=1") => MockReply::json(
                200,
                serde_json::json!({
                    "agent_models": {
                        "codex": [{ "id": "gpt-5.4", "name": "GPT-5.4", "efforts": ["medium", "high"], "default_effort": "medium" }]
                    },
                    "agy_neon_reason": null
                }),
            ),
            ("GET", "/api/config/repo-info?repo=toothpaste") => MockReply::json(
                200,
                serde_json::json!({
                    "repo": "toothpaste",
                    "path_ok": true,
                    "review_md": true,
                    "base_ref": "origin/staging",
                    "workflows": ["staging-ci.yml", "test.yml"]
                }),
            ),
            ("GET", "/api/agents/accounts?refresh=1") => MockReply::json(
                200,
                serde_json::json!({
                    "docker": false,
                    "admin": true,
                    "tools": {
                        "codex": {
                            "installed": true,
                            "version": "0.1.0",
                            "logged_in": true,
                            "account": ["alice@example.com"],
                            "method": "cli",
                            "saved": null
                        }
                    }
                }),
            ),
            ("POST", "/api/agents/codex/login") => MockReply::json(
                200,
                serde_json::json!({
                    "state": "pending",
                    "url": "https://auth.openai.com/device",
                    "code": "ABCD-1234",
                    "expires_in": 900
                }),
            ),
            ("GET", "/api/agents/codex/login") => MockReply::json(
                200,
                serde_json::json!({ "state": "done" }),
            ),
            ("POST", "/api/agents/codex/logout") => {
                MockReply::json(200, serde_json::json!({ "ok": true }))
            }
            _ => MockReply::json(404, serde_json::json!({ "error": "not found" })),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, Some("tok".into()))).expect("client");

    let cfg = client.fetch_config_state().await.expect("fetch_config_state");
    assert_eq!(cfg.config.global.owner_name, "Alice");
    assert_eq!(cfg.config.global.cors_origins, vec!["https://pwa.example.com"]);
    assert_eq!(cfg.config.repo["toothpaste"].review.max_rework_rounds, Some(4));

    let ok_save = client
        .post_config_scoped("global", serde_json::json!({ "owner_name": "Bob" }), true)
        .await
        .expect("dry_run save");
    assert_eq!(ok_save.changes.len(), 1);
    assert_eq!(ok_save.changes[0].key, "owner_name");

    let err = client
        .post_config_scoped("global", serde_json::json!({ "max_active_runs": 99 }), false)
        .await
        .expect_err("400 validation error expected");
    match err {
        CoreError::ConfigValidation { message, errors } => {
            assert_eq!(message, "유효하지 않은 설정이 있어요");
            assert_eq!(errors.len(), 2);
            assert!(errors[0].contains("max_active_runs"));
        }
        other => panic!("expected ConfigValidation, got {other:?}"),
    }

    let models = client.fetch_agent_models(true).await.expect("models");
    assert_eq!(models.agent_models["codex"][0].id, "gpt-5.4");

    let rinfo = client.fetch_repo_info("toothpaste").await.expect("repo_info");
    assert!(rinfo.path_ok && rinfo.review_md);
    assert_eq!(rinfo.base_ref.as_deref(), Some("origin/staging"));
    assert_eq!(rinfo.workflows, vec!["staging-ci.yml", "test.yml"]);

    let accounts = client.fetch_agent_accounts(true).await.expect("accounts");
    assert!(accounts.admin);
    assert!(accounts.tools["codex"].logged_in);

    let login = client.start_agent_login("codex").await.expect("start_login");
    assert_eq!(login.state, "pending");
    assert_eq!(login.code.as_deref(), Some("ABCD-1234"));
    let poll = client.poll_agent_login("codex").await.expect("poll_login");
    assert_eq!(poll.state, "done");
    client.logout_agent("codex").await.expect("logout");

    let reqs = recorded.lock().unwrap();
    assert!(reqs.iter().any(|r| r.path == "/api/config/agent-models?refresh=1"));
}

#[tokio::test]
async fn settings_unified_save_flow_validates_preserves_16_diffs_and_commits_verified_payload() {
    let (base_url, recorded, _handle) = spawn_mock_server(|req| {
        if req.method == "POST" && req.path == "/api/config" {
            let body: serde_json::Value =
                serde_json::from_str(&req.body).unwrap_or(serde_json::Value::Null);
            let dry_run = body
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let value = body.get("value").cloned().unwrap_or(serde_json::Value::Null);
            if value.get("max_active_runs") == Some(&serde_json::json!(99)) {
                return MockReply::json(
                    400,
                    serde_json::json!({
                        "error": "유효하지 않은 설정이 있어요",
                        "errors": ["global.max_active_runs: 1~10 사이여야 해요"]
                    }),
                );
            }
            let changes: Vec<serde_json::Value> = (0..16)
                .map(|i| {
                    serde_json::json!({
                        "scope": body.get("scope").and_then(|s| s.as_str()).unwrap_or("global"),
                        "key": format!("k_{i:02}"),
                        "old": i,
                        "new": i + 100
                    })
                })
                .collect();
            return MockReply::json(
                200,
                serde_json::json!({
                    "ok": true,
                    "dry_run": dry_run,
                    "changes": changes
                }),
            );
        }
        MockReply::json(404, serde_json::json!({ "error": "not found" }))
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, Some("tok".into()))).expect("client");
    let mut flow = tp_core::ConfigSaveFlow::default();

    // 1. Validation failure clears pending state and blocks commit.
    let invalid_payload = serde_json::json!({ "max_active_runs": 99 });
    flow.begin_dry_run();
    match client
        .post_config_scoped("global", invalid_payload.clone(), true)
        .await
    {
        Err(CoreError::ConfigValidation { errors, .. }) => flow.fail_validation(errors),
        other => panic!("expected ConfigValidation, got {other:?}"),
    }
    assert!(!flow.is_confirming());
    assert!(flow.begin_commit("global", &invalid_payload).is_err());

    // 2. Dry-run succeeds with 16 changes: all 16 are preserved for confirmation.
    let valid_payload = serde_json::json!({ "max_active_runs": 4 });
    flow.begin_dry_run();
    let dry_resp = client
        .post_config_scoped("global", valid_payload.clone(), true)
        .await
        .expect("dry_run should succeed");
    flow.finish_dry_run("global", valid_payload.clone(), dry_resp.changes);
    let shown = flow
        .active_pending_changes("global", &valid_payload)
        .expect("16 diffs should be shown");
    assert_eq!(shown.len(), 16);
    assert_eq!(shown[15].key, "k_15");

    // 3. Commit sends dry_run=false with the exact validated payload.
    let (_tok, scope, payload) = flow
        .begin_commit("global", &valid_payload)
        .expect("validated payload should commit");
    let save_resp = client
        .post_config_scoped(&scope, payload, false)
        .await
        .expect("commit should succeed");
    assert_eq!(save_resp.changes.len(), 16);
    flow.finish_commit_ok("saved");

    let reqs = recorded.lock().unwrap();
    let config_posts: Vec<serde_json::Value> = reqs
        .iter()
        .filter(|r| r.method == "POST" && r.path == "/api/config")
        .map(|r| serde_json::from_str(&r.body).unwrap())
        .collect();
    assert_eq!(config_posts.len(), 3);
    assert_eq!(config_posts[0]["dry_run"], serde_json::json!(true));
    assert_eq!(config_posts[1]["dry_run"], serde_json::json!(true));
    assert!(config_posts[2].get("dry_run").is_none());
    assert_eq!(config_posts[2]["value"], valid_payload);
}

#[tokio::test]
async fn notion_update_lan_mode_skills_mcp_and_integrations_round_trip() {
    let (base_url, _recorded, _handle) = spawn_mock_server(|req| {
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/notion/accounts") => MockReply::json(
                200,
                serde_json::json!({
                    "configured": true,
                    "admin": true,
                    "connections": [{ "id": "c1", "workspace_name": "Acme", "user_name": "Alice" }]
                }),
            ),
            ("POST", "/api/notion/sources") => MockReply::json(
                200,
                serde_json::json!([{ "id": "ds-1", "name": "Tasks DB" }]),
            ),
            ("POST", "/api/notion/properties") => MockReply::json(
                200,
                serde_json::json!([{
                    "id": "p-status",
                    "name": "Status",
                    "type": "status",
                    "options": [{ "id": "o1", "name": "In Progress" }],
                    "data_source_id": null
                }]),
            ),
            ("POST", "/api/notion/preview") => MockReply::json(
                200,
                serde_json::json!({
                    "count": 1,
                    "tickets": [{ "gid": "n1", "title": "Fix bug", "auto_start": true, "stage": "in_progress" }]
                }),
            ),
            ("GET", "/api/update") => MockReply::json(
                200,
                serde_json::json!({
                    "current": "v0.10.0",
                    "latest": "v0.11.0",
                    "checked_at": "2026-12-15T10:00:00Z",
                    "blocked": null,
                    "available": true,
                    "command": null,
                    "notes": [{ "tag": "v0.11.0", "items": ["Added GPUI settings"] }]
                }),
            ),
            ("POST", "/api/update") => MockReply::json(200, serde_json::json!({ "since": 42 })),
            ("GET", "/api/update?since=42") => MockReply::json(
                200,
                serde_json::json!({
                    "current": "v0.11.0",
                    "latest": "v0.11.0",
                    "checked_at": "2026-12-15T10:01:00Z",
                    "blocked": null,
                    "available": false,
                    "command": null,
                    "notes": [],
                    "log": ["2026-12-15T10:01:00Z 완료: v0.10.0 -> v0.11.0"]
                }),
            ),
            ("GET", "/api/lan/status") => MockReply::json(
                200,
                serde_json::json!({
                    "enabled": true,
                    "docker": false,
                    "local": true,
                    "org": "acme",
                    "address": "http://192.168.0.10:3300",
                    "sessions": [{
                        "id": 7,
                        "login": "octocat",
                        "ip": "192.168.0.21",
                        "created_at": "2026-12-15T09:00:00Z",
                        "last_seen": "2026-12-15T10:00:00Z"
                    }]
                }),
            ),
            ("POST", "/api/lan/share") => MockReply::json(
                200,
                serde_json::json!({ "restart": true, "note": "restarting" }),
            ),
            ("POST", "/api/lan/sessions/delete") => {
                MockReply::json(200, serde_json::json!({ "ok": true }))
            }
            ("GET", "/api/lan/tunnel") => MockReply::json(
                200,
                serde_json::json!({ "docker": true, "running": true, "connections": 4, "public_url": "https://tp.example.com" }),
            ),
            ("GET", "/api/mode") => MockReply::json(
                200,
                serde_json::json!({
                    "current": "macos",
                    "state": null,
                    "command": null,
                    "checks": [{ "id": "docker", "title": "Docker", "ok": true, "detail": "ready", "fix": "" }]
                }),
            ),
            ("POST", "/api/mode/preview") => MockReply::json(
                200,
                serde_json::json!({ "ok": true, "text": "will switch to docker" }),
            ),
            ("GET", "/api/agents/skills?agent=codex") => MockReply::json(
                200,
                serde_json::json!({
                    "locations": [{ "id": "user", "path": "~/.agents/skills", "shared": true }],
                    "skills": [{ "location": "user", "name": "review", "enabled": true }]
                }),
            ),
            ("GET", "/api/agents/mcp?tool=codex&repo=&claude_local=0") => MockReply::json(
                200,
                serde_json::json!({
                    "path": "~/.codex/config.toml",
                    "revision": "rev-1",
                    "servers": [{ "name": "github", "transport": "http", "enabled": true }]
                }),
            ),
            ("GET", "/api/github/status") => MockReply::json(
                200,
                serde_json::json!({ "connected": true, "login": "octocat", "scopes": ["repo"] }),
            ),
            ("GET", "/api/asana/status") => MockReply::json(
                200,
                serde_json::json!({
                    "enabled": true,
                    "connected": true,
                    "name": "Alice",
                    "workspace": "w1",
                    "workspaces": [{ "gid": "w1", "name": "Main" }]
                }),
            ),
            _ => MockReply::json(404, serde_json::json!({ "error": "not found" })),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, Some("tok".into()))).expect("client");

    let na = client.fetch_notion_accounts().await.expect("notion accounts");
    assert!(na.configured && na.connections.len() == 1);
    let sources = client.fetch_notion_sources("c1").await.expect("notion sources");
    assert_eq!(sources[0].id, "ds-1");
    let props = client.fetch_notion_properties("c1", "ds-1").await.expect("notion props");
    assert_eq!(props[0].prop_type, "status");
    let mut filters = tp_core::NotionFilters::empty();
    filters.connection_id = "c1".into();
    filters.data_source_id = "ds-1".into();
    let preview = client
        .preview_notion_tickets("tp", &filters, &["toothpaste".into()])
        .await
        .expect("notion preview");
    assert_eq!(preview.count, 1);
    assert!(preview.tickets[0].auto_start);

    let upd = client.fetch_server_update(None).await.expect("update");
    assert!(upd.available);
    assert_eq!(upd.latest.as_deref(), Some("v0.11.0"));
    let start = client.start_server_update().await.expect("start update");
    assert_eq!(start.since, Some(42));
    let polled = client.fetch_server_update(Some(42)).await.expect("poll update");
    assert_eq!(
        tp_core::parse_update_log_end(polled.log.as_deref().unwrap_or(&[])),
        Some(tp_core::UpdateLogEnd::Ok)
    );

    let lan = client.fetch_lan_status().await.expect("lan status");
    assert!(lan.enabled && lan.sessions.len() == 1);
    assert_eq!(lan.sessions[0].login, "octocat");
    let share = client.update_lan_share(true, "acme").await.expect("lan share");
    assert!(share.restart);
    client.delete_lan_session(7).await.expect("kick session");
    let tunnel = client.fetch_lan_tunnel().await.expect("tunnel");
    assert_eq!(tunnel.connections, 4);

    let mode = client.fetch_mode_info(None).await.expect("mode");
    assert_eq!(mode.current, "macos");
    let mp = client.preview_mode_switch("docker", Some("octocat")).await.expect("mode preview");
    assert!(mp.ok);

    let skills = client.fetch_skills("codex", None).await.expect("skills");
    assert_eq!(skills.skills[0].name, "review");
    let mcp = client.fetch_mcp_servers("codex", "", false).await.expect("mcp");
    assert_eq!(mcp.servers[0].name, "github");
    let gh = client.fetch_github_status().await.expect("gh");
    assert_eq!(gh.login.as_deref(), Some("octocat"));
    let asana = client.fetch_asana_status().await.expect("asana");
    assert_eq!(asana.workspace.as_deref(), Some("w1"));
}

#[tokio::test]
async fn check_log_and_instruction_file_match_backend_contract() {
    let (base_url, recorded, _handle) = spawn_mock_server(|req| {
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/config/check-log?run=42") => {
                MockReply::json(200, serde_json::json!({ "log": "run 42 summary" }))
            }
            ("GET", "/api/config/check-log?run=42&name=pytest") => {
                MockReply::json(200, serde_json::json!({ "log": "pytest ok" }))
            }
            ("GET", "/api/config/agent-instruction-file?repo=toothpaste") => {
                MockReply::json(200, serde_json::json!({ "files": ["AGENTS.md", "CLAUDE.md"] }))
            }
            ("GET", "/api/config/agent-instruction-file?repo=toothpaste&file=AGENTS.md") => {
                MockReply::json(
                    200,
                    serde_json::json!({
                        "path": "/repo/toothpaste/AGENTS.md",
                        "exists": true,
                        "content": "# Rules\n",
                        "revision": "rev-1"
                    }),
                )
            }
            ("POST", "/api/config/agent-instruction-file") => {
                let body: serde_json::Value =
                    serde_json::from_str(&req.body).unwrap_or(serde_json::Value::Null);
                if body.get("file").and_then(|v| v.as_str()) == Some("AGENTS.md")
                    && body.get("content").and_then(|v| v.as_str()) == Some("# Updated\n")
                    && body.get("revision").and_then(|v| v.as_str()) == Some("rev-1")
                    && body.get("repo").and_then(|v| v.as_str()) == Some("toothpaste")
                {
                    MockReply::json(
                        200,
                        serde_json::json!({
                            "path": "/repo/toothpaste/AGENTS.md",
                            "exists": true,
                            "content": "# Updated\n",
                            "revision": "rev-2"
                        }),
                    )
                } else {
                    MockReply::json(400, serde_json::json!({ "error": "지침 파일 요청을 확인해 주세요" }))
                }
            }
            _ => MockReply::json(404, serde_json::json!({ "error": "not found" })),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, Some("tok".into()))).expect("client");

    let run_log = client.fetch_repo_check_log(42, None).await.expect("run log");
    assert_eq!(run_log, "run 42 summary");

    let check_log = client
        .fetch_repo_check_log(42, Some("pytest"))
        .await
        .expect("check log");
    assert_eq!(check_log, "pytest ok");

    let files = client
        .fetch_agent_instruction_files(Some("toothpaste"))
        .await
        .expect("instruction files");
    assert_eq!(files, vec!["AGENTS.md", "CLAUDE.md"]);

    let doc = client
        .fetch_agent_instruction_file(Some("toothpaste"), "AGENTS.md")
        .await
        .expect("instruction doc");
    assert!(doc.exists);
    assert_eq!(doc.revision.as_deref(), Some("rev-1"));

    let saved = client
        .save_agent_instruction_file(Some("toothpaste"), "AGENTS.md", "# Updated\n", "rev-1")
        .await
        .expect("save instruction doc");
    assert_eq!(saved.content, "# Updated\n");
    assert_eq!(saved.revision.as_deref(), Some("rev-2"));

    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 5);
}

#[test]
fn native_notification_tracker_deduplicates_filters_priority_and_resolves_deeplinks() {
    use tp_core::{
        InboxDestination, InboxItem, InboxNotification, InboxResponse, InboxTarget,
        MultiInboxProfileInput, MultiInboxSnapshot, NativeNotificationTracker,
        NotificationPriority, ProfileColor, ProfileConnectionStatus, ProfileInboxState,
        ServerProfile, resolve_notification_deeplink, summarize_profile_inbox,
    };

    let prod = ServerProfile {
        id: "prod".into(),
        name: "운영 서버".into(),
        url: "https://prod.example.com".into(),
        color: ProfileColor::Primary,
        login: Some("dev".into()),
        meta: None,
        meta_legacy: false,
    };
    let local = ServerProfile {
        id: "local".into(),
        name: "로컬 서버".into(),
        url: "http://127.0.0.1:43032".into(),
        color: ProfileColor::Success,
        login: None,
        meta: None,
        meta_legacy: false,
    };
    let inputs = vec![
        MultiInboxProfileInput::new(prod.clone(), Some("tok".into())),
        MultiInboxProfileInput::new(local.clone(), None),
    ];

    let make_alert =
        |id: i64, kind: &str, title: &str, body: &str, href: &str, prio: Option<NotificationPriority>| {
            InboxNotification {
                id,
                kind: kind.into(),
                priority: prio,
                title: title.into(),
                body: body.into(),
                href: href.into(),
                ticket_gid: Some(format!("gid-{id}")),
                ticket_key: Some(format!("TP-{id}")),
                ts: "2026-12-15T10:00:00Z".into(),
                ..Default::default()
            }
        };
    let make_chat = |id: &str, project_id: &str, project: &str, title: &str, unread: i64, last_id: i64| {
        InboxItem {
            id: id.into(),
            project_id: project_id.into(),
            project: project.into(),
            title: title.into(),
            unread,
            last_id,
            preview: format!("메시지 #{last_id}"),
            failed: false,
            at: "2026-12-15T10:00:00Z".into(),
        }
    };
    let make_online_state = |profile_id: &str, resp: InboxResponse| {
        let badge = summarize_profile_inbox(Some(&resp));
        ProfileInboxState {
            profile_id: profile_id.into(),
            status: ProfileConnectionStatus::Online,
            data: Some(resp),
            badge,
            error: String::new(),
            updated_at_ms: Some(1),
            stream_connected: true,
        }
    };

    let mut tracker = NativeNotificationTracker::new();

    // 1. Initial baseline snapshot seeds existing alerts & chats without firing OS notifications.
    let mut states = HashMap::new();
    states.insert(
        "prod".into(),
        make_online_state(
            "prod",
            InboxResponse {
                items: vec![make_chat("conv-1", "app", "앱", "질문", 1, 10)],
                notifications: vec![make_alert(
                    1,
                    "blocked",
                    "기존 막힘",
                    "답변 필요",
                    "#projects/app/blocked/gid-1",
                    Some(NotificationPriority::Urgent),
                )],
                notifications_push_min_priority: Some(NotificationPriority::Action),
                ..Default::default()
            },
        ),
    );
    states.insert(
        "local".into(),
        make_online_state(
            "local",
            InboxResponse {
                items: vec![],
                notifications: vec![],
                notifications_push_min_priority: Some(NotificationPriority::Urgent),
                ..Default::default()
            },
        ),
    );
    let snap1 = MultiInboxSnapshot {
        profiles: inputs.clone(),
        states: states.clone(),
    };
    assert!(tracker.ingest_snapshot(&snap1, true).is_empty());

    // 2. Subsequent snapshot with mixed priorities across both profiles:
    //    - prod (min=Action): Urgent blocked + Action routine_failed/ms_ready + Info deploy_done (filtered out) + new unread chat
    //    - local (min=Urgent): Action review_approved (filtered out) + Urgent routine_failed + unread chat (filtered out because min=Urgent)
    states.insert(
        "prod".into(),
        make_online_state(
            "prod",
            InboxResponse {
                items: vec![make_chat("conv-1", "app", "앱", "질문", 2, 11)],
                notifications: vec![
                    make_alert(
                        1,
                        "blocked",
                        "기존 막힘",
                        "답변 필요",
                        "#projects/app/blocked/gid-1",
                        Some(NotificationPriority::Urgent),
                    ),
                    make_alert(
                        2,
                        "blocked",
                        "TP-2 답변 필요",
                        "DB 스키마 확인",
                        "#projects/app/blocked/gid-2",
                        Some(NotificationPriority::Urgent),
                    ),
                    make_alert(
                        3,
                        "ms_ready",
                        "마일스톤 완료 대기",
                        "모든 하위 티켓 완료",
                        "#milestones/ms-42",
                        Some(NotificationPriority::Action),
                    ),
                    make_alert(
                        4,
                        "deploy_done",
                        "배포 완료",
                        "staging 배포 완료",
                        "#release",
                        Some(NotificationPriority::Info),
                    ),
                ],
                notifications_push_min_priority: Some(NotificationPriority::Action),
                ..Default::default()
            },
        ),
    );
    states.insert(
        "local".into(),
        make_online_state(
            "local",
            InboxResponse {
                items: vec![make_chat("conv-2", "core", "코어", "채팅", 1, 5)],
                notifications: vec![
                    make_alert(
                        10,
                        "review_approved",
                        "리뷰 승인",
                        "PR #10 승인",
                        "#board/TP-10",
                        Some(NotificationPriority::Action),
                    ),
                    make_alert(
                        11,
                        "routine_failed",
                        "자동화 실패",
                        "야간 점검 실패",
                        "#automations/rt-1/runs/99",
                        Some(NotificationPriority::Urgent),
                    ),
                ],
                notifications_push_min_priority: Some(NotificationPriority::Urgent),
                ..Default::default()
            },
        ),
    );
    let snap2 = MultiInboxSnapshot {
        profiles: inputs.clone(),
        states: states.clone(),
    };
    let emitted = tracker.ingest_snapshot(&snap2, true);
    assert_eq!(emitted.len(), 4);

    // Urgent items come first, titles include server profile name.
    assert_eq!(emitted[0].priority, NotificationPriority::Urgent);
    assert_eq!(emitted[1].priority, NotificationPriority::Urgent);
    assert!(emitted.iter().any(|n| n.title == "[운영 서버] TP-2 답변 필요"));
    assert!(emitted.iter().any(|n| n.title == "[로컬 서버] 자동화 실패"));
    assert!(emitted.iter().any(|n| n.title == "[운영 서버] 마일스톤 완료 대기"));
    assert!(emitted.iter().any(|n| n.title == "[운영 서버] 앱 · 질문"));
    // Info alert on prod, Action alert & chat on local (min=Urgent) must be filtered out.
    assert!(!emitted.iter().any(|n| n.tag == "tp:alert:prod:4"));
    assert!(!emitted.iter().any(|n| n.tag == "tp:alert:local:10"));
    assert!(!emitted.iter().any(|n| n.tag.starts_with("tp:chat:local:")));

    // 3. Re-ingesting the same snapshot emits nothing (deduplication).
    assert!(tracker.ingest_snapshot(&snap2, true).is_empty());

    // 4. Temporary offline -> online reconnect does not re-emit previously seen notifications.
    let mut offline_states = states.clone();
    offline_states.insert(
        "prod".into(),
        ProfileInboxState::empty("prod", ProfileConnectionStatus::Offline, "timeout"),
    );
    let snap_offline = MultiInboxSnapshot {
        profiles: inputs.clone(),
        states: offline_states,
    };
    assert!(tracker.ingest_snapshot(&snap_offline, true).is_empty());
    assert!(tracker.ingest_snapshot(&snap2, true).is_empty());

    // 5. Deep-link resolution from clicked notification tags.
    let profiles = vec![prod.clone(), local.clone()];
    let blocked_target = tracker
        .resolve_click_target("tp:alert:prod:2")
        .expect("blocked target");
    let blocked_plan = resolve_notification_deeplink(&blocked_target, Some("local"), &profiles);
    assert!(blocked_plan.switched_profile);
    assert_eq!(blocked_plan.target_profile_id, "prod");
    assert_eq!(
        blocked_plan.destination,
        InboxDestination::BoardTicket {
            ticket_gid: Some("gid-2".into()),
            ticket_key: Some("TP-2".into()),
            project_id: Some("app".into()),
            hash: "#projects/app/blocked/gid-2".into(),
        }
    );

    let auto_target = tracker
        .resolve_click_target("tp:alert:local:11")
        .expect("automation target");
    let auto_plan = resolve_notification_deeplink(&auto_target, Some("prod"), &profiles);
    assert!(auto_plan.switched_profile);
    assert_eq!(auto_plan.target_profile_id, "local");
    assert_eq!(
        auto_plan.destination,
        InboxDestination::WebRoute {
            tab: "automations".into(),
            sub: "rt-1/runs/99".into(),
            hash: "#automations/rt-1/runs/99".into(),
        }
    );

    let chat_target = tracker
        .resolve_click_target("tp:chat:prod:conv-1:11")
        .expect("chat target");
    assert!(matches!(chat_target, InboxTarget::Chat { last_id: 11, .. }));
    let chat_plan = resolve_notification_deeplink(&chat_target, Some("prod"), &profiles);
    assert!(!chat_plan.switched_profile);
    assert_eq!(
        chat_plan.destination,
        InboxDestination::Chat {
            project_id: "app".into(),
            conversation_id: Some("conv-1".into()),
            hash: "#projects/app/chat/conv-1".into(),
        }
    );

    // 6. Disabling notifications suppresses emission while advancing cursors so re-enabling won't replay.
    states.insert(
        "prod".into(),
        make_online_state(
            "prod",
            InboxResponse {
                items: vec![],
                notifications: vec![make_alert(
                    5,
                    "blocked",
                    "무음 중 막힘",
                    "body",
                    "#board/TP-5",
                    Some(NotificationPriority::Urgent),
                )],
                notifications_push_min_priority: Some(NotificationPriority::Action),
                ..Default::default()
            },
        ),
    );
    let snap3 = MultiInboxSnapshot {
        profiles: inputs,
        states,
    };
    assert!(tracker.ingest_snapshot(&snap3, false).is_empty());
    assert!(tracker.ingest_snapshot(&snap3, true).is_empty());
}

#[test]
fn tray_badge_summary_and_profile_store_tray_notification_preferences() {
    use tp_core::{
        MemoryConfigBackend, MemoryTokenStore, MultiInboxProfileInput, MultiInboxSnapshot,
        ProfileColor, ProfileConnectionStatus, ProfileInboxBadge, ProfileInboxState, ProfileStore,
        ServerProfile, summarize_tray_badge,
    };

    let p1 = ServerProfile {
        id: "p1".into(),
        name: "A".into(),
        url: "https://a.example.com".into(),
        color: ProfileColor::Primary,
        login: None,
        meta: None,
        meta_legacy: false,
    };
    let p2 = ServerProfile {
        id: "p2".into(),
        name: "B".into(),
        url: "https://b.example.com".into(),
        color: ProfileColor::Info,
        login: None,
        meta: None,
        meta_legacy: false,
    };
    let mut states = HashMap::new();
    states.insert(
        "p1".into(),
        ProfileInboxState {
            profile_id: "p1".into(),
            status: ProfileConnectionStatus::Online,
            data: None,
            badge: ProfileInboxBadge {
                urgent: 2,
                action: 1,
                info: 5,
                actionable: 3,
                chat_unread: 4,
                chat_threads: 1,
                total_badge_count: 7,
            },
            error: String::new(),
            updated_at_ms: Some(1),
            stream_connected: true,
        },
    );
    states.insert(
        "p2".into(),
        ProfileInboxState {
            profile_id: "p2".into(),
            status: ProfileConnectionStatus::Offline,
            data: None,
            badge: ProfileInboxBadge {
                urgent: 9,
                action: 9,
                info: 0,
                actionable: 18,
                chat_unread: 9,
                chat_threads: 1,
                total_badge_count: 27,
            },
            error: "down".into(),
            updated_at_ms: None,
            stream_connected: false,
        },
    );
    let snap = MultiInboxSnapshot {
        profiles: vec![
            MultiInboxProfileInput::new(p1, Some("t1".into())),
            MultiInboxProfileInput::new(p2, Some("t2".into())),
        ],
        states,
    };
    let summary = summarize_tray_badge(&snap);
    assert_eq!(summary.urgent, 2);
    assert_eq!(summary.action, 1);
    assert_eq!(summary.chat_unread, 4);
    assert_eq!(summary.total_attention, 7);
    assert_eq!(summary.badge_text.as_deref(), Some("7"));
    assert_eq!(summary.tooltip, "toothpaste — 긴급 2 · 조치 1 · 채팅 4");

    // ProfileStore persistence for minimize_to_tray, always_show_tray_icon & native_notifications_enabled (defaults true)
    let cfg = Arc::new(MemoryConfigBackend::new());
    let toks = Arc::new(MemoryTokenStore::new());
    let store = ProfileStore::open(cfg.clone(), toks.clone()).expect("open");
    assert!(store.minimize_to_tray());
    assert!(store.always_show_tray_icon());
    assert!(store.native_notifications_enabled());
    // Toggling minimize_to_tray independently keeps always_show_tray_icon intact across reload.
    assert!(!store.set_minimize_to_tray(false).expect("set tray"));
    assert!(store.always_show_tray_icon());
    assert!(
        !store
            .set_native_notifications_enabled(false)
            .expect("set notif")
    );

    let reloaded = ProfileStore::open(cfg.clone(), toks.clone()).expect("reload");
    assert!(!reloaded.minimize_to_tray());
    assert!(reloaded.always_show_tray_icon());
    assert!(!reloaded.native_notifications_enabled());
    assert!(
        !reloaded
            .set_always_show_tray_icon(false)
            .expect("set always show tray false")
    );
    assert!(reloaded.set_minimize_to_tray(true).expect("restore tray"));
    assert!(
        reloaded
            .set_native_notifications_enabled(true)
            .expect("restore notif")
    );

    let reloaded_again = ProfileStore::open(cfg, toks).expect("reload again");
    assert!(reloaded_again.minimize_to_tray());
    assert!(!reloaded_again.always_show_tray_icon());
    assert!(
        reloaded_again
            .set_always_show_tray_icon(true)
            .expect("restore always show tray")
    );

    // Legacy config without always_show_tray_icon preserves minimize_to_tray=false compatibility.
    use tp_core::ConfigBackend as _;
    let legacy_cfg = Arc::new(MemoryConfigBackend::new());
    legacy_cfg
        .save(r#"{"version":1,"profiles":[],"minimize_to_tray":false}"#)
        .expect("save legacy");
    let legacy_store =
        ProfileStore::open(legacy_cfg.clone(), Arc::new(MemoryTokenStore::new())).expect("open legacy");
    assert!(!legacy_store.minimize_to_tray());
    assert!(!legacy_store.always_show_tray_icon());
    assert!(
        legacy_store
            .set_always_show_tray_icon(true)
            .expect("enable always show independently")
    );
    let legacy_reloaded =
        ProfileStore::open(legacy_cfg, Arc::new(MemoryTokenStore::new())).expect("reload legacy");
    assert!(!legacy_reloaded.minimize_to_tray());
    assert!(legacy_reloaded.always_show_tray_icon());
}

#[tokio::test]
async fn chat_draft_isolation_and_lazy_new_conversation_with_multi_repo_selection() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tp_core::{
        ChatDraftKey, ChatDraftStore, DraftAttachment, Project, ProjectRepo, build_chat_send_files,
        infer_content_type, is_image_filename, project_supports_new_chat_repo_picker,
        resolve_new_chat_repo,
    };

    let create_calls = Arc::new(AtomicUsize::new(0));
    let create_calls_h = create_calls.clone();

    let (base, recorded, server_handle) = spawn_mock_server(move |req| {
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/chat/new") => {
                let n = create_calls_h.fetch_add(1, Ordering::SeqCst) + 1;
                MockReply::json(200, serde_json::json!({ "id": format!("conv-created-{n}") }))
            }
            ("POST", "/api/chat/send") => {
                MockReply::json(200, serde_json::json!({ "turn": 1 }))
            }
            _ => MockReply::json(404, serde_json::json!({ "error": "not found" })),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base, Some("tok".to_string()))).unwrap();

    // ① Conversation A unsent text + test file -> switch to B -> B must not expose/send A's draft
    let mut store = ChatDraftStore::default();
    let key_a = ChatDraftKey::conversation("prof-1", "proj-1", "conv-a");
    let key_b = ChatDraftKey::conversation("prof-1", "proj-1", "conv-b");
    let key_prof2_a = ChatDraftKey::conversation("prof-2", "proj-1", "conv-a");

    let att_a = DraftAttachment {
        name: "spec.txt".to_string(),
        content_type: infer_content_type("spec.txt").to_string(),
        bytes: b"draft-a-bytes".to_vec(),
        is_image: is_image_filename("spec.txt"),
    };
    store.save_composer(key_a.clone(), "draft A".to_string(), vec![att_a]);

    let active_b = store.draft_or_default(&key_b);
    assert!(active_b.text.is_empty());
    assert!(active_b.attachments.is_empty());

    // ② Delayed send in A while user composes draft in B -> A completes -> B draft preserved
    store.mark_sending(key_a.clone());
    store.save_composer(key_b.clone(), "draft B".to_string(), Vec::new());
    let should_clear_active = store.complete_send(&key_a, Some(&key_b), true);
    assert!(!should_clear_active);
    assert!(store.get(&key_a).is_none());
    assert_eq!(store.draft_or_default(&key_b).text, "draft B");

    // ③ Server profile switch isolates drafts with identical project/conversation ids
    assert!(store.draft_or_default(&key_prof2_a).text.is_empty());

    // ④ Clicking "새 대화" enters local NewDraft without calling /api/chat/new;
    //    first send in unsorted multi-repo project calls /api/chat/new with selected repo.
    let unsorted_project = Project {
        id: "unsorted".to_string(),
        name: "미분류".to_string(),
        unsorted: true,
        repo: Some("repo-alpha".to_string()),
        path_ok: true,
        repos: vec![
            ProjectRepo {
                name: "repo-alpha".to_string(),
                path_ok: true,
                ..ProjectRepo::default()
            },
            ProjectRepo {
                name: "repo-beta".to_string(),
                path_ok: true,
                ..ProjectRepo::default()
            },
        ],
        ..Project::default()
    };
    assert!(project_supports_new_chat_repo_picker(&unsorted_project));

    let key_new = ChatDraftKey::new_draft("prof-1", &unsorted_project.id);
    store.set_selected_repo(key_new.clone(), Some("repo-beta".to_string()));
    store.set_text(key_new.clone(), "hello beta".to_string());

    // Before first send (e.g. if user cancels/leaves), create_conversation was never called.
    assert_eq!(create_calls.load(Ordering::SeqCst), 0);

    // Now simulate first send from NewDraft
    let selected_repo = resolve_new_chat_repo(
        &unsorted_project,
        store
            .get(&key_new)
            .and_then(|d| d.selected_repo.as_deref()),
    );
    assert_eq!(selected_repo.as_deref(), Some("repo-beta"));

    let draft = store.draft_or_default(&key_new);
    let files = build_chat_send_files(&draft.attachments).unwrap();
    store.mark_sending(key_new.clone());
    let created = client
        .create_conversation(&unsorted_project.id, selected_repo.as_deref())
        .await
        .expect("lazy create");
    assert_eq!(created.id, "conv-created-1");
    let send_res = client
        .send_chat_message(&created.id, &draft.text, &files)
        .await
        .expect("send first message");
    assert_eq!(send_res.turn, 1);
    assert!(store.complete_send(&key_new, Some(&key_new), true));
    assert!(store.get(&key_new).is_none());

    assert_eq!(create_calls.load(Ordering::SeqCst), 1);
    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].path, "/api/chat/new");
    let create_body: serde_json::Value = serde_json::from_str(&reqs[0].body).unwrap();
    assert_eq!(create_body["project"], "unsorted");
    assert_eq!(create_body["repo"], "repo-beta");

    assert_eq!(reqs[1].path, "/api/chat/send");
    let send_body: serde_json::Value = serde_json::from_str(&reqs[1].body).unwrap();
    assert_eq!(send_body["id"], "conv-created-1");
    assert_eq!(send_body["text"], "hello beta");

    server_handle.abort();
}

#[tokio::test]
async fn onboard_api_client_endpoints_and_config_updates_roundtrip() {
    use tp_core::{
        ConfigUpdateItem, OnboardCheckPathRequest, OnboardCloneRequest, OnboardCloneStatus,
    };

    let (base_url, recorded, server_handle) = spawn_mock_server(|req| {
        let reply = |status: u16, body: &str| MockReply::Json {
            status,
            body: body.to_string(),
        };
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/onboard/github-repos") => reply(
                200,
                r#"{"repos":[{"full_name":"acme/app","description":"Main app","default_branch":"main"}]}"#,
            ),
            ("GET", "/api/onboard/github-repos?refresh=1") => reply(
                200,
                r#"{"repos":[{"full_name":"acme/app","description":"Refreshed","default_branch":"main"},{"full_name":"acme/api","description":null,"default_branch":"main"}]}"#,
            ),
            ("GET", "/api/onboard/asana-projects") => reply(
                200,
                r#"{"projects":[{"gid":"111","name":"Alpha"}]}"#,
            ),
            ("GET", "/api/onboard/asana-projects?refresh=1") => reply(
                200,
                r#"{"projects":[{"gid":"111","name":"Alpha"},{"gid":"222","name":"Beta"}]}"#,
            ),
            ("POST", "/api/onboard/check-path") => reply(
                200,
                r#"{"exists":true,"is_git":true,"origin":"https://github.com/acme/app.git","matches":true}"#,
            ),
            ("POST", "/api/onboard/clone") => reply(
                200,
                r#"{"id":42,"github":"acme/app","path":"/tmp/repos/app","status":"running","error":null}"#,
            ),
            ("GET", "/api/onboard/clone?id=42") => reply(
                200,
                r#"{"id":42,"github":"acme/app","path":"/tmp/repos/app","status":"done","error":null}"#,
            ),
            ("GET", "/api/onboard/clone?id=999") => reply(404, r#"{"error":"not found"}"#),
            ("POST", "/api/config") => {
                let body: serde_json::Value =
                    serde_json::from_str(&req.body).unwrap_or_default();
                if body["updates"][0]["scope"] == "project.bad" {
                    reply(400, r#"{"errors":["id 형식이 잘못됐어요"]}"#)
                } else {
                    reply(
                        200,
                        r#"{"ok":true,"changes":[{"scope":"project.alpha","key":"name","old":null,"new":"Alpha"}]}"#,
                    )
                }
            }
            _ => reply(404, r#"{"error":"unexpected route"}"#),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig {
        base_url,
        token: Some("tok".to_string()),
    })
    .unwrap();

    let gh1 = client.fetch_onboard_github_repos(false).await.unwrap();
    assert_eq!(gh1.repos.len(), 1);
    assert_eq!(gh1.repos[0].full_name, "acme/app");

    let gh2 = client.fetch_onboard_github_repos(true).await.unwrap();
    assert_eq!(gh2.repos.len(), 2);
    assert_eq!(gh2.repos[1].full_name, "acme/api");

    let as1 = client.fetch_onboard_asana_projects(false).await.unwrap();
    assert_eq!(as1.projects.len(), 1);
    assert_eq!(as1.projects[0].gid, "111");

    let as2 = client.fetch_onboard_asana_projects(true).await.unwrap();
    assert_eq!(as2.projects.len(), 2);

    let check = client
        .check_onboard_path(&OnboardCheckPathRequest {
            path: "/tmp/repos/app".to_string(),
            github: "acme/app".to_string(),
        })
        .await
        .unwrap();
    assert!(check.exists && check.is_git && check.matches);

    let started = client
        .start_onboard_clone(&OnboardCloneRequest {
            github: "acme/app".to_string(),
            name: "app".to_string(),
        })
        .await
        .unwrap();
    assert_eq!(started.id, 42);
    assert_eq!(started.status, OnboardCloneStatus::Running);

    let polled = client.fetch_onboard_clone(42).await.unwrap();
    assert_eq!(polled.status, OnboardCloneStatus::Done);

    let missing = client.fetch_onboard_clone(999).await;
    assert!(matches!(
        missing,
        Err(CoreError::Api {
            status: 404,
            ref message
        }) if message == "not found"
    ));

    let updates = vec![ConfigUpdateItem {
        scope: "project.alpha".to_string(),
        create: true,
        value: serde_json::json!({ "name": "Alpha", "source": "github" }),
    }];
    let dry = client.post_config_updates(&updates, true).await.unwrap();
    assert_eq!(dry.changes.len(), 1);
    assert_eq!(dry.changes[0].scope, "project.alpha");

    let saved = client.post_config_updates(&updates, false).await.unwrap();
    assert_eq!(saved.changes.len(), 1);

    let bad = client
        .post_config_updates(
            &[ConfigUpdateItem {
                scope: "project.bad".to_string(),
                create: true,
                value: serde_json::json!({}),
            }],
            true,
        )
        .await;
    assert!(matches!(
        bad,
        Err(CoreError::ConfigValidation { ref errors, .. })
            if errors == &vec!["id 형식이 잘못됐어요".to_string()]
    ));

    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 11);
    let check_body: serde_json::Value = serde_json::from_str(&reqs[4].body).unwrap();
    assert_eq!(check_body["path"], "/tmp/repos/app");
    assert_eq!(check_body["github"], "acme/app");

    let clone_body: serde_json::Value = serde_json::from_str(&reqs[5].body).unwrap();
    assert_eq!(clone_body["github"], "acme/app");
    assert_eq!(clone_body["name"], "app");

    let dry_body: serde_json::Value = serde_json::from_str(&reqs[8].body).unwrap();
    assert_eq!(dry_body["dry_run"], true);
    let save_body: serde_json::Value = serde_json::from_str(&reqs[9].body).unwrap();
    assert_eq!(save_body["dry_run"], false);

    server_handle.abort();
}

#[tokio::test]
async fn agent_fallback_clear_cooldown_posts_single_and_all() {
    let (base_url, recorded, server_handle) = spawn_mock_server(|req| {
        if req.method == "POST" && req.path == "/api/agent-fallback/clear" {
            let body: serde_json::Value =
                serde_json::from_str(&req.body).unwrap_or(serde_json::Value::Null);
            if let Some(p) = body.get("provider").and_then(|v| v.as_str()) {
                return MockReply::json(
                    200,
                    serde_json::json!({
                        "ok": true,
                        "cleared": [p],
                        "agent_fallback": {
                            "enabled": true,
                            "order": ["claude", "codex", "agy"],
                            "utilization_threshold": 98,
                            "cooldown_minutes": 30,
                            "cooldowns": {
                                "codex": {
                                    "provider": "codex",
                                    "until": "2026-12-17T04:00:00+00:00",
                                    "reason": "usage_limit",
                                    "updated_at": "2026-12-17T03:00:00+00:00"
                                }
                            }
                        }
                    }),
                );
            }
            return MockReply::json(
                200,
                serde_json::json!({
                    "ok": true,
                    "cleared": ["codex"],
                    "agent_fallback": {
                        "enabled": true,
                        "order": ["claude", "codex", "agy"],
                        "utilization_threshold": 98,
                        "cooldown_minutes": 30,
                        "cooldowns": {}
                    }
                }),
            );
        }
        MockReply::json(404, serde_json::json!({ "error": "not found" }))
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, None)).expect("client");
    let one = client
        .clear_agent_fallback_cooldown(Some("claude"))
        .await
        .expect("clear single");
    assert!(one.ok);
    assert_eq!(one.cleared, vec!["claude"]);
    assert!(one.agent_fallback.cooldowns.contains_key("codex"));

    let all = client
        .clear_agent_fallback_cooldown(None)
        .await
        .expect("clear all");
    assert!(all.ok);
    assert_eq!(all.cleared, vec!["codex"]);
    assert!(all.agent_fallback.cooldowns.is_empty());

    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 2);
    let b0: serde_json::Value = serde_json::from_str(&reqs[0].body).unwrap();
    assert_eq!(b0, serde_json::json!({ "provider": "claude" }));
    let b1: serde_json::Value = serde_json::from_str(&reqs[1].body).unwrap();
    assert_eq!(b1, serde_json::json!({}));

    server_handle.abort();
}

#[tokio::test]
async fn chat_main_memory_search_reset_and_btw_client_endpoints() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tp_core::{
        ChatBtwPromoteRequest, ChatBtwStreamEvent, ChatLiveTurn, PROJECT_MEMORY_MAX_CHARS,
        SearchSnippetPart, parse_search_snippet_highlights,
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let recorded: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded_srv = recorded.clone();

    let server_handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let recorded_conn = recorded_srv.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut lines = raw.split("\r\n");
                let req_line = lines.next().unwrap_or("");
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let body = raw
                    .split_once("\r\n\r\n")
                    .map(|(_, b)| b.to_string())
                    .unwrap_or_default();
                recorded_conn
                    .lock()
                    .unwrap()
                    .push((method.clone(), path.clone(), body));

                let (status, content_type, resp_body) = match (method.as_str(), path.as_str()) {
                    ("GET", p) if p.starts_with("/api/chat/main?") => (
                        "200 OK",
                        "application/json",
                        r#"{"conversation":{"id":"c-main-1","repo":"app","project_id":"p1","title":"App","created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-17T00:00:00Z","is_main":true}}"#
                            .to_string(),
                    ),
                    ("GET", p) if p.starts_with("/api/chat/memory?") => (
                        "200 OK",
                        "application/json",
                        r#"{"project_id":"p1","content":"remember this","updated_at":"2026-12-17T00:00:00Z","updated_by":"owner","max_length":4000}"#
                            .to_string(),
                    ),
                    ("PUT", "/api/chat/memory") => (
                        "200 OK",
                        "application/json",
                        r#"{"ok":true,"project_id":"p1","content":"updated memory","updated_at":"2026-12-17T01:00:00Z","updated_by":"owner","max_length":4000}"#
                            .to_string(),
                    ),
                    ("GET", p) if p.starts_with("/api/chat/search?") => (
                        "200 OK",
                        "application/json",
                        r#"{"project_id":"p1","query":"deploy","results":[{"message_id":42,"conversation_id":"c-arch-1","conversation_title":"Old chat","project_id":"p1","role":"assistant","snippet":"run <mark>deploy</mark> script","ts":"2026-12-10T00:00:00Z","is_main":false,"is_archive":true}]}"#
                            .to_string(),
                    ),
                    ("POST", "/api/chat/reset") => (
                        "200 OK",
                        "application/json",
                        r#"{"ok":true,"id":"c-main-1","message_id":99,"conversation":{"id":"c-main-1","repo":"app","project_id":"p1","title":"App","created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-17T01:05:00Z","is_main":true}}"#
                            .to_string(),
                    ),
                    ("POST", "/api/chat/btw/send") => (
                        "200 OK",
                        "application/json",
                        r#"{"ok":true,"thread_id":"btw-123","message_id":2,"mode":"fork","reason":"warm_cache"}"#
                            .to_string(),
                    ),
                    ("GET", p) if p.starts_with("/api/chat/btw/stream?") => (
                        "200 OK",
                        "text/event-stream; charset=utf-8",
                        concat!(
                            "event: ready\n",
                            "data: {\"thread_id\":\"btw-123\",\"project_id\":\"p1\",\"mode\":\"fork\",\"message_id\":2,\"turn\":2,\"agent\":\"claude\",\"running\":true,\"since\":\"2026-12-17T01:06:00Z\",\"messages\":[{\"id\":1,\"role\":\"user\",\"text\":\"quick q\",\"ts\":\"2026-12-17T01:06:00Z\",\"failed\":false,\"attachments\":[]}],\"text\":\"\",\"tools\":[],\"log\":\"\"}\n\n",
                            "event: delta\n",
                            "data: {\"thread_id\":\"btw-123\",\"message_id\":2,\"turn\":2,\"text\":\"Quick \"}\n\n",
                            "event: delta\n",
                            "data: {\"thread_id\":\"btw-123\",\"message_id\":2,\"turn\":2,\"text\":\"answer\"}\n\n",
                            "event: done\n",
                            "data: {\"thread_id\":\"btw-123\",\"message_id\":2,\"turn\":2,\"status\":\"completed\",\"failed\":false,\"message\":{\"id\":2,\"role\":\"assistant\",\"text\":\"Quick answer\",\"ts\":\"2026-12-17T01:06:01Z\",\"failed\":false,\"attachments\":[]},\"messages\":[{\"id\":1,\"role\":\"user\",\"text\":\"quick q\",\"ts\":\"2026-12-17T01:06:00Z\",\"failed\":false,\"attachments\":[]},{\"id\":2,\"role\":\"assistant\",\"text\":\"Quick answer\",\"ts\":\"2026-12-17T01:06:01Z\",\"failed\":false,\"attachments\":[]}]}\n\n"
                        )
                        .to_string(),
                    ),
                    ("POST", "/api/chat/btw/stop") => (
                        "200 OK",
                        "application/json",
                        r#"{"ok":true,"thread_id":"btw-123"}"#.to_string(),
                    ),
                    ("DELETE", p) if p.starts_with("/api/chat/btw?") => (
                        "200 OK",
                        "application/json",
                        r#"{"ok":true,"thread_id":"btw-123"}"#.to_string(),
                    ),
                    ("POST", "/api/chat/btw/promote") => (
                        "200 OK",
                        "application/json",
                        r#"{"ok":true,"project_id":"p1","content":"updated memory\n\nQuick answer","updated_at":"2026-12-17T01:07:00Z","updated_by":"owner","max_length":4000,"truncated":false}"#
                            .to_string(),
                    ),
                    _ => (
                        "404 Not Found",
                        "application/json",
                        r#"{"error":"not found"}"#.to_string(),
                    ),
                };

                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });

    let client = TpClient::new(ApiClientConfig {
        base_url: format!("http://{addr}"),
        token: None,
    })
    .unwrap();

    let main_conv = client.fetch_main_conversation("p1").await.unwrap();
    assert_eq!(main_conv.conversation.id, "c-main-1");
    assert!(main_conv.conversation.is_main);

    let mem = client.fetch_project_memory("p1").await.unwrap();
    assert_eq!(mem.content, "remember this");
    assert_eq!(mem.max_length, PROJECT_MEMORY_MAX_CHARS);

    let saved = client
        .save_project_memory("p1", "updated memory")
        .await
        .unwrap();
    assert!(saved.ok);
    assert_eq!(saved.content, "updated memory");

    let search = client
        .search_chat_messages("p1", "deploy", Some(10))
        .await
        .unwrap();
    assert_eq!(search.results.len(), 1);
    assert_eq!(search.results[0].conversation_id, "c-arch-1");
    assert!(search.results[0].is_archive);
    let parts = parse_search_snippet_highlights(&search.results[0].snippet);
    assert_eq!(
        parts,
        vec![
            SearchSnippetPart {
                text: "run ".to_string(),
                highlighted: false
            },
            SearchSnippetPart {
                text: "deploy".to_string(),
                highlighted: true
            },
            SearchSnippetPart {
                text: " script".to_string(),
                highlighted: false
            },
        ]
    );

    let reset = client
        .reset_chat_session(Some("p1"), Some("c-main-1"))
        .await
        .unwrap();
    assert!(reset.ok);
    assert_eq!(reset.message_id, 99);

    let btw_sent = client
        .send_btw_message(Some("p1"), None, "quick q", &[])
        .await
        .unwrap();
    assert!(btw_sent.ok);
    assert_eq!(btw_sent.thread_id, "btw-123");
    assert_eq!(btw_sent.mode, "fork");

    let mut btw_stream = client
        .connect_btw_stream("btw-123", Some(2))
        .await
        .unwrap();
    let mut live = ChatLiveTurn::default();
    let mut done_event = None;
    while let Some(ev) = btw_stream.next_event().await {
        let ev = ev.unwrap();
        match &ev {
            ChatBtwStreamEvent::Done(done) => {
                done_event = Some(done.clone());
                break;
            }
            _ => {
                live.apply_btw_event(&ev);
            }
        }
    }
    assert_eq!(live.text, "Quick answer");
    let done = done_event.expect("btw done event");
    assert_eq!(done.status, "completed");
    assert_eq!(done.messages.len(), 2);

    let stopped = client.stop_btw("btw-123").await.unwrap();
    assert!(stopped.ok);

    let promoted = client
        .promote_btw(&ChatBtwPromoteRequest {
            thread_id: Some("btw-123".to_string()),
            message_id: Some(2),
            project: Some("p1".to_string()),
            text: None,
            mode: Some("append".to_string()),
        })
        .await
        .unwrap();
    assert!(promoted.ok);
    assert!(!promoted.truncated);
    assert!(promoted.content.contains("Quick answer"));

    let deleted = client.delete_btw("btw-123").await.unwrap();
    assert!(deleted.ok);

    let reqs = recorded.lock().unwrap();
    assert_eq!(reqs.len(), 10);
    assert_eq!(reqs[0].0, "GET");
    assert!(reqs[0].1.starts_with("/api/chat/main?project=p1"));
    assert_eq!(reqs[1].0, "GET");
    assert!(reqs[1].1.starts_with("/api/chat/memory?project=p1"));
    assert_eq!(reqs[2].0, "PUT");
    assert_eq!(reqs[2].1, "/api/chat/memory");
    assert_eq!(reqs[3].0, "GET");
    assert!(reqs[3].1.contains("q=deploy") && reqs[3].1.contains("limit=10"));
    assert_eq!(reqs[4].0, "POST");
    assert_eq!(reqs[4].1, "/api/chat/reset");
    assert_eq!(reqs[5].0, "POST");
    assert_eq!(reqs[5].1, "/api/chat/btw/send");
    assert_eq!(reqs[6].0, "GET");
    assert!(reqs[6].1.contains("thread_id=btw-123") && reqs[6].1.contains("message_id=2"));
    assert_eq!(reqs[7].0, "POST");
    assert_eq!(reqs[7].1, "/api/chat/btw/stop");
    assert_eq!(reqs[8].0, "POST");
    assert_eq!(reqs[8].1, "/api/chat/btw/promote");
    assert_eq!(reqs[9].0, "DELETE");
    assert_eq!(reqs[9].1, "/api/chat/btw?thread_id=btw-123");

    server_handle.abort();
}

#[test]
fn chat_reset_alignment_btw_command_and_archive_helpers() {
    use tp_core::{
        ChatBubbleAlignment, Conversation, archived_conversations, chat_bubble_alignment,
        parse_btw_command,
    };
    assert_eq!(chat_bubble_alignment("reset"), ChatBubbleAlignment::Center);
    assert_eq!(
        chat_bubble_alignment("compaction"),
        ChatBubbleAlignment::Center
    );
    assert_eq!(chat_bubble_alignment("user"), ChatBubbleAlignment::End);
    assert_eq!(
        chat_bubble_alignment("assistant"),
        ChatBubbleAlignment::Start
    );

    assert_eq!(parse_btw_command("/btw"), Some(""));
    assert_eq!(parse_btw_command("  /btw  "), Some(""));
    assert_eq!(parse_btw_command("/btw what is this?"), Some("what is this?"));
    assert_eq!(parse_btw_command("/btw\nmultiline"), Some("multiline"));
    assert_eq!(parse_btw_command("/btwx foo"), None);
    assert_eq!(parse_btw_command("hello /btw world"), None);

    let convs = vec![
        Conversation {
            id: "main".to_string(),
            is_main: true,
            ..Conversation::default()
        },
        Conversation {
            id: "old-1".to_string(),
            is_main: false,
            ..Conversation::default()
        },
    ];
    let archives = archived_conversations(&convs);
    assert_eq!(archives.len(), 1);
    assert_eq!(archives[0].id, "old-1");
}

#[test]
fn global_chat_agent_resolution_and_picker_transitions() {
    let mut global = GlobalConf {
        agent: "codex".to_string(),
        ..GlobalConf::default()
    };
    assert!(global.chat_agent_conf().is_none());
    let eff_fallback = global.resolve_chat_agent(None);
    assert_eq!(eff_fallback.tool, "codex");
    assert_eq!(eff_fallback.model, None);
    assert_eq!(eff_fallback.effort, None);
    assert_eq!(eff_fallback.summary_label(), "codex");

    // Set global.agents.chat independently of global.agents.work
    global.agents.insert(
        "work".to_string(),
        AgentConf {
            tool: Some("codex".to_string()),
            model: Some("gpt-5.4".to_string()),
            effort: Some("high".to_string()),
            ultracode: None,
            ..AgentConf::default()
        },
    );
    global.agents.insert(
        AGENT_ROLE_CHAT.to_string(),
        AgentConf {
            tool: Some("claude".to_string()),
            model: Some("sonnet".to_string()),
            effort: Some("medium".to_string()),
            ultracode: Some(true),
            ..AgentConf::default()
        },
    );
    assert_eq!(
        global.chat_agent_conf().and_then(|c| c.tool.as_deref()),
        Some("claude")
    );
    let eff_chat = global.resolve_chat_agent(None);
    assert_eq!(eff_chat.tool, "claude");
    assert_eq!(eff_chat.model.as_deref(), Some("sonnet"));
    assert_eq!(eff_chat.effort.as_deref(), Some("medium"));
    assert!(eff_chat.ultracode);
    assert_eq!(eff_chat.summary_label(), "claude · sonnet · medium · ultracode");

    // Per-conversation override takes precedence; ultracode disabled on non-claude tools
    let override_codex = AgentConf {
        tool: Some("codex".to_string()),
        model: Some("gpt-5.4".to_string()),
        effort: Some("xhigh".to_string()),
        ultracode: Some(true),
        ..AgentConf::default()
    };
    let eff_override = global.resolve_chat_agent(Some(&override_codex));
    assert_eq!(eff_override.tool, "codex");
    assert_eq!(eff_override.model.as_deref(), Some("gpt-5.4"));
    assert_eq!(eff_override.effort.as_deref(), Some("xhigh"));
    assert!(!eff_override.ultracode);

    // Picker transition helpers
    assert_eq!(chat_agent_select_tool(None), None);
    assert_eq!(
        chat_agent_select_tool(Some("agy")),
        Some(AgentConf {
            tool: Some("agy".to_string()),
            model: None,
            effort: None,
            ultracode: None,
            ..AgentConf::default()
        })
    );

    // Selecting a model while inheriting global chat default pins effective tool, preserves ultracode on claude, and drops incompatible effort
    let next_model = chat_agent_select_model(
        None,
        &eff_chat,
        Some("opus"),
        &["low".to_string(), "high".to_string()],
    );
    assert_eq!(
        next_model,
        Some(AgentConf {
            tool: Some("claude".to_string()),
            model: Some("opus".to_string()),
            effort: None,
            ultracode: Some(true),
            ..AgentConf::default()
        })
    );

    // Selecting effort preserves tool, model & ultracode
    let next_effort = chat_agent_select_effort(next_model.as_ref(), &eff_chat, Some("high"));
    assert_eq!(
        next_effort,
        Some(AgentConf {
            tool: Some("claude".to_string()),
            model: Some("opus".to_string()),
            effort: Some("high".to_string()),
            ultracode: Some(true),
            ..AgentConf::default()
        })
    );

    // AgentModelsState::efforts_for prefers model-specific efforts over tool fallback
    let mut models_state = AgentModelsState::default();
    models_state.agent_models.insert(
        "codex".to_string(),
        vec![AgentModel {
            id: "gpt-5.4".to_string(),
            name: "GPT-5.4".to_string(),
            efforts: vec!["medium".to_string(), "xhigh".to_string()],
            default_effort: Some("medium".to_string()),
        }],
    );
    let mut fallback_efforts = HashMap::new();
    fallback_efforts.insert(
        "codex".to_string(),
        vec!["low".to_string(), "medium".to_string(), "high".to_string()],
    );
    assert_eq!(
        models_state.efforts_for("codex", Some("gpt-5.4"), &fallback_efforts),
        vec!["medium".to_string(), "xhigh".to_string()]
    );
    assert_eq!(
        models_state.efforts_for("codex", None, &fallback_efforts),
        vec!["low".to_string(), "medium".to_string(), "high".to_string()]
    );

    // ChatDraftStore stores and clears selected_agent cleanly
    let mut drafts = ChatDraftStore::default();
    let key = ChatDraftKey::new_draft("prof-1", "proj-1");
    drafts.set_selected_agent(key.clone(), next_effort.clone());
    assert_eq!(
        drafts.get(&key).and_then(|d| d.selected_agent.clone()),
        next_effort
    );
    drafts.set_selected_agent(key.clone(), None);
    assert!(drafts.get(&key).is_none());
}

#[tokio::test]
async fn chat_agent_client_endpoints_and_conversation_fields() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen_requests: Arc<Mutex<Vec<(String, String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_clone = Arc::clone(&seen_requests);

    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let seen = Arc::clone(&seen_clone);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first = req.lines().next().unwrap_or("");
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let body_str = req.split("\r\n\r\n").nth(1).unwrap_or("");
                let body_val: Value = serde_json::from_str(body_str).unwrap_or(Value::Null);
                seen.lock()
                    .unwrap()
                    .push((method.clone(), path.clone(), body_val.clone()));

                let (status, resp_body) = match (method.as_str(), path.as_str()) {
                    ("GET", p) if p.starts_with("/api/chat/main?") => (
                        "200 OK",
                        r#"{"conversation":{"id":"c-main-1","repo":"r1","project_id":"p1","title":"Main","is_main":true,"agent":{"tool":"claude","model":"opus","effort":"high"},"effective_agent":{"tool":"claude","model":"opus","effort":"high","ultracode":false},"created_at":"2026-12-18T00:00:00Z","updated_at":"2026-12-18T00:00:00Z"}}"#.to_string(),
                    ),
                    ("POST", "/api/chat/agent") => {
                        if body_val.get("agent").is_some_and(Value::is_null) {
                            (
                                "200 OK",
                                r#"{"ok":true,"id":"c-main-1","conversation":{"id":"c-main-1","repo":"r1","project_id":"p1","title":"Main","is_main":true,"agent":null,"effective_agent":{"tool":"codex","model":"gpt-5.4","effort":"medium","ultracode":false},"created_at":"2026-12-18T00:00:00Z","updated_at":"2026-12-18T00:00:00Z"}}"#.to_string(),
                            )
                        } else {
                            (
                                "200 OK",
                                r#"{"ok":true,"id":"c-main-1","conversation":{"id":"c-main-1","repo":"r1","project_id":"p1","title":"Main","is_main":true,"agent":{"tool":"agy","model":"neon","effort":"high"},"effective_agent":{"tool":"agy","model":"neon","effort":"high","ultracode":false},"created_at":"2026-12-18T00:00:00Z","updated_at":"2026-12-18T00:00:00Z"}}"#.to_string(),
                            )
                        }
                    }
                    ("POST", "/api/chat/new") => (
                        "200 OK",
                        r#"{"ok":true,"id":"c-new-99"}"#.to_string(),
                    ),
                    ("POST", "/api/chat/send") => (
                        "200 OK",
                        r#"{"ok":true,"turn":42}"#.to_string(),
                    ),
                    _ => ("404 Not Found", r#"{"error":"not found"}"#.to_string()),
                };

                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });

    let client = TpClient::new(ApiClientConfig {
        base_url: format!("http://{addr}"),
        token: None,
    })
    .unwrap();

    // 1. Deserialize agent & effective_agent from conversation response
    let main_resp = client.fetch_main_conversation("p1").await.unwrap();
    assert_eq!(
        main_resp.conversation.agent,
        Some(AgentConf {
            tool: Some("claude".to_string()),
            model: Some("opus".to_string()),
            effort: Some("high".to_string()),
            ultracode: None,
            ..AgentConf::default()
        })
    );
    assert_eq!(
        main_resp.conversation.effective_agent,
        Some(ChatEffectiveAgent {
            tool: "claude".to_string(),
            model: Some("opus".to_string()),
            effort: Some("high".to_string()),
            ultracode: false,
        })
    );

    // 2. Update conversation agent via POST /api/chat/agent
    let agy_conf = AgentConf {
        tool: Some("agy".to_string()),
        model: Some("neon".to_string()),
        effort: Some("high".to_string()),
        ultracode: None,
        ..AgentConf::default()
    };
    let updated = client
        .set_chat_agent(Some("c-main-1"), Some("p1"), Some(&agy_conf))
        .await
        .unwrap();
    assert!(updated.ok);
    assert_eq!(updated.id, "c-main-1");
    assert_eq!(updated.conversation.agent, Some(agy_conf.clone()));
    assert_eq!(
        updated
            .conversation
            .effective_agent
            .as_ref()
            .map(ChatEffectiveAgent::summary_label)
            .as_deref(),
        Some("agy · neon · high")
    );

    // 3. Clear conversation agent override (agent: null -> falls back to global chat default)
    let cleared = client
        .set_chat_agent(Some("c-main-1"), Some("p1"), None)
        .await
        .unwrap();
    assert!(cleared.ok);
    assert_eq!(cleared.conversation.agent, None);
    assert_eq!(
        cleared
            .conversation
            .effective_agent
            .as_ref()
            .map(|e| e.tool.as_str()),
        Some("codex")
    );

    // 4. Create new conversation with explicit agent override
    let created = client
        .create_conversation_with_agent("p1", Some("repo-a"), Some(&agy_conf))
        .await
        .unwrap();
    assert!(created.ok);
    assert_eq!(created.id, "c-new-99");

    // 5. Send message with explicit agent override
    let sent = client
        .send_chat_message_with_agent("c-new-99", "hello", &[], Some(&agy_conf))
        .await
        .unwrap();
    assert!(sent.ok);
    assert_eq!(sent.turn, 42);

    // Verify wire payloads
    let reqs = seen_requests.lock().unwrap();
    let set_reqs: Vec<&Value> = reqs
        .iter()
        .filter(|(m, p, _)| m == "POST" && p == "/api/chat/agent")
        .map(|(_, _, b)| b)
        .collect();
    assert_eq!(set_reqs.len(), 2);
    assert_eq!(set_reqs[0]["id"], "c-main-1");
    assert_eq!(set_reqs[0]["project"], "p1");
    assert_eq!(set_reqs[0]["agent"]["tool"], "agy");
    assert_eq!(set_reqs[0]["agent"]["model"], "neon");
    assert_eq!(set_reqs[0]["agent"]["effort"], "high");
    assert!(set_reqs[1]["agent"].is_null());

    let new_req = reqs
        .iter()
        .find(|(m, p, _)| m == "POST" && p == "/api/chat/new")
        .map(|(_, _, b)| b)
        .expect("POST /api/chat/new");
    assert_eq!(new_req["project"], "p1");
    assert_eq!(new_req["repo"], "repo-a");
    assert_eq!(new_req["agent"]["tool"], "agy");
    assert_eq!(new_req["agent"]["model"], "neon");

    let send_req = reqs
        .iter()
        .find(|(m, p, _)| m == "POST" && p == "/api/chat/send")
        .map(|(_, _, b)| b)
        .expect("POST /api/chat/send");
    assert_eq!(send_req["id"], "c-new-99");
    assert_eq!(send_req["agent"]["tool"], "agy");
}

#[test]
fn global_chat_sse_parsing_and_live_turn_updates() {
    let mut parser = SseParser::new();
    let frames = parser.feed_str(concat!(
        "event: ready\n",
        "data: {\"conversation_id\":\"gc-1\",\"turn\":10,\"role\":\"assistant\",\"agent\":\"claude\",\"running\":true,\"since\":\"2026-12-20T00:00:00Z\",\"draft\":null,\"text\":\"초기 \",\"tools\":[],\"log\":\"\"}\n\n",
        "event: delta\n",
        "data: {\"turn\":10,\"text\":\"응답\"}\n\n",
        "event: tool\n",
        "data: {\"turn\":10,\"id\":\"t1\",\"name\":\"read\",\"status\":\"completed\",\"summary\":\"AGENTS.md\"}\n\n",
        "event: done\n",
        "data: {\"conversation_id\":\"gc-1\",\"turn\":10,\"status\":\"completed\",\"failed\":false,\"message\":{\"id\":10,\"conversation_id\":\"gc-1\",\"role\":\"assistant\",\"text\":\"초기 응답\",\"ts\":\"2026-12-20T00:00:00Z\",\"agent\":\"claude\",\"failed\":false,\"finished_at\":\"2026-12-20T00:00:05Z\"},\"draft\":{\"id\":\"demo\",\"name\":\"Demo\",\"source\":\"github\",\"repos\":[{\"github\":\"acme/demo\"}]}}\n\n",
    ));
    assert_eq!(frames.len(), 4);

    let mut live = ChatLiveTurn::default();
    let ev0 = parse_global_chat_event(&frames[0]).expect("ready");
    assert!(apply_global_stream_event_to_live_turn(&mut live, &ev0));
    assert_eq!(live.connection, ChatStreamConnection::Live);
    assert_eq!(live.text, "초기 ");

    let ev1 = parse_global_chat_event(&frames[1]).expect("delta");
    assert!(apply_global_stream_event_to_live_turn(&mut live, &ev1));
    assert_eq!(live.text, "초기 응답");

    let ev2 = parse_global_chat_event(&frames[2]).expect("tool");
    assert!(apply_global_stream_event_to_live_turn(&mut live, &ev2));
    assert_eq!(live.tools.len(), 1);
    assert_eq!(live.tools[0].status, ChatToolStatus::Completed);

    let ev3 = parse_global_chat_event(&frames[3]).expect("done");
    let GlobalChatStreamEvent::Done(done) = ev3 else {
        panic!("expected Done event");
    };
    assert!(done.has_draft);
    assert_eq!(
        done.draft.as_ref().and_then(|d| d.name.as_deref()),
        Some("Demo")
    );

    let mut thread = GlobalChatMessagesResponse {
        chat: GlobalChatConversation {
            id: "gc-1".to_string(),
            running: true,
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(apply_done_to_global_thread(&mut thread, &done));
    assert!(!thread.chat.running);
    assert_eq!(thread.messages.len(), 1);
    assert_eq!(
        thread.draft.as_ref().and_then(|d| d.id.as_deref()),
        Some("demo")
    );
}

#[test]
fn model_eval_enums_and_serde_roundtrip() {
    use std::collections::BTreeMap;
    use tp_core::{
        ModelEvalCandidate, ModelEvalDays, ModelEvalLiveResponse, ModelEvalRole,
        ModelEvalRunDetail, ModelEvalRunStatus, ModelEvalStartRequest, ModelEvalStopRequest,
        ModelEvalSuitesResponse, candidate_key,
    };

    assert_eq!(ModelEvalRole::Work.as_str(), "work");
    assert_eq!(ModelEvalRole::Review.as_str(), "review");
    assert_eq!(ModelEvalRole::parse("REVIEW"), Some(ModelEvalRole::Review));
    assert_eq!(ModelEvalRole::parse("invalid"), None);

    let days_num: ModelEvalDays = serde_json::from_str("30").expect("parse days 30");
    assert_eq!(days_num, ModelEvalDays::Days(30));
    assert_eq!(serde_json::to_string(&days_num).expect("ser 30"), "30");
    let days_all: ModelEvalDays = serde_json::from_str("\"all\"").expect("parse days all");
    assert_eq!(days_all, ModelEvalDays::All);
    assert_eq!(serde_json::to_string(&days_all).expect("ser all"), "\"all\"");
    assert!(serde_json::from_str::<ModelEvalDays>("0").is_err());
    assert!(serde_json::from_str::<ModelEvalDays>("\"bad\"").is_err());

    assert_eq!(
        serde_json::from_str::<ModelEvalRunStatus>("\"running\"").expect("running"),
        ModelEvalRunStatus::Running
    );
    assert_eq!(
        serde_json::from_str::<ModelEvalRunStatus>("\"done\"").expect("done"),
        ModelEvalRunStatus::Done
    );
    assert_eq!(
        serde_json::from_str::<ModelEvalRunStatus>("\"stopped\"").expect("stopped"),
        ModelEvalRunStatus::Stopped
    );
    assert_eq!(
        serde_json::from_str::<ModelEvalRunStatus>("\"failed\"").expect("failed"),
        ModelEvalRunStatus::Failed
    );
    assert_eq!(
        serde_json::from_str::<ModelEvalRunStatus>("\"future_status\"").expect("unknown"),
        ModelEvalRunStatus::Unknown
    );
    assert!(ModelEvalRunStatus::Running.is_running());
    assert!(!ModelEvalRunStatus::Running.is_terminal());
    assert!(ModelEvalRunStatus::Done.is_terminal());
    assert!(ModelEvalRunStatus::Stopped.is_terminal());
    assert!(ModelEvalRunStatus::Failed.is_terminal());
    assert!(!ModelEvalRunStatus::Unknown.is_terminal());

    assert_eq!(
        candidate_key("claude", "opus", "high", true),
        "claude:opus:high:ultracode"
    );
    assert_eq!(
        candidate_key("codex", "gpt-5.4", "", true),
        "codex:gpt-5.4:default"
    );

    let live_json = serde_json::json!({
        "role": "work",
        "days": 30,
        "window": { "start": "2026-11-22T00:00:00+00:00", "end": "2026-12-22T00:00:00+00:00" },
        "low_sample_threshold": 15,
        "formula": "weighted",
        "axes": [
            { "key": "quality", "label": "1회 통과", "weight": 0.3, "direction": "higher", "metric": "first_pass_rate", "method": "rate" }
        ],
        "models": [
            {
                "key": "claude/opus/high/0",
                "label": "claude opus/high",
                "tool": "claude",
                "model": "opus",
                "effort": "high",
                "ultracode": false,
                "n": 20,
                "low_sample": false,
                "score": 88.5,
                "radar": { "quality": 85.0, "speed": null },
                "first_pass_rate": 0.85,
                "avg_rework": 0.2,
                "intervention_rate": 0.05,
                "ci_pass_rate": 0.95,
                "findings_per_pr": 0.4,
                "new_tokens_mean": 12450.5,
                "duration_s_mean": 92.3,
                "counts": { "reviewed_tickets": 20, "ci_heads": 20 }
            }
        ]
    });
    let live: ModelEvalLiveResponse = serde_json::from_value(live_json).expect("live parse");
    assert_eq!(live.role, ModelEvalRole::Work);
    assert_eq!(live.models.len(), 1);
    assert_eq!(live.models[0].radar.get("quality"), Some(&Some(85.0)));
    assert_eq!(live.models[0].radar.get("speed"), Some(&None));
    assert_eq!(live.models[0].counts.reviewed_tickets, Some(20));
    assert_eq!(live.models[0].first_pass_rate, Some(0.85));

    let suites_json = serde_json::json!({
        "suites": [
            {
                "id": "review",
                "label": "리뷰",
                "description": "PR 리뷰 골든셋",
                "case_count": 8,
                "verdict_counts": { "approve": 4, "changes": 4 },
                "cases": [
                    { "id": "rev-1", "prompt": "prompts/review.md", "description": "desc", "expected_verdict": "changes" }
                ]
            }
        ],
        "total_cases": 8,
        "candidates": {
            "tools": ["codex", "claude", "agy"],
            "available": { "codex": true, "claude": true, "agy": false },
            "models": {
                "claude": [{ "id": "opus", "name": "Opus", "efforts": ["high"] }]
            },
            "efforts": { "claude": ["high"] },
            "agy_neon_reason": null
        }
    });
    let suites: ModelEvalSuitesResponse = serde_json::from_value(suites_json).expect("suites parse");
    assert_eq!(suites.total_cases, 8);
    assert_eq!(suites.suites[0].verdict_counts.get("changes"), Some(&4));
    assert_eq!(suites.candidates.models["claude"][0].id, "opus");

    let detail_json = serde_json::json!({
        "run": {
            "id": 7,
            "status": "done",
            "suites": ["review"],
            "candidates": [{ "key": "claude:opus:high", "tool": "claude", "model": "opus", "effort": "high", "ultracode": false }],
            "total_tasks": 1,
            "completed_tasks": 1,
            "started_at": "2026-12-22T00:00:00Z",
            "finished_at": "2026-12-22T00:01:00Z"
        },
        "summary": [{
            "key": "claude:opus:high",
            "tool": "claude",
            "model": "opus",
            "effort": "high",
            "ultracode": false,
            "completed_cases": 1,
            "passed_cases": 1,
            "error_cases": 0,
            "score": 95.0,
            "accuracy": 1.0,
            "recall": 1.0,
            "fp_rate": 0.0,
            "format_ok_rate": 1.0,
            "avg_tokens": 1200.0,
            "total_tokens": 1200,
            "avg_duration_s": 12.5,
            "radar": { "accuracy": 100.0, "recall": 100.0, "specificity": 100.0, "format": 100.0, "efficiency": 100.0 }
        }],
        "cases": [{
            "case_id": "rev-1",
            "suite": "review",
            "description": "missing guard",
            "expected_verdict": "changes",
            "results": {
                "claude:opus:high": {
                    "passed": true,
                    "verdict": "changes",
                    "failures": [],
                    "findings_count": 1,
                    "output_text": "ok",
                    "format_ok": true,
                    "new_tokens": 1200,
                    "duration_s": 12.5,
                    "created_at": "2026-12-22T00:00:30Z"
                }
            }
        }],
        "results": []
    });
    let detail: ModelEvalRunDetail = serde_json::from_value(detail_json).expect("detail parse");
    assert_eq!(detail.run.status, ModelEvalRunStatus::Done);
    assert_eq!(detail.run.progress_ratio(), 1.0);
    assert_eq!(detail.summary[0].score, Some(95.0));
    assert_eq!(
        detail.cases[0].results["claude:opus:high"].verdict.as_deref(),
        Some("changes")
    );
    let _empty_radar: BTreeMap<String, f64> = detail.summary[0].radar.clone();

    let start_req = ModelEvalStartRequest {
        suites: vec!["review".to_string()],
        candidates: vec![ModelEvalCandidate::new("claude", "opus", "high", true)],
    };
    let start_val = serde_json::to_value(&start_req).expect("ser start req");
    assert_eq!(start_val["suites"][0], "review");
    assert_eq!(start_val["candidates"][0]["key"], "claude:opus:high:ultracode");

    let stop_req = ModelEvalStopRequest { id: 7 };
    assert_eq!(
        serde_json::to_value(stop_req).expect("ser stop req"),
        serde_json::json!({ "id": 7 })
    );
}

#[test]
fn model_eval_filtering_sorting_and_chart_normalization() {
    use std::collections::{BTreeMap, HashSet};
    use tp_core::{
        BarInput, MODEL_EVAL_BENCH_RADAR_AXES, ModelEvalAxis, ModelEvalBenchModelScore,
        ModelEvalBenchSortKey, ModelEvalLiveEntry, ModelEvalLiveSortKey, ModelEvalSortDir,
        ScatterInput, bench_score_radar_polygon, best_metric_index, filter_and_sort_bench_scores,
        filter_and_sort_live_entries, format_eval_duration, format_eval_percent, format_eval_score,
        format_eval_tokens, live_entry_radar_polygon, normalize_bars, normalize_scatter_points,
        radar_axis_endpoints, toggle_selected_model_key,
    };

    let entries = vec![
        ModelEvalLiveEntry {
            key: "a".to_string(),
            label: "Model A".to_string(),
            n: 10,
            low_sample: true,
            score: Some(70.0),
            duration_s_mean: Some(50.0),
            radar: BTreeMap::from([
                ("quality".to_string(), Some(100.0)),
                ("speed".to_string(), None),
            ]),
            ..Default::default()
        },
        ModelEvalLiveEntry {
            key: "b".to_string(),
            label: "Model B".to_string(),
            n: 20,
            score: Some(90.0),
            duration_s_mean: Some(30.0),
            radar: BTreeMap::from([
                ("quality".to_string(), Some(50.0)),
                ("speed".to_string(), Some(100.0)),
            ]),
            ..Default::default()
        },
        ModelEvalLiveEntry {
            key: "c".to_string(),
            label: "Model C".to_string(),
            n: 5,
            score: None,
            duration_s_mean: None,
            ..Default::default()
        },
    ];

    let empty = HashSet::new();
    let by_score = filter_and_sort_live_entries(
        &entries,
        &empty,
        ModelEvalLiveSortKey::Score,
        ModelEvalSortDir::Desc,
    );
    assert_eq!(
        by_score.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
        vec!["b", "a", "c"]
    );

    let by_dur = filter_and_sort_live_entries(
        &entries,
        &empty,
        ModelEvalLiveSortKey::DurationSMean,
        ModelEvalSortDir::Asc,
    );
    assert_eq!(
        by_dur.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
        vec!["b", "a", "c"]
    );

    let mut selected = HashSet::new();
    assert!(toggle_selected_model_key(&mut selected, "a"));
    assert!(toggle_selected_model_key(&mut selected, "c"));
    let filtered = filter_and_sort_live_entries(
        &entries,
        &selected,
        ModelEvalLiveSortKey::Score,
        ModelEvalSortDir::Desc,
    );
    assert_eq!(
        filtered.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
        vec!["a", "c"]
    );
    assert!(!toggle_selected_model_key(&mut selected, "c"));
    assert!(!selected.contains("c"));

    let bench = vec![
        ModelEvalBenchModelScore {
            key: "x".to_string(),
            completed_cases: 8,
            score: Some(80.0),
            fp_rate: Some(0.25),
            radar: MODEL_EVAL_BENCH_RADAR_AXES
                .iter()
                .map(|(k, _)| ((*k).to_string(), 80.0))
                .collect(),
            ..Default::default()
        },
        ModelEvalBenchModelScore {
            key: "y".to_string(),
            completed_cases: 8,
            score: Some(92.0),
            fp_rate: Some(0.0),
            ..Default::default()
        },
    ];
    let sorted_bench = filter_and_sort_bench_scores(
        &bench,
        &empty,
        ModelEvalBenchSortKey::FpRate,
        ModelEvalBenchSortKey::FpRate.default_dir(),
    );
    assert_eq!(sorted_bench[0].key, "y");

    assert_eq!(best_metric_index(&[None, Some(10.0), Some(20.0)], true), Some(2));
    assert_eq!(best_metric_index(&[None, Some(10.0), Some(20.0)], false), Some(1));
    assert_eq!(best_metric_index(&[None, Some(f64::NAN)], true), None);

    // Radar coordinates
    let endpoints = radar_axis_endpoints(4);
    assert_eq!(endpoints.len(), 4);
    assert!(endpoints[0].x.abs() < 1e-9 && (endpoints[0].y + 1.0).abs() < 1e-9);
    let axes = vec![
        ModelEvalAxis {
            key: "quality".to_string(),
            ..Default::default()
        },
        ModelEvalAxis {
            key: "speed".to_string(),
            ..Default::default()
        },
    ];
    let poly = live_entry_radar_polygon(&entries[0], &axes);
    assert!(poly.points[0].is_some());
    assert!(poly.points[1].is_none());
    let bench_poly = bench_score_radar_polygon(&bench[0]);
    assert_eq!(bench_poly.points.len(), 5);
    assert!(bench_poly.points.iter().all(Option::is_some));

    // Scatter coordinates (including zero-span and NaN skipping)
    let scatter = normalize_scatter_points(&[
        ScatterInput {
            key: "a".to_string(),
            label: "A".to_string(),
            x: Some(10.0),
            y: Some(50.0),
            n: Some(10),
            low_sample: true,
        },
        ScatterInput {
            key: "b".to_string(),
            label: "B".to_string(),
            x: Some(30.0),
            y: Some(90.0),
            n: Some(20),
            low_sample: false,
        },
        ScatterInput {
            key: "skip".to_string(),
            label: "Skip".to_string(),
            x: Some(f64::NAN),
            y: Some(10.0),
            n: None,
            low_sample: false,
        },
    ]);
    assert_eq!(scatter.points.len(), 2);
    assert!((scatter.points[0].norm_x - 0.0).abs() < 1e-9);
    assert!((scatter.points[1].norm_x - 1.0).abs() < 1e-9);
    assert!((scatter.points[1].norm_y - 1.0).abs() < 1e-9);

    let single = normalize_scatter_points(&[ScatterInput {
        key: "only".to_string(),
        label: "Only".to_string(),
        x: Some(42.0),
        y: Some(77.0),
        n: Some(1),
        low_sample: true,
    }]);
    assert!((single.points[0].norm_x - 0.5).abs() < 1e-9);
    assert!((single.points[0].norm_y - 0.5).abs() < 1e-9);

    // Bar normalization
    let bars = normalize_bars(
        &[
            BarInput {
                key: "a".to_string(),
                label: "A".to_string(),
                value: Some(50.0),
                low_sample: false,
            },
            BarInput {
                key: "b".to_string(),
                label: "B".to_string(),
                value: Some(100.0),
                low_sample: false,
            },
            BarInput {
                key: "c".to_string(),
                label: "C".to_string(),
                value: None,
                low_sample: true,
            },
        ],
        Some(100.0),
        true,
    );
    assert!((bars[0].ratio - 0.5).abs() < 1e-9);
    assert!((bars[1].ratio - 1.0).abs() < 1e-9);
    assert!(bars[1].is_best);
    assert!(!bars[0].is_best);
    assert_eq!(bars[2].ratio, 0.0);

    // Formatting helpers
    assert_eq!(format_eval_percent(Some(0.856)), "85.6%");
    assert_eq!(format_eval_percent(Some(-0.0)), "0.0%");
    assert_eq!(format_eval_percent(None), "—");
    assert_eq!(format_eval_score(Some(88.54)), "88.5");
    assert_eq!(format_eval_score(Some(-0.0)), "0.0");
    assert_eq!(format_eval_tokens(Some(1_500_000.0)), "1.5M");
    assert_eq!(format_eval_tokens(Some(999_950.0)), "1.0M");
    assert_eq!(format_eval_tokens(Some(12_340.0)), "12.3k");
    assert_eq!(format_eval_tokens(Some(999.6)), "1.0k");
    assert_eq!(format_eval_tokens(Some(420.0)), "420");
    assert_eq!(format_eval_duration(Some(125.0)), "2m 05s");
    assert_eq!(format_eval_duration(Some(59.96)), "1m 00s");
    assert_eq!(format_eval_duration(Some(12.34)), "12.3s");
    assert_eq!(ModelEvalLiveSortKey::FindingsPerPr.default_dir(), ModelEvalSortDir::Asc);
    assert_eq!(ModelEvalLiveSortKey::FindingsPerReview.default_dir(), ModelEvalSortDir::Desc);
}

#[tokio::test]
async fn tp_client_model_eval_endpoints_send_expected_requests() {
    use tp_core::{
        ModelEvalCandidate, ModelEvalDays, ModelEvalRole, ModelEvalRunStatus,
        ModelEvalStartRequest,
    };

    let (base_url, recorded, handle) = spawn_mock_server(|req| {
        if req.method == "GET" && req.path.starts_with("/api/model-eval/live") {
            MockReply::json(
                200,
                serde_json::json!({
                    "role": "review",
                    "days": "all",
                    "window": { "start": null, "end": "2026-12-22T00:00:00Z" },
                    "low_sample_threshold": 15,
                    "formula": "f",
                    "axes": [],
                    "models": []
                }),
            )
        } else if req.method == "GET" && req.path == "/api/model-eval/suites" {
            MockReply::json(
                200,
                serde_json::json!({ "suites": [], "total_cases": 0, "candidates": {} }),
            )
        } else if req.method == "GET" && req.path == "/api/model-eval/runs" {
            MockReply::json(200, serde_json::json!({ "runs": [] }))
        } else if req.method == "GET" && req.path == "/api/model-eval/run?id=42" {
            MockReply::json(
                200,
                serde_json::json!({
                    "run": { "id": 42, "status": "done" },
                    "summary": [],
                    "cases": [],
                    "results": []
                }),
            )
        } else if req.method == "POST" && req.path == "/api/model-eval/run" {
            MockReply::json(
                200,
                serde_json::json!({ "ok": true, "run": { "id": 42, "status": "running" } }),
            )
        } else if req.method == "POST" && req.path == "/api/model-eval/stop" {
            MockReply::json(
                200,
                serde_json::json!({ "ok": true, "run": { "id": 42, "status": "stopped" } }),
            )
        } else {
            MockReply::json(404, serde_json::json!({ "error": "unexpected" }))
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, None)).expect("client");

    let live = client
        .get_model_eval_live(ModelEvalRole::Review, ModelEvalDays::All)
        .await
        .expect("live");
    assert_eq!(live.role, ModelEvalRole::Review);
    assert_eq!(live.days, ModelEvalDays::All);

    let suites = client.get_model_eval_suites().await.expect("suites");
    assert_eq!(suites.total_cases, 0);

    let runs = client.get_model_eval_runs().await.expect("runs");
    assert!(runs.runs.is_empty());

    let detail = client.get_model_eval_run(42).await.expect("run");
    assert_eq!(detail.run.status, ModelEvalRunStatus::Done);

    let started = client
        .start_model_eval_run(&ModelEvalStartRequest {
            suites: vec!["review".to_string()],
            candidates: vec![ModelEvalCandidate::new("claude", "opus", "high", false)],
        })
        .await
        .expect("start");
    assert!(started.ok);
    assert_eq!(started.run.status, ModelEvalRunStatus::Running);

    let stopped = client.stop_model_eval_run(42).await.expect("stop");
    assert!(stopped.ok);
    assert_eq!(stopped.run.status, ModelEvalRunStatus::Stopped);

    let reqs = recorded.lock().expect("lock");
    assert_eq!(reqs.len(), 6);
    assert_eq!(reqs[0].path, "/api/model-eval/live?role=review&days=all");
    assert_eq!(reqs[1].path, "/api/model-eval/suites");
    assert_eq!(reqs[2].path, "/api/model-eval/runs");
    assert_eq!(reqs[3].path, "/api/model-eval/run?id=42");
    let start_body: Value = serde_json::from_str(&reqs[4].body).expect("start body");
    assert_eq!(start_body["suites"][0], "review");
    let stop_body: Value = serde_json::from_str(&reqs[5].body).expect("stop body");
    assert_eq!(stop_body["id"], 42);

    handle.abort();
}

#[test]
fn stall_conf_defaults_and_normalization() {
    use tp_core::{
        DEFAULT_STALL_ENABLED, DEFAULT_STALL_IDLE_MIN, DEFAULT_STALL_REPEAT_COUNT,
        DEFAULT_STALL_TOOL_MIN, GlobalStallConf, normalize_stall_conf,
    };
    let default_global: GlobalConf = serde_json::from_str("{}").expect("empty global");
    assert_eq!(default_global.stall.enabled, DEFAULT_STALL_ENABLED);
    assert_eq!(default_global.stall.idle_min, DEFAULT_STALL_IDLE_MIN);
    assert_eq!(default_global.stall.tool_min, DEFAULT_STALL_TOOL_MIN);
    assert_eq!(default_global.stall.repeat_count, DEFAULT_STALL_REPEAT_COUNT);

    let null_stall: GlobalConf =
        serde_json::from_str(r#"{"stall": null}"#).expect("null stall");
    assert_eq!(null_stall.stall, GlobalStallConf::default());

    let partial_stall: GlobalConf =
        serde_json::from_str(r#"{"stall": {"enabled": false}}"#).expect("partial stall");
    assert!(!partial_stall.stall.enabled);
    assert_eq!(partial_stall.stall.idle_min, 10);
    assert_eq!(partial_stall.stall.tool_min, 8);
    assert_eq!(partial_stall.stall.repeat_count, 4);

    let zero_stall: GlobalConf = serde_json::from_str(
        r#"{"stall": {"enabled": true, "idle_min": 0, "tool_min": 0, "repeat_count": 0}}"#,
    )
    .expect("zero stall");
    assert!(zero_stall.stall.enabled);
    assert_eq!(zero_stall.stall.idle_min, 0);
    assert_eq!(zero_stall.stall.tool_min, 0);
    assert_eq!(zero_stall.stall.repeat_count, 0);

    let normalized = normalize_stall_conf(None);
    assert_eq!(normalized, GlobalStallConf::default());

    let roundtrip = serde_json::to_value(&zero_stall.stall).expect("serialize");
    assert_eq!(roundtrip["enabled"], true);
    assert_eq!(roundtrip["idle_min"], 0);
    assert_eq!(roundtrip["tool_min"], 0);
    assert_eq!(roundtrip["repeat_count"], 0);
}

#[test]
fn run_stall_deserializes_on_run() {
    use serde_json::json;
    use tp_core::Run;
    let run: Run = serde_json::from_value(json!({
        "id": 7,
        "ticket_gid": "t-7",
        "repo": "toothpaste",
        "state": "active",
        "stall": {
            "kind": "idle",
            "reason": "무활동",
            "detail": "12분 동안 새 출력 없음",
            "detected_at": "2026-12-29T09:00:00Z",
            "terminal": "term-7"
        }
    }))
    .expect("run with stall");
    let stall = run.stall.expect("stall present");
    assert_eq!(stall.kind, "idle");
    assert_eq!(stall.reason, "무활동");
    assert_eq!(stall.detail, "12분 동안 새 출력 없음");
    assert_eq!(stall.terminal.as_deref(), Some("term-7"));
}

#[test]
fn run_stream_event_parsing_and_reducer() {
    use serde_json::json;
    use tp_core::{
        RunStreamConnection, RunStreamEvent, RunStreamState, SseFrame, format_agent_label,
        format_elapsed_secs, format_relative_seconds, parse_run_stream_event,
    };
    let snap_frame = SseFrame {
        id: Some("1".into()),
        event: "snapshot".into(),
        data: json!({
            "run_id": 42,
            "running": true,
            "agent": "claude",
            "model": "opus",
            "started_at": 1000.0,
            "last_event_at": 1005.0,
            "total_tool_calls": 1,
            "text": "hello ",
            "tools": [
                {"id": "t1", "name": "bash", "status": "running", "summary": "cargo test"}
            ],
            "log": "warn: x\n"
        })
        .to_string(),
        retry: None,
    };

    let mut state = RunStreamState::new(42);
    assert_eq!(state.connection, RunStreamConnection::Connecting);
    state.apply_event(parse_run_stream_event(&snap_frame).expect("snapshot"));
    assert_eq!(state.connection, RunStreamConnection::Live);
    assert_eq!(state.agent, "claude");
    assert_eq!(state.model.as_deref(), Some("opus"));
    assert_eq!(state.total_tool_calls, 1);
    assert_eq!(state.running_tool().map(|t| t.name.as_str()), Some("bash"));

    // Event for another run_id must be ignored.
    let foreign = parse_run_stream_event(&SseFrame {
        id: Some("2".into()),
        event: "delta".into(),
        data: json!({"run_id": 999, "text": "IGNORE"}).to_string(),
        retry: None,
    })
    .expect("foreign delta");
    state.apply_event(foreign);
    assert_eq!(state.text, "hello ");

    // Status -> delta clears thinking phase.
    state.apply_event(
        parse_run_stream_event(&SseFrame {
            id: Some("3".into()),
            event: "status".into(),
            data: json!({"run_id": 42, "phase": "thinking", "detail": "분석 중"}).to_string(),
            retry: None,
        })
        .expect("status"),
    );
    assert_eq!(state.phase.as_deref(), Some("thinking"));

    state.apply_event(
        parse_run_stream_event(&SseFrame {
            id: Some("4".into()),
            event: "delta".into(),
            data: json!({"run_id": 42, "text": "world", "last_event_at": 1010.0}).to_string(),
            retry: None,
        })
        .expect("delta"),
    );
    assert_eq!(state.text, "hello world");
    assert_eq!(state.phase, None);
    assert_eq!(state.last_event_at, Some(1010.0));

    // Tool update keeps existing id and adds new tool.
    state.apply_event(
        parse_run_stream_event(&SseFrame {
            id: Some("5".into()),
            event: "tool".into(),
            data: json!({"run_id": 42, "id": "t1", "name": "bash", "status": "completed", "summary": "ok"}).to_string(),
            retry: None,
        })
        .expect("tool update"),
    );
    assert_eq!(state.tools.len(), 1);
    assert_eq!(state.tools[0].status, "completed");
    assert_eq!(state.total_tool_calls, 1);

    state.apply_event(
        parse_run_stream_event(&SseFrame {
            id: Some("6".into()),
            event: "tool".into(),
            data: json!({"run_id": 42, "id": "t2", "name": "read", "status": "failed", "summary": "missing"}).to_string(),
            retry: None,
        })
        .expect("tool add"),
    );
    assert_eq!(state.tools.len(), 2);
    assert_eq!(state.total_tool_calls, 2);

    // Log append and done.
    state.apply_event(
        parse_run_stream_event(&SseFrame {
            id: Some("7".into()),
            event: "log".into(),
            data: json!({"run_id": 42, "text": "err: y"}).to_string(),
            retry: None,
        })
        .expect("log"),
    );
    assert_eq!(state.log, "warn: x\nerr: y");

    state.apply_event(
        parse_run_stream_event(&SseFrame {
            id: Some("8".into()),
            event: "done".into(),
            data: json!({"run_id": 42, "state": "finished", "exit_code": 0}).to_string(),
            retry: None,
        })
        .expect("done"),
    );
    assert!(!state.running);
    assert_eq!(state.state.as_deref(), Some("finished"));
    assert_eq!(state.exit_code, Some(0));
    assert_eq!(state.connection, RunStreamConnection::Closed);

    // Unknown event is harmless.
    let unknown = parse_run_stream_event(&SseFrame {
        id: None,
        event: "ping".into(),
        data: "{}".into(),
        retry: None,
    })
    .expect("unknown");
    assert!(matches!(unknown, RunStreamEvent::Unknown { .. }));

    // Formatting helpers.
    assert_eq!(format_agent_label(Some("claude"), Some("opus")), "claude · opus");
    assert_eq!(format_agent_label(None, None), "에이전트");
    assert_eq!(format_elapsed_secs(Some(100.0), 165.0), "1분 5초");
    assert_eq!(format_relative_seconds(Some(100.0), 130.0), "30초 전");
    assert_eq!(format_relative_seconds(None, 130.0), "대기 중");
}

#[tokio::test]
async fn client_fetch_runs_activity_and_run_stream_validation() {
    use serde_json::json;
    use tp_core::RunStreamEvent;
    let (base_url, recorded, handle) = spawn_mock_server(|req| {
        if req.method == "GET" && req.path == "/api/runs/activity" {
            MockReply::json(
                200,
                json!({
                    "12": {
                        "running": true,
                        "agent": "claude",
                        "model": "sonnet",
                        "started_at": 100.0,
                        "last_event_at": 120.0,
                        "tool_count": 3,
                        "current_tool": {
                            "id": "t1",
                            "name": "bash",
                            "status": "running",
                            "summary": "cargo test"
                        },
                        "recent_tools": []
                    }
                }),
            )
        } else if req.method == "GET" && req.path == "/api/runs/activity?ticket=t-12" {
            MockReply::json(200, json!({}))
        } else if req.method == "GET" && req.path == "/api/runs/stream?run_id=12" {
            MockReply::sse(vec![
                b"id: 1\nevent: snapshot\ndata: {\"run_id\":12,\"running\":false,\"agent\":\"claude\",\"tools\":[]}\n\n",
                b"id: 2\nevent: done\ndata: {\"run_id\":12,\"state\":\"finished\",\"exit_code\":0}\n\n",
            ])
        } else {
            MockReply::json(404, json!({"error": "not found"}))
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, Some("tok".into()))).expect("client");
    let invalid = client.connect_run_stream(0).await;
    assert!(invalid.is_err());

    let map = client.fetch_runs_activity(None).await.expect("activity all");
    assert_eq!(map.get("12").map(|a| a.tool_count), Some(3));
    assert_eq!(
        map.get("12").and_then(|a| a.current_tool.as_ref()).map(|t| t.name.as_str()),
        Some("bash")
    );

    let by_ticket = client
        .fetch_runs_activity(Some("t-12"))
        .await
        .expect("activity ticket");
    assert!(by_ticket.is_empty());

    let mut stream = client.connect_run_stream(12).await.expect("stream");
    let ev1 = stream.next_event().await.expect("ev1").expect("ok");
    assert!(matches!(ev1, RunStreamEvent::Snapshot(_)));
    let ev2 = stream.next_event().await.expect("ev2").expect("ok");
    assert!(matches!(ev2, RunStreamEvent::Done(_)));

    let reqs = recorded.lock().expect("lock");
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0].path, "/api/runs/activity");
    assert_eq!(reqs[1].path, "/api/runs/activity?ticket=t-12");
    assert_eq!(reqs[2].path, "/api/runs/stream?run_id=12");

    handle.abort();
}

#[tokio::test]
async fn ticket_intervention_request_serialization_and_client_roundtrip() {
    use serde_json::json;
    use tp_core::{TicketResumeRequest, TicketSwitchAgentRequest};

    // 1. Pure request serialization checks
    let resume_no_text = serde_json::to_value(TicketResumeRequest::new("g1", None)).unwrap();
    assert_eq!(resume_no_text, json!({ "ticket": "g1" }));

    let resume_blank_text =
        serde_json::to_value(TicketResumeRequest::new("g1", Some("   "))).unwrap();
    assert_eq!(resume_blank_text, json!({ "ticket": "g1" }));

    let resume_with_text =
        serde_json::to_value(TicketResumeRequest::new("g1", Some("  계속 진행해 주세요  ")))
            .unwrap();
    assert_eq!(
        resume_with_text,
        json!({ "ticket": "g1", "text": "계속 진행해 주세요" })
    );

    let switch_minimal = serde_json::to_value(TicketSwitchAgentRequest::new(
        "g1",
        "codex",
        Some("  "),
        None,
        Some("  "),
    ))
    .unwrap();
    assert_eq!(
        switch_minimal,
        json!({ "ticket": "g1", "agent": { "tool": "codex" }, "note": "" })
    );

    let switch_full = serde_json::to_value(TicketSwitchAgentRequest::new(
        "g1",
        "claude",
        Some(" opus "),
        Some(" high "),
        Some(" PR 코멘트 먼저 확인 "),
    ))
    .unwrap();
    assert_eq!(
        switch_full,
        json!({
            "ticket": "g1",
            "agent": { "tool": "claude", "model": "opus", "effort": "high" },
            "note": "PR 코멘트 먼저 확인"
        })
    );

    // 2. HTTP roundtrip via TpClient
    let (base_url, recorded, handle) = spawn_mock_server(|req| {
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/tickets/pause") => MockReply::json(
                200,
                json!({ "ok": true, "run_id": 10, "stopped": true }),
            ),
            ("POST", "/api/tickets/resume") => MockReply::json(
                200,
                json!({ "ok": true, "run_id": 10 }),
            ),
            ("POST", "/api/tickets/steer") => {
                let body: serde_json::Value = serde_json::from_str(&req.body).unwrap_or_default();
                if body.get("text").and_then(|v| v.as_str()).unwrap_or("").trim().is_empty() {
                    MockReply::json(400, json!({ "error": "text가 필요해요" }))
                } else {
                    MockReply::json(
                        200,
                        json!({
                            "ok": true,
                            "run_id": 10,
                            "mode": "session_resume",
                            "terminal": "99999 /tmp/new.log"
                        }),
                    )
                }
            }
            ("POST", "/api/tickets/switch-agent") => MockReply::json(
                200,
                json!({
                    "ok": true,
                    "run_id": 10,
                    "agent": { "tool": "codex", "model": "gpt-5.4", "effort": "high", "manual": true },
                    "terminal": "88888 /tmp/codex.log"
                }),
            ),
            _ => MockReply::json(404, json!({ "error": "not found" })),
        }
    })
    .await;

    let client = TpClient::new(ApiClientConfig::new(base_url, Some("tok".into()))).expect("client");

    let pause = client.pause_ticket("g1").await.expect("pause");
    assert!(pause.ok);
    assert_eq!(pause.run_id, Some(10));
    assert!(pause.stopped);

    let resume = client
        .resume_ticket("g1", Some("테스트부터 확인"))
        .await
        .expect("resume");
    assert!(resume.ok);
    assert_eq!(resume.run_id, Some(10));

    let steer = client
        .steer_ticket("g1", "우선 린트를 통과시켜 주세요")
        .await
        .expect("steer");
    assert!(steer.ok);
    assert_eq!(steer.mode.as_deref(), Some("session_resume"));
    assert_eq!(steer.terminal.as_deref(), Some("99999 /tmp/new.log"));

    let steer_err = client.steer_ticket("g1", "   ").await.expect_err("blank steer");
    assert!(steer_err.to_string().contains("text가 필요해요"));

    let switch_req = TicketSwitchAgentRequest::new(
        "g1",
        "codex",
        Some("gpt-5.4"),
        Some("high"),
        Some("남은 작업 이어서 진행"),
    );
    let switched = client
        .switch_ticket_agent(&switch_req)
        .await
        .expect("switch agent");
    assert!(switched.ok);
    assert_eq!(switched.run_id, Some(10));
    assert_eq!(switched.terminal.as_deref(), Some("88888 /tmp/codex.log"));

    let reqs = recorded.lock().expect("lock");
    assert_eq!(reqs.len(), 5);
    assert_eq!(reqs[0].path, "/api/tickets/pause");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&reqs[0].body).unwrap(),
        json!({ "ticket": "g1" })
    );
    assert_eq!(reqs[1].path, "/api/tickets/resume");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&reqs[1].body).unwrap(),
        json!({ "ticket": "g1", "text": "테스트부터 확인" })
    );
    assert_eq!(reqs[2].path, "/api/tickets/steer");
    assert_eq!(reqs[4].path, "/api/tickets/switch-agent");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&reqs[4].body).unwrap(),
        json!({
            "ticket": "g1",
            "agent": { "tool": "codex", "model": "gpt-5.4", "effort": "high" },
            "note": "남은 작업 이어서 진행"
        })
    );

    handle.abort();
}

#[test]
fn ticket_intervention_capabilities_and_state_transitions() {
    use chrono::Utc;
    use tp_core::{
        DashboardState, Run, Ticket, TicketTableFilter, build_ticket_table_rows,
        compute_ticket_card_context, compute_ticket_intervention_capabilities, is_run_paused,
    };

    let active_run = Run {
        id: 5,
        ticket_gid: "g1".to_string(),
        state: Some("active".to_string()),
        block_reason: None,
        ..Default::default()
    };

    // 1. Active in_progress run: pause, steer, switch-agent enabled; not paused / not resumable
    let caps_active =
        compute_ticket_intervention_capabilities("in_progress", Some(&active_run), false, false);
    assert!(caps_active.can_intervene);
    assert!(caps_active.is_active_stage);
    assert!(!caps_active.is_paused);
    assert!(caps_active.can_pause);
    assert!(!caps_active.can_resume);
    assert!(caps_active.can_steer);
    assert!(caps_active.can_switch_agent);
    assert_eq!(caps_active.active_run_id, Some(5));

    // 2. Paused run: stage=blocked + block_reason=paused -> resume & switch-agent enabled; pause disabled
    let paused_run = Run {
        block_reason: Some("paused".to_string()),
        ws_comment: Some("일시정지됨".to_string()),
        ..active_run.clone()
    };
    assert!(is_run_paused("blocked", Some(&paused_run)));
    assert!(!is_run_paused("in_progress", Some(&paused_run)));

    let caps_paused_with_reply_form =
        compute_ticket_intervention_capabilities("blocked", Some(&paused_run), false, true);
    assert!(caps_paused_with_reply_form.can_intervene);
    assert!(caps_paused_with_reply_form.is_paused);
    assert!(!caps_paused_with_reply_form.can_pause);
    assert!(caps_paused_with_reply_form.can_resume);
    assert!(!caps_paused_with_reply_form.can_steer);
    assert!(caps_paused_with_reply_form.can_switch_agent);

    // 3. Paused run after resume queued (pending_reply=true): resume & steer disabled to avoid duplicates
    let caps_pending =
        compute_ticket_intervention_capabilities("blocked", Some(&paused_run), true, true);
    assert!(caps_pending.can_intervene);
    assert!(caps_pending.is_paused);
    assert!(!caps_pending.can_resume);
    assert!(!caps_pending.can_steer);
    assert!(caps_pending.can_switch_agent);

    // 4. Finished / abandoned runs cannot intervene or be treated as paused
    let finished_run = Run {
        state: Some("finished".to_string()),
        block_reason: Some("paused".to_string()),
        ..active_run.clone()
    };
    assert!(!is_run_paused("blocked", Some(&finished_run)));
    let caps_finished =
        compute_ticket_intervention_capabilities("blocked", Some(&finished_run), false, false);
    assert!(!caps_finished.is_paused);
    assert!(!caps_finished.can_intervene);
    assert!(!caps_finished.can_pause);
    assert!(!caps_finished.can_resume);
    assert!(!caps_finished.can_steer);
    assert!(!caps_finished.can_switch_agent);

    // 5. Board card context and Tickets table rows mirror pause/resume state
    let ticket_active = Ticket {
        gid: "g1".to_string(),
        key: "TP-1".to_string(),
        name: "Running".to_string(),
        stage: "in_progress".to_string(),
        assigned: 1,
        ..Default::default()
    };
    let ticket_paused = Ticket {
        gid: "g2".to_string(),
        key: "TP-2".to_string(),
        name: "Paused".to_string(),
        stage: "blocked".to_string(),
        assigned: 1,
        ..Default::default()
    };
    let ticket_paused_pending = Ticket {
        gid: "g3".to_string(),
        key: "TP-3".to_string(),
        name: "Paused with pending resume".to_string(),
        stage: "blocked".to_string(),
        reply: Some("이어서 진행".to_string()),
        assigned: 1,
        ..Default::default()
    };
    let dash = DashboardState {
        tickets: vec![
            ticket_active.clone(),
            ticket_paused.clone(),
            ticket_paused_pending.clone(),
        ],
        runs: vec![
            active_run,
            Run {
                id: 6,
                ticket_gid: "g2".to_string(),
                state: Some("active".to_string()),
                block_reason: Some("paused".to_string()),
                ..Default::default()
            },
            Run {
                id: 7,
                ticket_gid: "g3".to_string(),
                state: Some("active".to_string()),
                block_reason: Some("paused".to_string()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let ctx_active = compute_ticket_card_context(&dash, &ticket_active);
    assert!(ctx_active.is_active_run);
    assert!(ctx_active.can_pause);
    assert!(!ctx_active.is_paused);
    assert!(!ctx_active.can_resume);

    let ctx_paused = compute_ticket_card_context(&dash, &ticket_paused);
    assert!(!ctx_paused.is_active_run);
    assert!(!ctx_paused.can_pause);
    assert!(ctx_paused.is_paused);
    assert!(ctx_paused.can_resume);

    let ctx_paused_pending = compute_ticket_card_context(&dash, &ticket_paused_pending);
    assert!(ctx_paused_pending.is_paused);
    assert!(!ctx_paused_pending.can_resume);

    let rows = build_ticket_table_rows(&dash, None, &TicketTableFilter::default(), Utc::now());
    let row_g1 = rows.iter().find(|r| r.ticket.gid == "g1").unwrap();
    let row_g2 = rows.iter().find(|r| r.ticket.gid == "g2").unwrap();
    let row_g3 = rows.iter().find(|r| r.ticket.gid == "g3").unwrap();
    assert!(row_g1.is_active_run && row_g1.can_pause && !row_g1.is_paused && !row_g1.can_resume);
    assert!(!row_g2.is_active_run && !row_g2.can_pause && row_g2.is_paused && row_g2.can_resume);
    assert!(!row_g3.is_active_run && row_g3.is_paused && !row_g3.can_resume);
}
