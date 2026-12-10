#!/usr/bin/env python3
"""Isolated local dashboard server for Playwright E2E smoke tests.

Boots the real ticket_pilot HTTP server over a temporary SQLite database, a
real local git repository, and a fake `claude` CLI emitting stream-json events.
"""
from __future__ import annotations

import atexit
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import textwrap
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

# Ensure host-mode loopback access regardless of container env vars.
for _var in ("TP_MODE", "TP_ADMINS", "TP_ORG", "TP_LOG_DIR", "TP_PORT", "TP_HOST"):
    os.environ.pop(_var, None)

TMP = Path(tempfile.mkdtemp(prefix="tp-e2e-")).resolve()


def _cleanup(*_args: object) -> None:
    shutil.rmtree(TMP, ignore_errors=True)


atexit.register(_cleanup)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
signal.signal(signal.SIGINT, lambda *_: sys.exit(0))

DB_PATH = TMP / "tp.db"
SECRETS_PATH = TMP / "secrets" / "secrets.json"
BIN_DIR = TMP / "bin"
REPO_DIR = TMP / "repos" / "demo-app"
WORKTREE_DIR = TMP / "worktrees" / "demo-app" / "demo-2"
DATA_DIR = TMP / "data"
LOGS_DIR = TMP / "logs"
UPLOADS_DIR = TMP / "chat-uploads"
GH_DIR = TMP / "gh"
BACKUPS_DIR = TMP / "backups"

BIN_DIR.mkdir(parents=True, exist_ok=True)
REPO_DIR.mkdir(parents=True, exist_ok=True)
WORKTREE_DIR.mkdir(parents=True, exist_ok=True)
SECRETS_PATH.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
SECRETS_PATH.parent.chmod(0o700)
SECRETS_PATH.write_text(
    json.dumps({"ticket-pilot-github": {"github": "e2e-local-token"}}),
    encoding="utf-8",
)
SECRETS_PATH.chmod(0o600)

FAKE_CLAUDE = textwrap.dedent(
    """\
    #!/usr/bin/env python3
    import json
    import sys
    import time

    if "--version" in sys.argv[1:]:
        print("claude 0.0.0-e2e")
        raise SystemExit(0)

    _prompt = sys.stdin.read()
    events = [
        {"type": "stream_event", "event": {"type": "message_start", "message": {"role": "assistant"}}},
        {
            "type": "stream_event",
            "event": {
                "type": "content_block_start",
                "index": 0,
                "content_block": {
                    "type": "tool_use",
                    "id": "e2e-tool-1",
                    "name": "Read",
                    "input": {"file_path": "README.md"},
                },
            },
        },
        {"type": "stream_event", "event": {"type": "content_block_stop", "index": 0}},
        {
            "type": "user",
            "message": {
                "content": [
                    {"type": "tool_result", "tool_use_id": "e2e-tool-1", "is_error": False}
                ]
            },
        },
        {
            "type": "stream_event",
            "event": {"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}},
        },
        {
            "type": "stream_event",
            "event": {
                "type": "content_block_delta",
                "index": 1,
                "delta": {"type": "text_delta", "text": "E2E 스트림 응답 시작: "},
            },
        },
        {
            "type": "stream_event",
            "event": {
                "type": "content_block_delta",
                "index": 1,
                "delta": {"type": "text_delta", "text": "실시간 SSE 전송이 정상 동작합니다."},
            },
        },
        {"type": "stream_event", "event": {"type": "content_block_stop", "index": 1}},
        {
            "type": "result",
            "subtype": "success",
            "is_error": False,
            "result": "E2E 스트림 응답 시작: 실시간 SSE 전송이 정상 동작합니다.",
        },
    ]
    time.sleep(0.8)
    for idx, ev in enumerate(events):
        print(json.dumps(ev, ensure_ascii=False), flush=True)
        if idx in (3, 5):
            time.sleep(0.4)
    """
)

claude_bin = BIN_DIR / "claude"
claude_bin.write_text(FAKE_CLAUDE, encoding="utf-8")
claude_bin.chmod(0o755)

os.environ.update({
    "NVM_DIR": str(TMP / "no-nvm"),
    "TP_HOST": "127.0.0.1",
    "TP_DB": str(DB_PATH),
    "TP_SECRETS_FILE": str(SECRETS_PATH),
    "GIT_AUTHOR_NAME": "E2E User",
    "GIT_AUTHOR_EMAIL": "e2e@example.com",
    "GIT_COMMITTER_NAME": "E2E User",
    "GIT_COMMITTER_EMAIL": "e2e@example.com",
})

# Initialize a real local git repo so project.path_ok is True.
subprocess.run(["git", "init", "-q", "-b", "main", str(REPO_DIR)], check=True)
subprocess.run(["git", "-C", str(REPO_DIR), "config", "user.name", "E2E User"], check=True)
subprocess.run(["git", "-C", str(REPO_DIR), "config", "user.email", "e2e@example.com"], check=True)
(REPO_DIR / "README.md").write_text("# Demo App\n", encoding="utf-8")
subprocess.run(["git", "-C", str(REPO_DIR), "add", "README.md"], check=True)
subprocess.run(["git", "-C", str(REPO_DIR), "commit", "-q", "-m", "Initial commit"], check=True)

