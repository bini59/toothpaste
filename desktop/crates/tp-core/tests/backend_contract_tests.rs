// The Python ticket_pilot backend relies on POSIX-only APIs (fcntl, termios,
// os.O_DIRECTORY, os.O_NOFOLLOW, dir_fd, os.fchmod), so run this live
// cross-check only on Unix targets (macOS/Linux).
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tp_core::{
    ApiClientConfig, LanMeOutcome, ModelEvalCandidate, ModelEvalDays, ModelEvalRole,
    ModelEvalRunStatus, ModelEvalStartRequest, PrState, ReviewVerdict, RunState, ServerMetaProbe,
    Stage, StagingDiffVerdict, TpClient,
};

struct PyServerGuard {
    child: Child,
    port: u16,
    check_run_id: i64,
}

impl PyServerGuard {
    fn start(mode: &str) -> Self {
        let repo_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");

        let python_bin = ["python3", "python", "py"]
            .into_iter()
            .find(|bin| {
                Command::new(bin)
                    .args([
                        "-c",
                        "import sys; raise SystemExit(0 if sys.version_info >= (3, 11) else 1)",
                    ])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
            })
            .expect("Python >= 3.11 must be installed to run backend contract tests");

        let script = r##"
import json
import os
import sys
import tempfile
import threading
from http.server import ThreadingHTTPServer
from pathlib import Path
from unittest import mock

mode = sys.argv[1]
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp).resolve()
    (root / "AGENTS.md").write_text("# Demo instructions\n", encoding="utf-8")

    from ticket_pilot import checks, config, config_schema, model_eval, runtime, server
    from ticket_pilot.http_api import connections, operations
    from ticket_pilot.storage import config_io, connection, db as storage_db

    checks_dir = root / "checks"
    checks_dir.mkdir(parents=True, exist_ok=True)
    log_file = checks_dir / "lint.log"
    log_file.write_text("CONTRACT_CHECK_LOG_OK", encoding="utf-8")

    env_patch = {"TP_MODE": mode}
    if mode == "docker":
        env_patch["TP_ADMINS"] = "admin"
    else:
        env_patch["ASANA_PAT"] = "fake-contract-token"

