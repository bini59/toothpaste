use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tp_core::{
    ApiClientConfig, ApproveRequest, ChatReadAllItem, ChatReadAllRequest, ChatSendFile,
    ChatStreamEvent, CompatibilityStatus, CoreError, DashboardStreamEvent, DeployRequest,
    DeviceLoginPollResult, EvaluateCapabilitiesOptions, FileConfigBackend, FileTokenStore,
    InboxFilter, InboxPriorityFilter, LanMeOutcome, MemoryConfigBackend, MemoryTokenStore,
    MultiInboxHub, MultiInboxProfileInput, NotificationPriority, ProfileColor,
    ProfileConnectionStatus, ProfileStore, ReplyRequest, ServerMeta, ServerMetaProbe,
    ServerProfile, SseParser, TokenStore, TpClient, UpsertProfileInput, compare_versions,
    evaluate_server_capabilities, is_loopback_url, merge_multi_profile_inbox,
    normalize_profile_url, parse_semver, resolve_notification_priority, summarize_profile_inbox,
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

    let _ = std::fs::remove_dir_all(&dir);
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