from ticket_pilot import chat, config, runner, runtime, secrets, server, staging  # noqa: E402
from ticket_pilot.integrations import github  # noqa: E402
from ticket_pilot.storage import config_io, connection, db as storage_db  # noqa: E402

# runtime.py prepends /usr/local/bin to PATH at import time, so prepend BIN_DIR afterwards.
os.environ["PATH"] = f"{BIN_DIR}{os.pathsep}{os.environ.get('PATH', '')}"

runtime.DB_PATH = DB_PATH
runtime.DATA = DATA_DIR
runner.LOGS = LOGS_DIR
chat.UPLOADS = UPLOADS_DIR
github.GH_CONFIG_DIR = GH_DIR
secrets.KEYCHAIN = False
secrets.SECRETS_FILE = SECRETS_PATH
config.backup_dir = lambda: BACKUPS_DIR
config_io.config_cache_clear()


def seed() -> None:
    config.update(
        "global",
        {
            "agent": "claude",
            "owner_name": "E2E Owner",
            "worktree_root": str(TMP / "worktrees"),
            "clone_root": str(TMP / "clones"),
        },
        actor="cli",
    )
    config.update(
        "repo.demo-app",
        {
            "path": str(REPO_DIR),
            "github": "example/demo-app",
            "description": "E2E demo repository",
            "auto_setup": False,
            "deploy": {
                "train": True,
                "modes": ["staging", "direct", "promote", "all"],
                "staging": {"branch": "staging"},
                "prod": {"branch": "main", "workflow": "deploy.yml"},
            },
        },
        actor="cli",
        create=True,
    )
    config.update(
        "project.demo",
        {
            "name": "Demo Project",
            "source": "github",
            "repos": [{"repo": "demo-app", "role": "app", "default": True}],
        },
        actor="cli",
        create=True,
    )

    con = storage_db.db()
    ts = "2026-12-01T00:00:00Z"
    head_sha = "a" * 40
    staged_head_sha = "b" * 40
    merge_sha = "c" * 40

    tickets = [
        ("gh:example/demo-app#1", "DEMO-1", "Approve board item"),
        ("gh:example/demo-app#2", "DEMO-2", "Drop board item"),
        ("gh:example/demo-app#3", "DEMO-3", "Deploy staged item"),
    ]
    for gid, key, name in tickets:
        num = gid.rsplit("#", 1)[-1]
        con.execute(
            """INSERT INTO tickets(
                   gid, key, name, url, project_gid, project_name, notes, tags,
                   has_tag, deps_json, open_deps, completed, assigned,
                   first_seen, last_seen, repo_override, in_milestone, skip
               ) VALUES(?,?,?,?,?,?,?,?,1,'[]',0,0,1,?,?,?,0,0)""",
            (
                gid,
                key,
                name,
                f"https://github.com/example/demo-app/issues/{num}",
                None,
                "Demo Project",
                f"E2E fixture {key}",
                '["tp"]',
                ts,
                ts,
                "demo-app",
            ),
        )

    # DEMO-1: reviewed PR ready for staging approval on Board.
    r1 = con.execute(
        """INSERT INTO runs(ticket_gid, repo, worktree_id, worktree_name, worktree_path, branch,
                            ws_status, state, origin, created_at, updated_at)
           VALUES(?,?,?,?,?,?, 'in-review', 'active', 'dispatch', ?, ?)""",
        (
            "gh:example/demo-app#1",
            "demo-app",
            str(TMP / "worktrees" / "demo-app" / "demo-1"),
            "demo-1",
            str(TMP / "worktrees" / "demo-app" / "demo-1"),
            "tp/demo-1",
            ts,
            ts,
        ),
    ).lastrowid
    pr1_url = "https://github.com/example/demo-app/pull/11"
    con.execute(
        """INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft,
                           head_sha, created_at, updated_at, base, mergeable)
           VALUES(?,?,?,?,?,11,?, 'OPEN', 0, ?, ?, ?, 'staging', 'MERGEABLE')""",
        (pr1_url, r1, "gh:example/demo-app#1", "demo-app", "example/demo-app", "[DEMO-1] Approve board item", head_sha, ts, ts),
    )
    con.execute(
        """INSERT INTO reviews(pr_url, ticket_gid, head_sha, verdict, summary, body, posted, created_at, manual)
           VALUES(?,?,?, 'approve', 'Looks good', 'LGTM', 1, ?, 0)""",
        (pr1_url, "gh:example/demo-app#1", head_sha, ts),
    )

    # DEMO-2: in-progress run droppable from Board.
    con.execute(
        """INSERT INTO runs(ticket_gid, repo, worktree_id, worktree_name, worktree_path, branch,
                            ws_status, state, origin, created_at, updated_at)
           VALUES(?,?,?,?,?,?, 'in-progress', 'active', 'dispatch', ?, ?)""",
        (
            "gh:example/demo-app#2",
            "demo-app",
            str(WORKTREE_DIR),
            "demo-2",
            str(WORKTREE_DIR),
            "tp/demo-2",
            ts,
            ts,
        ),
    )

    # DEMO-3: merged to staging, ready to request prod deploy (promote) on Release view.
    r3 = con.execute(
        """INSERT INTO runs(ticket_gid, repo, worktree_id, worktree_name, worktree_path, branch,
                            ws_status, state, origin, created_at, updated_at)
           VALUES(?,?,?,?,?,?, 'in-review', 'finished', 'dispatch', ?, ?)""",
        (
            "gh:example/demo-app#3",
            "demo-app",
            str(TMP / "worktrees" / "demo-app" / "demo-3"),
            "demo-3",
            str(TMP / "worktrees" / "demo-app" / "demo-3"),
            "tp/demo-3",
            ts,
            ts,
        ),
    ).lastrowid
    pr3_url = "https://github.com/example/demo-app/pull/12"
    con.execute(
        """INSERT INTO prs(url, run_id, ticket_gid, repo, github, number, title, state, is_draft,
                           head_sha, created_at, updated_at, base, merged_at, merge_sha)
           VALUES(?,?,?,?,?,12,?, 'MERGED', 0, ?, ?, ?, 'staging', ?, ?)""",
        (
            pr3_url,
            r3,
            "gh:example/demo-app#3",
            "demo-app",
            "example/demo-app",
            "[DEMO-3] Deploy staged item",
            staged_head_sha,
            ts,
            ts,
            ts,
            merge_sha,
        ),
    )

    staging.restage(con)

    # Seed a conversation with HTML/SVG/oversized/plain attachments for artifact preview E2E tests.
    artifact_conv_id = "c1111111111111111"
    artifact_dir = UPLOADS_DIR / artifact_conv_id
    artifact_dir.mkdir(parents=True, exist_ok=True)
    html_bytes = textwrap.dedent(
        """\
        <!DOCTYPE html>
        <html lang="ko">
        <head><meta charset="utf-8"><title>인포그래픽</title></head>
        <body>
          <h1>인포그래픽 리포트</h1>
          <p id="script-status">대기 중</p>
          <p id="isolation-status">확인 중</p>
          <script>
            document.getElementById("script-status").textContent = "스크립트 실행 완료";
            var cookieBlocked = false;
            var storageBlocked = false;
            try { void document.cookie; } catch (e) { cookieBlocked = true; }
            try { void window.localStorage; } catch (e) { storageBlocked = true; }
            document.getElementById("isolation-status").textContent =
              cookieBlocked && storageBlocked ? "격리 확인" : "격리 실패";
          </script>
        </body>
        </html>
        """
    ).encode("utf-8")
    svg_bytes = (
        '<svg xmlns="http://www.w3.org/2000/svg" width="240" height="80" viewBox="0 0 240 80">'
        '<rect width="240" height="80" fill="#eef2ff" />'
        '<text x="20" y="45" font-size="16" fill="#1e293b">SVG 다이어그램</text>'
        "</svg>"
    ).encode("utf-8")
    huge_bytes = b"<html><body>huge placeholder</body></html>"
    notes_bytes = b"plain text attachment\n"

    (artifact_dir / "a1-index.html").write_bytes(html_bytes)
    (artifact_dir / "a2-diagram.svg").write_bytes(svg_bytes)
    (artifact_dir / "a3-huge.html").write_bytes(huge_bytes)
    (artifact_dir / "a4-notes.txt").write_bytes(notes_bytes)

    con.execute(
        """INSERT INTO chat_conversations(id, project_id, repo, title, tool, created_at, updated_at)
           VALUES(?, 'demo', 'demo-app', 'HTML 아티팩트 미리보기', 'claude', ?, ?)""",
        (artifact_conv_id, ts, ts),
    )
    con.execute(
        "INSERT INTO chat_messages(conversation_id, role, text, ts) VALUES(?, 'user', ?, ?)",
        (artifact_conv_id, "인포그래픽 만들어 줘", ts),
    )
    attachments_meta = [
        {"name": "index.html", "file": "a1-index.html", "size": len(html_bytes), "type": "text/html"},
        {"name": "diagram.svg", "file": "a2-diagram.svg", "size": len(svg_bytes), "type": "image/svg+xml"},
        {"name": "huge.html", "file": "a3-huge.html", "size": 6 * 1024 * 1024, "type": "text/html"},
        {"name": "notes.txt", "file": "a4-notes.txt", "size": len(notes_bytes), "type": "text/plain"},
    ]
    con.execute(
        """INSERT INTO chat_messages(conversation_id, role, text, ts, failed, finished_at, attachments)
           VALUES(?, 'assistant', ?, ?, 0, ?, ?)""",
        (artifact_conv_id, "요청하신 인포그래픽입니다.", ts, ts, json.dumps(attachments_meta, ensure_ascii=False)),
    )

    con.commit()
    connection.close_db(con)


def main() -> None:
    seed()
    port = int(os.environ.get("TP_E2E_PORT", "14321"))
    server.serve(port=port, block=True, watch_wake=False)


if __name__ == "__main__":
    main()
