# AGENTS.md

ticket-pilot (`bin/tp`, `web/`): ticket -> worktree + headless agent -> PR -> AI review -> deploy. See `README.md`.

## 판단이 필요한 규칙

- **User flow**: 태그·단계·승인·배포·화면의 동작 설명·카피 변경은 `docs/guide.md`도 함께 갱신합니다(`tp guide` / 대시보드 도움말).
- **Host & automation boundaries**: 호스트 체크아웃은 `main`에 두고 티켓 작업은 worktree에서 수행합니다. 릴리즈(`release.py`, `deploy.py`), 마일스톤 머지(`milestone.py`), worktree 정리(`cleanup.py`)는 호스트 코드에서만 실행합니다.
- **Asana**: 요청이 없는 한 새 쓰기 경로를 추가하지 마세요.

## 규칙 ↔ 강제 장치

| 규칙 | 강제 장치 |
|---|---|
| `STAGE_ORDER`·CLI·웹/데스크톱 네비게이션·채팅 기본 설정 ↔ `docs/guide.md` 동기화 | `tests/test_repo_invariants.py` (`test_guide_sync_with_stages_cli_and_navigation`, `check_desktop_nav_guide_sync`, `check_chat_defaults_guide_sync`) |
| `prompts/automation_*.md` 금지 명령 차단(머지·push·배포·worktree 삭제) | `tests/test_repo_invariants.py` (`check_worktree_remove_prompt`) |
| Python stdlib 전용 런타임 & 신규 파일 pyright strict | `tests/test_repo_invariants.py` (`check_stdlib_imports`, `check_pyright_config`) |
| Python dead code(미사용 심볼) & 레거시 Orca 코드 금지 | `tests/test_repo_invariants.py` (`check_dead_python_symbols`, `check_no_legacy_orca`) |
| Asana 쓰기 경계·토큰 비노출 / worktree 삭제 allowlist | `tests/test_repo_invariants.py` (`check_asana_*`, `check_worktree_remove_py`) |
| 테스트 위생(고정 포트·`WITHOUT ROWID`·미해결 `tempfile`·긴 `sleep`) | `tests/test_repo_invariants.py` (`test_test_hygiene_invariants`) |
| 아키텍처 계층 단방향 import·순환 의존성(SCC>1)·lazy/동적 import 차단 | `tests/test_repo_invariants.py` (`check_architecture_layer_boundaries`, `check_import_graph_acyclic_and_no_lazy_imports`) |
| 마일스톤 반려 귀속에서 `blamed_commits` 증거 존재 시 `prior_fixes` 경로 폴백 차단(`_match_prior_fix_run`) | `ticket_pilot/milestone_attribution.py`, `tests/test_repo_invariants.py` (`check_milestone_attribution_blame_guard`), `tests/test_model_eval_live.py` |
| `staging-ci` & `test` 워크플로 게이트·OSS·Docker/mode·`tp-desktop` 테스트 검증 | `.github/workflows/staging-ci.yml`, `test.yml`, `check_ci_workflows` |
| `tp-desktop` 화면 전환·로더 통합(`DirectNavRoute` 전용 `set_route`, private `apply_route`의 exhaustive `plan_route_entry`/`run_route_entry_load`, `ModelEval` 폴링 재개·`needs_active_run_detail_refresh`, 인박스 조기 반환·직접 `self.route =` 금지, 프로필 전환 `activate_profile_session`) | `desktop/crates/tp-desktop/src/shell.rs`, `model_eval_view.rs`, `tests/test_repo_invariants.py` (`check_desktop_shell_navigation_invariants`) |
| 비동기 요청 시퀀스 캡슐화(`RequestSeq`/`RequestSlot`/`RequestToken`, `InFlightFetchSlot`) — raw `*_seq: u64`·수동 `wrapping_add`·직접 `fetchSeq` 조작 금지 | `desktop/crates/tp-core/src/request_slot.rs`, `web/src/app/multiInbox.ts`, `tests/test_repo_invariants.py` (`check_desktop_request_seq_invariants`, `check_web_multi_inbox_fetch_slot_invariant`) |
| `tp-desktop` `InputState`/`TextareaState` 동기화·입력 보존(`PendingInputSync`, `sync_pending_inputs`, `switch_active_session_to` 전 필드 리셋, `RoutineBuilderCreateDone` 기준선만 저장, `submit_chat_composer` `/btw`·전송 완료 후 초기화, `save_chat_memory` `can_save()`, `apply_created_repo_to_modal`, `garden_input_values`, `apply_repo_agent_tool_change`, `set_notion_draft`) — raw `pending_*_sync`/`syncing_*input*`/`pending_clear_*_input` `bool` 및 직접 `project_draft.notion =` 금지 | `desktop/crates/tp-desktop/src/ui.rs`, `shell.rs`, `monitoring_view.rs`, `onboard_modal.rs`, `project_settings_view.rs`, `chat_view.rs`, `tests/test_repo_invariants.py` (`check_desktop_input_sync_invariants`) |
| `tp-desktop` 가로 스크롤(`HorizontalScrollRow`) 및 테이블/차트 카드 `min_w`(`table_min_width`, `card_min_width_px`) — 직접 `.overflow_x_scrollbar()` 및 `ui.rs` 외 raw `.overflow_x_scroll()` 금지 | `desktop/crates/tp-desktop/src/ui.rs`, `model_eval_view.rs`, `tests/test_repo_invariants.py` (`check_desktop_horizontal_scroll_and_layout_invariants`) |
| `tp-desktop` `RenderImage`·`*CacheKey`에 `is_dark`/`is_light`/`dark_mode` bool 대신 `TpPaletteFingerprint`(`palette.fingerprint()`) 사용 | `desktop/crates/tp-desktop/src/theme.rs` (`TpPaletteFingerprint`), `office_view.rs` (`OfficeCanvasCacheKey`), `tests/test_repo_invariants.py` (`check_desktop_render_cache_key_invariants`) |
| Backend(`domain.py`, `http_api/routes.py`) ↔ Desktop(`tp-core`, `tp-desktop`) 열거형·`TpClient` 경로/파라미터·빈 문자열 가드·실서버 계약 | `desktop/crates/tp-core/src/types.rs` (`define_domain_enum!`), `desktop/crates/tp-core/tests/backend_contract_tests.rs`, `tests/test_api_contract.py` (`DesktopDomainAndRouteContractTest`), `tests/test_repo_invariants.py` (`check_desktop_api_and_enum_invariants`) |
| Web `BoardActions` 단일 정의(전 콜백 필수)·`TicketCard` 호출부 `actions: BoardActions` 단일 객체 전달(개별 콜백 중복 선언·수동 나열 금지) | `web/src/components/TicketCard.tsx`, `web/tsconfig.json`, `tests/test_repo_invariants.py` (`check_web_board_actions_invariant`) |
| Web 타입·린트·미사용 코드·hermetic 빌드 | `web/tsconfig.json`, `web/biome.json`, `web/knip.json`, `npm run check` |

- **Offline sync test**:
  `TP_DB=/tmp/x.db bin/tp config set global.asana_workspace_gid '"1"'`
  `TP_DB=/tmp/x.db TP_ASANA_FIXTURE=<json> bin/tp sync`
- **Checks**:
  `scripts/preflight.sh` (푸시 전 변경 영역별 초고속 프리플라이트: `oss-check` + 해당 시 `ruff`/`pyright`/`web check`/`cargo clippy`)
  `ruff check .`
  `pyright`
  `python3 scripts/run_unit_tests.py --changed` (빠른 증분 테스트)
  `python3 scripts/run_unit_tests.py` (전체 테스트)
  `cd web && npm ci && npm run build && npm run check`
  `cd desktop && cargo test --workspace`
  `scripts/oss-check.sh`