    con = None
    try:
        with (
            mock.patch.dict(os.environ, env_patch),
            mock.patch.object(runtime, "DB_PATH", root / "tp.db"),
            mock.patch.object(connection, "_main_connections", {}),
            mock.patch.object(server, "ROOT", root),
            mock.patch.object(operations, "ROOT", root),
            mock.patch.object(checks, "LOG_DIR", checks_dir),
            mock.patch.object(config, "backup_dir", return_value=root / "backups"),
            mock.patch.object(
                connections,
                "_asana_me",
                return_value={"connected": True, "name": "Contract User", "workspaces": []},
            ),
            mock.patch.object(
                config_schema,
                "agent_models_state",
                return_value={
                    "agent_models": {
                        "codex": [{"id": "gpt-5.4", "name": "GPT-5.4", "efforts": ["low", "high"]}],
                        "claude": [{"id": "opus", "name": "Opus", "efforts": ["high"]}],
                        "agy": [],
                    },
                    "agy_neon_reason": None,
                },
            ),
            mock.patch.object(
                model_eval,
                "_spawn_worker",
                return_value=os.getpid(),
            ),
        ):
            config_io.config_cache_clear()
            con = storage_db.db()
            config.update_many(
                [
                    {
                        "scope": "global",
                        "value": {
                            "owner_name": "Contract Owner",
                            "asana_enabled": True,
                            "asana_workspace_gid": "",
                        },
                    },
                    {
                        "scope": "repo.demo-app",
                        "value": {
                            "path": str(root),
                            "github": "example/demo-app",
                            "checks": [{"name": "lint", "cmd": "true"}],
                        },
                    },
                    {
                        "scope": "project.demo",
                        "value": {
                            "name": "Demo",
                            "source": "github",
                            "repos": [{"repo": "demo-app", "role": "app", "default": True}],
                        },
                    },
                ],
                actor="cli",
            )
            storage_db.load_map(con)
            head_a = "a" * 40
            head_b = "b" * 40
            con.execute(
                "INSERT INTO tickets(gid, key, name, url, project_gid, project_name, has_tag, assigned, stage, repo_override) "
                "VALUES('gh:example/demo-app#1', 'DEMO-1', 'Contract ticket', 'https://github.com/example/demo-app/issues/1', "
                "'gh:demo', 'Demo', 1, 1, 'reviewed', 'demo-app')"
            )
            run1 = con.execute(
                "INSERT INTO runs(ticket_gid, repo, worktree_name, worktree_path, branch, ws_status, state, origin, created_at, updated_at) "
                "VALUES('gh:example/demo-app#1', 'demo-app', 'wt-1', ?, 'tp/demo-1', 'in-review', 'active', 'dispatch', "
                "'2026-12-09T01:00:00Z', '2026-12-09T01:05:00Z')",
                (str(root),),
            ).lastrowid
            pr1 = "https://github.com/example/demo-app/pull/1"
            con.execute(
                "INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft, head_sha, "
                "created_at, updated_at, base, mergeable) "
                "VALUES(?, ?, 'gh:example/demo-app#1', 'demo-app', 'example/demo-app', 1, 'PR 1', 'OPEN', 0, ?, "
                "'2026-12-09T01:02:00Z', '2026-12-09T01:04:00Z', 'staging', 'MERGEABLE')",
                (pr1, run1, head_a),
            )
            for verdict, sha in (("approve", head_a), ("changes", head_a), ("blocked", head_b)):
                con.execute(
                    "INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, created_at) "
                    "VALUES(?, 'gh:example/demo-app#1', ?, ?, ?, 'Body', '2026-12-09T01:06:00Z')",
                    (pr1, sha, verdict, f"Summary {verdict}"),
                )
            con.execute(
                "INSERT INTO config_check_runs(repo, ref, sha, status, results, started_at, finished_at) "
                "VALUES('demo-app', 'origin/main', ?, 'pass', ?, '2026-12-09T00:30:00Z', '2026-12-09T00:30:05Z')",
                (head_a, json.dumps([{"name": "lint", "cmd": "true", "status": "pass", "exit_code": 0, "duration_s": 1.0, "log": str(log_file)}])),
            )
            con.commit()
            check_run_id = con.execute("SELECT id FROM config_check_runs LIMIT 1").fetchone()[0]

            with ThreadingHTTPServer(("127.0.0.1", 0), server.H) as srv:
                thread = threading.Thread(target=srv.serve_forever, args=(0.01,), daemon=True)
                thread.start()
                sys.stdout.write(json.dumps({"port": srv.server_port, "check_run_id": check_run_id}) + "\n")
                sys.stdout.flush()
                try:
                    sys.stdin.readline()
                finally:
                    srv.shutdown()
                    thread.join(timeout=2)
    finally:
        if con is not None:
            connection.close_db(con)
        for cached_con in list(connection._main_connections.values()):
            connection.close_db(cached_con)
"##;

        let mut guard = Self {
            child: Command::new(python_bin)
                .args(["-c", script, mode])
                .current_dir(&repo_root)
                .env("PYTHONPATH", &repo_root)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("spawn python test server"),
            port: 0,
            check_run_id: 0,
        };

