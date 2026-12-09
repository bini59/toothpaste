"""Manual /no-prose audit ticket creation for gardener."""
from __future__ import annotations

import os
import sqlite3

from .. import ticket_write
from ..storage import config_io
from ..storage.records import event
from .common import (
    PROSE_AUDIT_TITLE_PREFIX,
    GardenerConflict,
    GardenerNotFound,
    _create_ticket_args,
    _open_gardener_work,
    _write,
    repo_config,
)


def _prose_audit_body(repo: str, project_id: str) -> str:
    return (
        f"수동 `/no-prose` 산문 감사 요청 대상 레포: `{repo}` (프로젝트 `{project_id}`)\n\n"
        "## 목적\n"
        "이 저장소의 `AGENTS.md`, `CLAUDE.md`, 문서 및 코드 주석에 있는 산문 규칙을 점검하고,\n"
        "코드·타입·린트·테스트로 강제 가능한 항목을 구조적 장치로 승격한 뒤 중복 산문을 정리합니다.\n\n"
        "## 실행 절차 (`/correct` + `/no-comments`)\n"
        "1. **강제 단계 승격**: 구조(아키텍처) → 타입 → 린트/정적 검사 → 테스트 → 문서 순으로 가장 높은 강제 단계를 선택해 구현합니다.\n"
        "   - 더 높은 단계로 강제할 수 없는 규칙만 문서에 남기고, 그 이유를 PR 본문에 적습니다.\n"
        "2. **과거 실수 증명**: 새로 추가한 체크가 실제 과거 실수 커밋/diff(또는 재현 케이스)에서 실패함을 증명하고 로그를 PR 본문에 첨부합니다.\n"
        "3. **`repos.<name>.checks` 등록 제안**: 새 로컬 검사 명령이 있으면 이름·명령·`dir`을 PR 본문에 명시합니다(머지 후 사람 승인).\n"
        "4. **산문·주석 정리**:\n"
        "   - 이미 코드/타입/린트/테스트가 막아 주는 중복 설명 문장을 `AGENTS.md` 및 문서에서 제거합니다.\n"
        "   - `no-comments` 기준으로 '무엇'을 반복하는 자명한 주석을 제거하고 '왜'만 남깁니다.\n"
        "   - `AGENTS.md`의 규칙↔강제 장치 표를 최신 상태로 갱신합니다(예외는 사유·만료일·승인자 표기).\n"
        "5. **검증**: 기존 테스트/빌드 및 새로 추가한 검사를 모두 실행해 통과를 확인합니다.\n"
    )


def trigger_prose_audit(
    con: sqlite3.Connection,
    repo: str,
    *,
    actor: str = "cli",
    force: bool = False,
) -> dict:
    """Manually issue a one-off `/no-prose` audit ticket for `repo`."""
    if os.environ.get("TP_AGENT"):
        raise GardenerConflict("수동 /no-prose 감사는 에이전트나 자동화에서 실행할 수 없어요. 대시보드나 터미널에서 직접 실행하세요")
    doc = config_io.effective_config(config_io.read_config(con))
    repos_map = (doc.get("project_map") or {}).get("repos") or {}
    if repo not in repos_map:
        raise GardenerNotFound(f"설정에 없는 레포예요: {repo}")

    cfg = repo_config(repos_map[repo])
    if not cfg["prose_audit"] and not force:
        raise GardenerConflict(
            f"{repo}: prose_audit 설정이 꺼져 있어요. repo.{repo}.garden.prose_audit를 켜거나 --force로 실행하세요"
        )

    open_prose, open_prose_prs = _open_gardener_work(con, doc, repo, title_prefix=PROSE_AUDIT_TITLE_PREFIX)
    if (open_prose or open_prose_prs) and not force:
        existing_ref = (
            open_prose[0].get("key") or open_prose[0].get("gid")
            if open_prose
            else f"PR #{open_prose_prs[0]['number']}"
        )
        raise GardenerConflict(f"{repo}: 이미 열려 있는 /no-prose 감사 작업이 있어요 ({existing_ref})")

    project, ns = _create_ticket_args(
        doc,
        repo,
        f"{PROSE_AUDIT_TITLE_PREFIX}[{repo}] AGENTS.md 및 문서 산문 감사 (/no-prose)",
        _prose_audit_body(repo, "{project_id}"),
    )
    ns.body = _prose_audit_body(repo, project["id"])
    created = ticket_write.run(ns)
    with _write(con):
        event(con, "gardener", f"{repo}: /no-prose 감사 티켓 발행 ({created['key']}) · {actor}")
    return {
        "ok": True,
        "repo": repo,
        "project_id": project["id"],
        "ticket": created,
    }