        let stdout = guard.child.stdout.take().expect("capture stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let _ = tx.send(line);
        });
        let ready_line = rx
            .recv_timeout(Duration::from_secs(15))
            .expect("python backend server did not report readiness in time");
        let ready: serde_json::Value =
            serde_json::from_str(ready_line.trim()).expect("parse server ready JSON");
        guard.port = ready["port"].as_u64().expect("server port") as u16;
        guard.check_run_id = ready["check_run_id"].as_i64().expect("check_run_id");
        guard
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for PyServerGuard {
    fn drop(&mut self) {
        if let Some(mut stdin) = self.child.stdin.take() {
            let _ = stdin.write_all(b"\n");
            let _ = stdin.flush();
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[tokio::test]
async fn tp_client_matches_real_python_http_handlers() {
    let srv = PyServerGuard::start("host");
    let client = TpClient::new(ApiClientConfig::new(srv.base_url(), None)).expect("build client");

    // 1. /api/meta
    match client.fetch_meta().await.expect("fetch_meta") {
        ServerMetaProbe::Ok(meta) => assert!(meta.api_version >= 1),
        ServerMetaProbe::Legacy => panic!("real server must expose /api/meta"),
    }

    // 2. /api/state domain enum parity
    let state = client.fetch_state().await.expect("fetch_state");
    assert!(!state.tickets.is_empty());
    for t in &state.tickets {
        assert!(
            Stage::parse(&t.stage).is_some(),
            "ticket {} has unknown stage {:?}",
            t.gid,
            t.stage
        );
    }
    for r in &state.runs {
        if let Some(st) = r.state.as_deref() {
            assert!(RunState::parse(st).is_some(), "unknown run state {st:?}");
        }
    }
    for p in &state.prs {
        assert!(
            PrState::parse(&p.state).is_some(),
            "unknown PR state {:?}",
            p.state
        );
        if let Some(v) = p.head_verdict.as_deref() {
            assert!(
                ReviewVerdict::parse(v).is_some(),
                "unknown PR head_verdict {v:?}"
            );
        }
    }
    for d in &state.staging_diffs {
        assert!(
            StagingDiffVerdict::parse(&d.verdict).is_some(),
            "unknown staging diff verdict {:?}",
            d.verdict
        );
    }

    // 3. /api/reviews verdicts parse cleanly with ReviewVerdict
    let reviews = client.fetch_reviews().await.expect("fetch_reviews");
    assert_eq!(reviews.reviews.len(), 3);
    for rev in &reviews.reviews {
        assert!(
            ReviewVerdict::parse(&rev.verdict).is_some(),
            "unknown review verdict {:?}",
            rev.verdict
        );
    }

    // 4. Finding 80: /api/asana/status empty string workspace is NOT treated as ready
    let asana = client
        .fetch_asana_status()
        .await
        .expect("fetch_asana_status");
    assert!(asana.connected);
    assert_eq!(asana.workspace.as_deref(), Some(""));
    assert_eq!(asana.active_workspace(), None);
    assert!(!asana.is_ready());

    // 5. Finding 79: /api/config/check-log uses `run` and `name`
    let log = client
        .fetch_repo_check_log(srv.check_run_id, Some("lint"))
        .await
        .expect("fetch_repo_check_log");
    assert_eq!(log, "CONTRACT_CHECK_LOG_OK");

    // 6. Finding 79: /api/config/agent-instruction-file GET/POST include `file`
    let files = client
        .fetch_agent_instruction_files(Some("demo-app"))
        .await
        .expect("fetch_agent_instruction_files");
    assert!(files.iter().any(|f| f == "AGENTS.md"), "files={files:?}");

    let doc = client
        .fetch_agent_instruction_file(Some("demo-app"), "AGENTS.md")
        .await
        .expect("fetch_agent_instruction_file");
    assert_eq!(doc.content, "# Demo instructions\n");

    let saved = client
        .save_agent_instruction_file(
            Some("demo-app"),
            "AGENTS.md",
            "# Updated instructions\n",
            doc.revision.as_deref().expect("doc revision"),
        )
        .await
        .expect("save_agent_instruction_file");
    assert_eq!(saved.content, "# Updated instructions\n");
    assert_ne!(saved.revision, doc.revision);

    // 7. Additional core endpoints deserialize cleanly from real handlers
    let projects = client.fetch_projects().await.expect("fetch_projects");
    assert!(!projects.projects.is_empty());
    let _ = client.fetch_events().await.expect("fetch_events");
    let _ = client
        .fetch_config_state()
        .await
        .expect("fetch_config_state");
    let _ = client
        .fetch_gardener_overview(None, None, None)
        .await
        .expect("fetch_gardener_overview");
    let _ = client
        .fetch_routines(None, None)
        .await
        .expect("fetch_routines");
    let _ = client
        .fetch_ticket_history("demo", "gh:example/demo-app#1")
        .await
        .expect("fetch_ticket_history");
    let _ = client
        .fetch_metrics(Some("week"), None, Some(14))
        .await
        .expect("fetch_metrics");

    // 8. Global chat (/api/global-chat/*) CRUD + SSE stream contract
    let initial_gc = client
        .fetch_global_chat_conversations()
        .await
        .expect("fetch_global_chat_conversations");
    assert!(initial_gc.conversations.is_empty());

    let created_gc = client
        .create_global_chat(Some("Contract Global Chat"))
        .await
        .expect("create_global_chat");
    assert!(created_gc.ok);
    assert_eq!(created_gc.id, created_gc.chat.id);
    assert_eq!(created_gc.chat.title, "Contract Global Chat");
    assert!(created_gc.chat.is_main);

    let main_gc = client
        .fetch_global_chat_main()
        .await
        .expect("fetch_global_chat_main");
    assert_eq!(main_gc.chat.id, created_gc.id);
    assert!(main_gc.chat.is_main);

    let reset_gc = client
        .reset_global_chat(&created_gc.id, Some("새 주제 계약 테스트"))
        .await
        .expect("reset_global_chat");
    assert!(reset_gc.ok);
    assert_eq!(reset_gc.id, created_gc.id);

    let list_gc = client
        .fetch_global_chat_conversations()
        .await
        .expect("fetch_global_chat_conversations after create");
    assert_eq!(list_gc.conversations.len(), 1);
    assert_eq!(list_gc.conversations[0].id, created_gc.id);
    assert!(list_gc.conversations[0].is_main);

    let thread_gc = client
        .fetch_global_chat_messages(&created_gc.id)
        .await
        .expect("fetch_global_chat_messages");
    assert_eq!(thread_gc.chat.id, created_gc.id);
    assert_eq!(thread_gc.messages.len(), 1);
    assert_eq!(thread_gc.messages[0].role, "reset");

    let missing_ft = client
        .issue_global_chat_file_token(&created_gc.id, "missing.png")
        .await;
    assert!(
        matches!(missing_ft, Err(tp_core::CoreError::Api { status: 404, .. })),
        "expected 404 for missing global chat file token, got: {missing_ft:?}"
    );

    let renamed_gc = client
        .rename_global_chat(&created_gc.id, "Renamed Contract Chat")
        .await
        .expect("rename_global_chat");
    assert!(renamed_gc.ok);
    assert_eq!(renamed_gc.chat.title, "Renamed Contract Chat");

    let stopped_gc = client
        .stop_global_chat(&created_gc.id)
        .await
        .expect("stop_global_chat");
    assert!(stopped_gc.ok);

    let mut gc_stream = client
        .connect_global_chat_stream(&created_gc.id, None)
        .await
        .expect("connect_global_chat_stream");
    let ready_ev = gc_stream
        .next_event()
        .await
        .expect("stream ready")
        .expect("parse ready");
    assert!(matches!(
        ready_ev,
        tp_core::GlobalChatStreamEvent::Ready(ref r) if r.conversation_id == created_gc.id
    ));
    let done_ev = gc_stream
        .next_event()
        .await
        .expect("stream done")
        .expect("parse done");
    assert!(matches!(
        done_ev,
        tp_core::GlobalChatStreamEvent::Done(ref d) if d.conversation_id == created_gc.id && d.has_draft
    ));

    let deleted_gc = client
        .delete_global_chat(&created_gc.id)
        .await
        .expect("delete_global_chat");
    assert!(deleted_gc.ok);
    assert_eq!(deleted_gc.id, created_gc.id);

    // 9. /api/onboard/create-repo validation contract (without calling gh)
    let bad_create = client
        .create_onboard_repo(&tp_core::OnboardCreateRepoRequest {
            name: "-invalid".to_string(),
            owner: None,
            description: None,
            private: true,
            init_readme: false,
        })
        .await;
    assert!(matches!(bad_create, Err(tp_core::CoreError::Api { status: 400, .. })));

    // 10. /api/model-eval/* live scorecard & golden-set benchmark contract
    let live_work = client
        .get_model_eval_live(ModelEvalRole::Work, ModelEvalDays::Days(30))
        .await
        .expect("get_model_eval_live work");
    assert_eq!(live_work.role, ModelEvalRole::Work);
    assert_eq!(live_work.days, ModelEvalDays::Days(30));
    assert_eq!(live_work.axes.len(), 5);

    let live_review = client
        .get_model_eval_live(ModelEvalRole::Review, ModelEvalDays::All)
        .await
        .expect("get_model_eval_live review all");
    assert_eq!(live_review.role, ModelEvalRole::Review);
    assert_eq!(live_review.days, ModelEvalDays::All);
    assert_eq!(live_review.axes.len(), 5);

    let suites = client
        .get_model_eval_suites()
        .await
        .expect("get_model_eval_suites");
    assert!(!suites.suites.is_empty());
    assert!(suites.total_cases > 0);
    assert!(suites.candidates.tools.contains(&"claude".to_string()));

    let initial_runs = client
        .get_model_eval_runs()
        .await
        .expect("get_model_eval_runs");
    assert!(initial_runs.runs.is_empty());

    let bad_start = client
        .start_model_eval_run(&ModelEvalStartRequest {
            suites: vec!["nonexistent".to_string()],
            candidates: vec![],
        })
        .await;
    assert!(matches!(bad_start, Err(tp_core::CoreError::Api { status: 400, .. })));

    let first_suite_id = suites.suites[0].id.clone();
    let started = client
        .start_model_eval_run(&ModelEvalStartRequest {
            suites: vec![first_suite_id],
            candidates: vec![ModelEvalCandidate::new("claude", "opus", "high", false)],
        })
        .await
        .expect("start_model_eval_run");
    assert!(started.ok);
    assert_eq!(started.run.status, ModelEvalRunStatus::Running);
    let eval_run_id = started.run.id;

    let runs_after = client
        .get_model_eval_runs()
        .await
        .expect("get_model_eval_runs after start");
    assert!(runs_after.runs.iter().any(|r| r.id == eval_run_id));

    let detail = client
        .get_model_eval_run(eval_run_id)
        .await
        .expect("get_model_eval_run");
    assert_eq!(detail.run.id, eval_run_id);
    assert_eq!(detail.run.status, ModelEvalRunStatus::Running);
    assert_eq!(detail.summary.len(), 1);
    assert_eq!(detail.summary[0].radar.len(), 5);

    let missing_run = client.get_model_eval_run(999_999).await;
    assert!(matches!(missing_run, Err(tp_core::CoreError::Api { status: 404, .. })));

    let stopped = client
        .stop_model_eval_run(eval_run_id)
        .await
        .expect("stop_model_eval_run");
    assert!(stopped.ok);
    assert_eq!(stopped.run.status, ModelEvalRunStatus::Stopped);

    // 11. /api/tickets/{pause,resume,steer,switch-agent} contract validation
    let bad_pause = client.pause_ticket("").await;
    assert!(matches!(bad_pause, Err(tp_core::CoreError::Api { status: 400, .. })));

    let wrong_stage_pause = client.pause_ticket("gh:example/demo-app#1").await;
    assert!(matches!(
        wrong_stage_pause,
        Err(tp_core::CoreError::Api { status: 409, .. })
    ));

    let bad_resume = client.resume_ticket("", None).await;
    assert!(matches!(bad_resume, Err(tp_core::CoreError::Api { status: 400, .. })));

    let wrong_stage_resume = client.resume_ticket("gh:example/demo-app#1", None).await;
    assert!(matches!(
        wrong_stage_resume,
        Err(tp_core::CoreError::Api { status: 409, .. })
    ));

    let bad_steer = client.steer_ticket("gh:example/demo-app#1", "   ").await;
    assert!(matches!(bad_steer, Err(tp_core::CoreError::Api { status: 400, .. })));

    let bad_switch = client
        .switch_ticket_agent(&tp_core::TicketSwitchAgentRequest::new(
            "gh:example/demo-app#1",
            "unknown-tool",
            None,
            None,
            None,
        ))
        .await;
    assert!(matches!(bad_switch, Err(tp_core::CoreError::Api { status: 400, .. })));
}

#[tokio::test]
async fn tp_client_lan_me_handles_docker_200_null_login_contract() {
    let srv = PyServerGuard::start("docker");
    let client = TpClient::new(ApiClientConfig::new(srv.base_url(), None)).expect("build client");
    // PR #370 contract: /api/lan/me returns HTTP 200 {local: false, login: null} when unauthenticated.
    let outcome = client.lan_me().await.expect("lan_me");
    assert_eq!(outcome, LanMeOutcome::Unauthenticated);
}

#[test]
fn gardener_overview_contract_handles_float_observed_days_and_nullables() {
    let payload = serde_json::json!({
        "global_enabled": true,
        "repos": [{
            "repo": "example/demo-app",
            "eligible": true,
            "open_gardener_tickets": [{
                "gid": "gh:example/demo-app#1",
                "key": null,
                "name": null,
                "url": null,
                "stage": "in-progress"
            }],
            "open_gardener_prs": [{
                "url": "https://github.com/example/demo-app/pull/10",
                "number": null,
                "title": null,
                "ticket_gid": null
            }]
        }],
        "recurrence": {
            "window_days": 30,
            "tickets": [
                {
                    "proposal_id": null,
                    "repo": "example/demo-app",
                    "title": "Auto-ticketed check",
                    "category": "dead-code",
                    "observed_after_days": 3.2,
                    "window_days": 30,
                    "status": "observing"
                },
                {
                    "proposal_id": 12,
                    "repo": "example/demo-app",
                    "title": "Approved proposal",
                    "category": "boundary",
                    "observed_after_days": 30.0,
                    "window_days": 30,
                    "status": "no_recurrence"
                }
            ]
        }
    });
    let overview: tp_core::GardenerOverviewResponse =
        serde_json::from_value(payload).expect("GardenerOverviewResponse contract");
    let rec = overview.recurrence.expect("recurrence");
    assert_eq!(rec.tickets[0].proposal_id, None);
    assert_eq!(rec.tickets[0].observed_after_days, 3.2);
    assert_eq!(rec.tickets[1].proposal_id, Some(12));
    assert_eq!(rec.tickets[1].observed_after_days, 30.0);
    assert_eq!(overview.repos[0].open_gardener_tickets[0].key, "");
    assert_eq!(overview.repos[0].open_gardener_tickets[0].name, "");
    assert_eq!(overview.repos[0].open_gardener_prs[0].number, 0);

    let ref_payload = serde_json::json!({
        "key": "DEMO-1",
        "gid": "gh:example/demo-app#1",
        "url": null,
        "source": "github"
    });
    let ticket_ref: tp_core::GardenerTicketRef =
        serde_json::from_value(ref_payload).expect("GardenerTicketRef contract");
    assert_eq!(ticket_ref.url, "");
}
