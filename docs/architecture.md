# 코드 지도

기능을 수정할 때 화면에서 HTTP API, 처리 모듈, 테스트 순서로 찾아볼 수 있다. 설치와 운영 흐름은 [README](../README.md)와 [사용 설명서](guide.md)에 있다.

## 진입점

- **CLI** — [bin/tp](../bin/tp)와 `python3 -m ticket_pilot.cli`는 [cli.py](../ticket_pilot/cli.py)의 `main()`으로 들어간다. 여기서 argparse 명령을 등록하고 인자를 넘기며, `tp precheck-*`의 결과를 종료 코드와 출력으로 변환한다.
- **대시보드 서버** — `tp serve`와 Docker의 `tp run`은 [server.py](../ticket_pilot/server.py)의 `serve()`를 호출한다. `tp run`은 [tick.py](../ticket_pilot/tick.py)의 `run_loop()`로 매분 tick 프로세스를 시작한다. 서버는 세션·Origin 검사, 요청 파싱, 공통 오류 응답과 요청 actor 정리를 처리하고 빌드된 React 앱을 `web/dist`에서 제공한다.
- **대시보드 HTTP API** — [routes.py](../ticket_pilot/http_api/routes.py)에서 메서드별 URL, 쿼리 매칭, 공개·관리자 경로를 확인할 수 있다. 경로 표가 [채팅·첨부](../ticket_pilot/http_api/chat.py), [프로젝트·설정·Notion](../ticket_pilot/http_api/settings.py), [로그인·계정 연결](../ticket_pilot/http_api/connections.py), [티켓·리뷰·배포](../ticket_pilot/http_api/tickets.py), [운영·모니터링](../ticket_pilot/http_api/operations.py)의 핸들러를 지정한다. [test_http_api.py](../tests/test_http_api.py)는 임시 서버에 요청해 기능별 GET·POST, 다운로드, 정적 파일과 actor 정리를 검증한다. 로그인·권한은 [test_lan.py](../tests/test_lan.py), [test_docker.py](../tests/test_docker.py), OAuth 콜백은 [test_notion.py](../tests/test_notion.py)에서도 검증한다.
- **대시보드 화면** — [index.html](../web/index.html)에서 [main.tsx](../web/src/main.tsx)로 진입해 로그인과 Notion 콜백을 처리한다. [App.tsx](../web/src/App.tsx)는 [탐색 훅](../web/src/app/useNavigation.ts)이 해석한 탭과 하위 경로로 화면을 렌더링하고 [공통 데이터 훅](../web/src/app/useDashboardData.ts)의 응답을 각 화면에 전달한다. [api.ts](../web/src/api.ts)와 [types.ts](../web/src/types.ts)가 API 호출과 응답 타입을 공유한다.
- **공용 저장소** — [core.py](../ticket_pilot/core.py)의 `db()`는 `TP_DB` 경로와 설정 이관에 필요한 함수를 [storage/connection.py](../ticket_pilot/storage/connection.py)에 전달한다. 연결은 프로세스의 메인 스레드에서 재사용한다. 요청 스레드는 호출마다 연결을 열고 사용 후 닫는다. fork된 자식은 `db()`로 새 연결을 연다.
- **SQLite 초기화** — [storage/schema.py](../ticket_pilot/storage/schema.py)의 기본 테이블을 만든 뒤 [storage/migrations.py](../ticket_pilot/storage/migrations.py)가 이벤트의 `actor` 열을 준비하고, 프로젝트 키를 이관한 다음, 누락된 열을 추가하고 기존 행의 값을 채운다. 열 추가와 값 보정은 함께 커밋하거나 롤백한다. 이후 레거시 JSON, 작업 경로, Asana 태그 순으로 처리하며 `meta`의 `config_imported`, `roots_pinned`, `tags_pinned`로 완료 여부를 확인한다. [test_storage.py](../tests/test_storage.py)와 [test_config.py](../tests/test_config.py)가 연결과 이관을 검증한다.

## 자동화 tick과 사전 점검

- **실행** — launchd와 systemd의 `tp tick`, Docker의 tick 프로세스는 [tick.py](../ticket_pilot/tick.py)의 `run_tick()`으로 들어간다. 여기서 `data/tick.lock`과 Docker 유지보수 상태를 확인하고, `precheck-*` 프로세스 실행과 AI 러너 호출, `automations`와 `automation_runs` 메타데이터 저장을 담당한다.
- **스케줄과 상태** — [automation.py](../ticket_pilot/automation.py)의 `advance()`가 시계, 러너 상태, 사전 점검 종료 코드를 받아 자동화별 실행 주기와 타임아웃을 적용하고, 대시보드 스냅샷과 실행 이력을 계산한다.
- **사전 점검** — [precheck.py](../ticket_pilot/precheck.py)가 투입, 리뷰, 스테이징 차이, 워크트리 정리의 사전 점검을 실행한다. 투입과 리뷰 점검은 마일스톤, 승인, 대시보드 배포, 정기 배포를 순서대로 진행한다.
- **테스트** — [test_tick.py](../tests/test_tick.py), [test_agent_roles.py](../tests/test_agent_roles.py), [test_docker.py](../tests/test_docker.py)

## 티켓 동기화와 투입

- **화면·API** — [Board.tsx](../web/src/views/Board.tsx)와 [Tickets.tsx](../web/src/views/Tickets.tsx)는 `GET /api/state`에서 티켓과 단계를 읽는다. `POST /api/refresh`는 동기화와 작업 상태 스캔을 실행하며, `POST /api/assign`은 투입할 저장소를 지정한다.
- **동기화** — `tp sync`, 투입 사전 점검과 `POST /api/refresh`는 [ticket_sync.py](../ticket_pilot/ticket_sync.py)의 `sync()`를 호출한다. 이 모듈의 Asana와 GitHub 이슈 처리기, [notion_tickets.py](../ticket_pilot/notion_tickets.py)의 Notion 처리기가 각 소스의 필터, 부모 관계와 완료 상태를 적용한다.
- **단계와 투입** — [pipeline.py](../ticket_pilot/pipeline.py)의 `compute_stage()`와 `restage()`는 동기화, 투입, PR 추적이 공유한다. `tp dispatch`와 투입 사전 점검은 [dispatch.py](../ticket_pilot/dispatch.py)에서 단계, 의존성, 남은 슬롯과 저장소를 확인한다. 마일스톤 기준 브랜치는 [milestone.py](../ticket_pilot/milestone.py)에 맡기고 작업 브리프를 작성해 [runner.py](../ticket_pilot/runner.py)로 워크트리와 에이전트를 시작한다. 시작에 실패하면 Git 워크트리 등록에 기록한 식별자와 기준·작업 브랜치를 확인해 같은 체크아웃에서 재시도한다. 이름이 겹치면 `compute_stage()`로 예약 소유자의 현재 대기 여부를 확인한다. 소유자가 해당 워크트리에서 재시도할 수 없으면 예약을 보존하고 새 티켓에 빈 이름을 할당한다. 새 워크트리를 만들 때는 `runner.local_branches()`로 조회한 로컬 브랜치와 워크트리 경로를 확인한다. [cleanup.py](../ticket_pilot/cleanup.py)는 건너뛴 티켓의 실패 예약도 체크아웃 식별자와 작업 브랜치를 확인한 뒤 정리한다. `--dry-run`은 브리프와 투입 계획을 출력한다.
- **테스트** — [test_issues.py](../tests/test_issues.py), [test_notion.py](../tests/test_notion.py), [test_deps.py](../tests/test_deps.py), [test_dispatch.py](../tests/test_dispatch.py), [test_milestone.py](../tests/test_milestone.py). `test_dispatch.py`는 `TMPDIR`가 심볼릭 링크를 거쳐도 `runner.root()` 대역이 실제 구현과 같은 방식으로 물리 경로를 반환하도록 픽스처의 임시 디렉터리 경로를 정규화한다.

## PR 검사와 리뷰

- **화면·API** — [Reviews.tsx](../web/src/views/Reviews.tsx)는 `GET /api/reviews`를 읽는다. 보드의 승인과 검사 예외 요청은 `POST /api/approve`, `POST /api/check-override`를 사용한다.
- **추적** — `tp scan`, `tp ws-set`, 리뷰 사전 점검과 대시보드 새로고침은 [pipeline.py](../ticket_pilot/pipeline.py)를 거쳐 [pr_tracking.py](../ticket_pilot/pr_tracking.py)에서 워크트리, 에이전트 종료, GitHub PR 상태를 읽고 기록한다. 추적 모듈은 [milestone.py](../ticket_pilot/milestone.py)의 규칙에 따라 열린 PR의 base를 재지정하고, 작업 중 머지와 base 브랜치 직접 push를 감시한다.
- **검사·리뷰** — [precheck.py](../ticket_pilot/precheck.py)의 `review()`는 스캔 후 [checks.py](../ticket_pilot/checks.py)에서 PR HEAD의 검사 상태를 확인한다. [review.py](../ticket_pilot/review.py)의 `review_queue()`와 `review_save()`가 HEAD별 리뷰 대상과 결과를 관리한다. 리뷰 에이전트는 [automation_review.md](../prompts/automation_review.md)를 따르며, `dispatch()`는 재작업과 충돌·답변 후 재시도를 리뷰 모듈에 위임한다. 티켓 단계 갱신은 `pipeline.restage()`가 수행한다.
- **브리프** — [briefs.py](../ticket_pilot/briefs.py)는 투입·마일스톤·재작업·충돌 브리프를 티켓 고유 ID별로 저장한다. 리뷰 대기열, 재작업, 답변 후 재시도는 같은 ID로 원래 브리프를 찾는다. 기존 파일은 티켓 키와 소스 링크가 일치할 때 사용한다.
- **테스트** — [test_pr_tracking.py](../tests/test_pr_tracking.py), [test_checks.py](../tests/test_checks.py), [test_rework_cap.py](../tests/test_rework_cap.py), [test_milestone.py](../tests/test_milestone.py)

## 프로젝트 티켓 작업 기록 API

`GET /api/tickets/history?project=<프로젝트 ID>&ticket=<티켓 gid>`는 일반 대시보드 세션을 사용한다. 쿼리 값은 URL 인코딩한다. 예를 들어 GitHub 티켓의 `#`은 `%23`으로 보낸다. 프로젝트는 `GET /api/projects`의 `id`, 티켓은 `GET /api/state`의 `gid`를 사용한다. 출처 프로젝트 연결이 우선하고, 연결이 없는 티켓은 보드와 같은 레포 소속 규칙을 적용한다. 인증이 필요한 환경에서 세션이 없으면 `401`, 필수 쿼리가 누락되거나 비어 있거나 중복되면 `400`, 대시보드에 표시되는 티켓을 찾을 수 없거나 해당 프로젝트의 소속이 아니면 `404`를 반환한다.

- **응답** — `project`, `ticket` (`gid`, `key`, `name`, `url`, `stage`), `current_block`, `timeline`을 반환한다. `timeline`은 오래된 기록부터 정렬된다. 시각을 알 수 없는 기록의 `at`은 `null`이며 목록 앞에 온다. 저장된 기록이 없으면 `timeline`은 `[]`이다.
- **타임라인 항목** — 모든 항목에 티켓 내에서 고유한 문자열 `id`, ISO 8601 시각 또는 `null`인 `at`, `category`, `kind`, 사용자용 `text` 또는 `null`, `actor` 또는 `null`, 그리고 종류별 `data` 객체가 있다. `category`는 `message`(지시, 에이전트 메시지, 질문, 답장), `result`(워크트리, 에이전트 실행, PR, 검사, 리뷰), `system`(설정 오류, 답장 취소, 재실행 등) 중 하나다. `kind`는 `instruction`, `agent_message`, `workspace_memo`, `block`, `reply`, `run`, `execution`, `pr`, `check`, `review`, `configuration`, `reply_cancelled`, `unblock` 및 기존 시스템 이벤트 이름이다. `block`의 `data.cause`는 연결된 시스템 이벤트 이름 또는 `null`이다. `reply`, `reply_cancelled`, `unblock`의 `data.block_id`로 해당 질문을 찾을 수 있다. 과거 기록의 연결을 확인할 수 없으면 값은 `null`이다.
- **현재 막힘** — `current_block`은 막힘이나 설정 확인이 필요한 단계의 `{record_id, reply_pending, configuration_error, can_reply}` 객체이며, 그 밖의 단계에서는 `null`이다. 이동할 때 `record_id`와 같은 `timeline[].id`를 찾는다. 남아 있는 질문이나 설정 오류가 없으면 `record_id`는 `null`이다. 항목 ID 전체를 불투명한 문자열로 사용한다. 답장과 답장 취소는 기존 `POST /api/reply`에 같은 티켓 `gid`와 답장 텍스트 또는 빈 문자열을 보내고, 재실행은 기존 투입 점검이 처리한다. 새 질문이 대기 중인 답장을 대체하면 이전 답장과 취소를 타임라인에 남긴다.
- **답장과 재실행** — [pipeline.py](../ticket_pilot/pipeline.py) 및 [review.py](../ticket_pilot/review.py)는 답장 본문과 질문 연결을 기존 이벤트 ID에 연결된 `ticket_history_event_details`에 저장한다. 마일스톤 PR의 원격 커밋은 fetch마다 고유한 임시 Git ref에 가져와 SHA를 확정하고 ref를 삭제한다. 이후 SQLite 쓰기 잠금 아래 최신 답장과 실행을 다시 확인한다. 유효한 재실행은 기존 에이전트를 중단하고 확정한 SHA로 워크트리를 fast-forward한 뒤 새 에이전트를 시작한다. [notifications.py](../ticket_pilot/notifications.py)가 질문 원문을 보존한다.
- **저장과 조회** — [ticket_history.py](../ticket_pilot/ticket_history.py)가 저장된 브리프의 티켓 본문, 티켓 메모, 티켓에 연결된 실행·PR·검사·리뷰, 막힘 알림과 이벤트를 읽는다. 연결된 막힘 알림과 원인 이벤트는 한 항목이 된다. 실행 기록은 전용 최종 메시지 파일과 종료 코드를 읽는다. 최종 메시지 파일이 없는 Claude·Codex 실행은 메트릭 종료 시각, `.exit` 파일 시각 또는 연결된 종료 이벤트 시각을 기준으로 [runner.py](../ticket_pilot/runner.py)의 `transcript_answer()`가 [에이전트 세션 읽기](#에이전트-세션-읽기) 어댑터로 세션의 assistant 텍스트를 복구한다. 세션이나 종료 근거가 없으면 저장된 종료 사유나 실행 결과를 표시한다. 혼합 로그, 명령, 런타임 환경, 검사 로그가 포함된 자동 검사 리뷰 본문은 조회하지 않는다. [test_http_api.py](../tests/test_http_api.py)가 세션과 프로젝트 범위, 원격 갱신 중 답장 변경, 과거 기록과 응답 필드를 HTTP로 검증한다.
- **설정 오류 이력** — [pipeline.py](../ticket_pilot/pipeline.py)가 단계 재계산에서 설정 오류의 발생·변경·해소를 이벤트로 저장한다. [ticket_sync.py](../ticket_pilot/ticket_sync.py)는 원본 동기화 전의 오류를, [config.py](../ticket_pilot/config.py)는 설정 저장 전후의 오류를 같은 방식으로 기록한다. 상세는 해소 뒤에도 오류 본문과 기록 시각을 표시한다. 같은 시각이면 작업 지시와 워크트리 생성이 막힘보다 먼저 표시되고, 이벤트끼리는 삽입 순서가 유지된다. [test_notion_milestone.py](../tests/test_notion_milestone.py)와 [test_http_api.py](../tests/test_http_api.py)가 설정 오류 변경, 재발, 해소 후 조회와 동률 정렬을 검증한다.

| 결과 `kind` | `data` |
| --- | --- |
| `run` | `repo`, `worktree`, `status`, `origin`, `workspace_status` |
| `execution` | `run_id`, `finished_at`, `exit_code`, `tool`, `workspace_signal` (`true`, `false`, `null`). 실행 시각은 항목의 `at`에 있다. 별도 실행 메시지는 `agent_message` 항목의 `data.execution_id`로 연결된다. |
| `pr` | `url`, `repo`, `run_id`, `number`, `status`, `base`, `is_draft`, `head_sha`, `updated_at`, `merged_at` |
| `check` | `pr_url`, `head_sha`, `status`, `exit_code`, `duration_s`, `attempt`. 검사 이름은 항목의 `text`에 있다. |
| `review` | `pr_url`, `head_sha`, `verdict`, `source`, `comment_url`, `rework_at`, `body`. 리뷰 요약은 항목의 `text`에 있다. |

## 마일스톤과 배포

- **화면·API** — [Milestones.tsx](../web/src/views/Milestones.tsx)의 작업 완료는 `POST /api/milestone-done`을 사용한다. [Release.tsx](../web/src/views/Release.tsx)는 `GET /api/state`의 배포 상태를 표시하고 `POST /api/deploy`, `POST /api/deploy-cancel`, `POST /api/release-hold`로 요청을 보낸다.
- **처리** — [milestone.py](../ticket_pilot/milestone.py)와 [release.py](../ticket_pilot/release.py)의 `process_approvals()`가 마일스톤과 스테이징 병합을 처리한다. [deploy.py](../ticket_pilot/deploy.py)의 `deploy_tick()`은 대시보드 배포를, `release.release_tick()`은 정기 배포를 진행한다. `release.verify_deploy()`와 `release.finalize()`가 프로덕션 반영을 확인하고 티켓 완료를 처리한다. 별도로 병합된 PR의 프로덕션 상태는 [track.py](../ticket_pilot/track.py)가 추적한다.
- **staging 검사** — [staging-ci.yml](../.github/workflows/staging-ci.yml)은 티켓·마일스톤 PR을 포함한 모든 `staging` 대상 PR에서 Ubuntu·macOS의 단위 테스트와 웹 검사를 실행한다. PR을 열거나 다시 열 때, 커밋을 올릴 때, 대상을 `staging`으로 바꿀 때 실행하며 제목·본문 편집은 기존 실행과 결과를 보존한다. `staging-ci-passed`는 두 환경이 모두 성공해야 통과한다. 대시보드의 머지 승인과 함께 [staging 브랜치 보호](guide.md#review--리뷰)에서 이 검사를 필수로 적용한다.
- **공개 릴리스** — [test.yml](../.github/workflows/test.yml)은 같은 저장소의 `staging → main` PR에서 전체 테스트를 실행한다. 두 워크플로는 [공통 액션](../.github/actions/unit-and-web/action.yml)에서 Python 3.12 unittest와 Node 24의 `npm ci`, `npm run build`, `npm run check`를 실행한다. 배포 CI는 공개 저장소 검사, Docker 빌드·통합 검사, 호스트·Docker 모드 전환 검사까지 실행하며, `deployment-tests-passed`는 배포 PR의 전체 작업이 성공해야 통과한다. 다른 `main` 대상 PR에서는 이 작업을 건너뛰며 GitHub는 이를 필수 검사 충족으로 처리한다. 배포 화면과 열차는 `release._open_pr()`에서 같은 저장소의 배포 PR을 찾는다. [release_checks.py](../ticket_pilot/release_checks.py)는 최신 테스트, 머지 후보의 부모와 `staging` 파일 트리, `main` 보호 규칙을 확인한다. 호스트는 GitHub PR 머지 API에 검사한 `staging` SHA를 지정하고, GitHub는 그 SHA가 최신 `main`을 포함하도록 필수 검사로 강제한다. 호스트는 반환된 머지의 대상과 파일 트리를 확인한다. [release.yml](../.github/workflows/release.yml)은 머지 이벤트를 받고 같은 모듈에서 머지 전 테스트 결과와 실제 `main` 커밋을 확인한 뒤 발행한다. [test_verify_release.py](../tests/test_verify_release.py)는 보호 규칙, PR과 브랜치 경합, 머지 결과와 발행 조건을 검증한다.
- **테스트** — [test_milestone.py](../tests/test_milestone.py), [test_release_candidates.py](../tests/test_release_candidates.py), [test_busy_release.py](../tests/test_busy_release.py), [test_track.py](../tests/test_track.py)

## 프로젝트와 저장소 설정

- **화면** — [Settings.tsx](../web/src/views/Settings.tsx)는 [전역 편집기](../web/src/views/settings/GlobalSettings.tsx)로 연결한다. [Projects.tsx](../web/src/views/Projects.tsx)는 프로젝트 탭의 설정을 [ProjectSettings.tsx](../web/src/views/settings/ProjectSettings.tsx)에 맡긴다. 이 편집기는 주소의 레포와 섹션에 따라 프로젝트, 레포별 설정, 위험 메뉴를 구성한다. 이력은 해당 섹션에서 표시하고 [RepoSettings.tsx](../web/src/views/settings/RepoSettings.tsx)는 선택한 레포의 편집 내용을 제공한다. [Onboard.tsx](../web/src/views/Onboard.tsx)는 프로젝트 생성과 GitHub 레포 등록을 맡는다. [NotionSource.tsx](../web/src/views/NotionSource.tsx)는 프로젝트 편집기와 온보딩에 Notion 출처 설정과 티켓 미리보기를 제공한다.
- **조회와 저장** — 프로젝트 목록은 `GET /api/projects`에서 읽는다. 전역 설정과 프로젝트 설정 탭은 각각 [useConfig.tsx](../web/src/views/settings/useConfig.tsx)로 `GET /api/config`를 읽는다. 검사 시험 실행 중에는 이 훅이 설정 응답을 주기적으로 갱신한다. 프로젝트와 레포는 각자 초안을 유지하며 편집기가 `POST /api/config`에 보낼 범위와 값을 정한다. [SaveBar.tsx](../web/src/views/settings/SaveBar.tsx)가 검증 요청, 변경 확인, 저장과 오류 표시를 처리한다. GitHub 레포 등록은 `/api/onboard/*`, Notion 계정·출처 설정과 미리보기는 `/api/notion/*`를 사용한다.
- **에이전트 적용 설정 미리보기** — [AgentPreview.tsx](../web/src/views/settings/AgentPreview.tsx)는 전역과 레포별 에이전트 화면에서 `POST /api/config/agent-preview`에 편집 중인 에이전트 값을 전달한다. [config.py](../ticket_pilot/config.py)의 `preview_agents()`는 [runner.py](../ticket_pilot/runner.py)의 실행 설정 결정 로직으로 도구, 모델, 추론 강도, ultracode와 각 값의 출처를 계산한다. [test_http_api.py](../tests/test_http_api.py)와 [test_agent_roles.py](../tests/test_agent_roles.py)가 상속 우선순위와 미리보기의 저장 여부를 검증한다.
- **공용 UI** — [Sectioned.tsx](../web/src/views/settings/Sectioned.tsx)는 전역·프로젝트 설정의 섹션 탐색과 변경 표시를 제공한다. [Form.tsx](../web/src/views/settings/Form.tsx)는 설정 폼의 행과 섹션을 제공한다. [Start.tsx](../web/src/views/Start.tsx)와 전역 편집기는 [GitHub 연결](../web/src/views/settings/GitHubConnect.tsx), [Asana 연결](../web/src/views/settings/AsanaConnect.tsx), [에이전트 계정](../web/src/views/settings/Accounts.tsx) 카드를 공유한다.
- **에이전트 지침** — 전역·레포별 에이전트 화면은 [AgentInstructions.tsx](../web/src/views/settings/AgentInstructions.tsx)를 공유한다. 전역과 프로젝트 설정은 `useInstructionFileEditor`로 선택한 CLI 파일의 초안과 읽은 버전을 보관한다. 프로젝트 설정은 레포별로 보관하므로 메뉴나 레포를 바꿔도 돌아와서 이어 쓸 수 있다. 치약 추가 지침(`agent_instructions`)은 기존 설정 API에서 저장한다. [runner.py](../ticket_pilot/runner.py)는 티켓 작업과 채팅에 전역 및 해당 레포의 지침을 넣고, 자동화 실행에는 전역 지침을 넣는다. [review.py](../ticket_pilot/review.py), [diffs.py](../ticket_pilot/diffs.py), [cleanup.py](../ticket_pilot/cleanup.py)는 큐 항목에 해당 레포 지침을 전달한다. CLI 지침 파일은 관리자용 `GET`·`POST /api/config/agent-instruction-file`로 읽고 저장한다. [agent_instructions.py](../ticket_pilot/agent_instructions.py)는 서비스의 CLI 홈 또는 등록된 레포에서 정해진 파일을 찾고, 저장 전에 읽은 버전을 확인한다.
- **처리** — [config.py](../ticket_pilot/config.py)가 `tp config`와 대시보드의 설정 검증, 저장, 변경 이력을 공유한다. [core.py](../ticket_pilot/core.py)가 DB에서 설정을 읽고 기본값과 합친다. 설정 저장과 레거시 설정 이관은 [storage/settings_backup.py](../ticket_pilot/storage/settings_backup.py)로 같은 형식의 백업을 남긴다. [onboard.py](../ticket_pilot/onboard.py)가 저장소 탐색과 복제를 처리한다.
- **MCP** — [AgentMcp.tsx](../web/src/views/settings/AgentMcp.tsx)는 관리자용 `GET /api/agents/mcp`에서 서버 이름과 연결 방식을 읽고 `POST /api/agents/mcp`로 추가·수정·삭제를 저장한다. [agent_mcp.py](../ticket_pilot/http_api/agent_mcp.py)와 [mcp_config.py](../ticket_pilot/mcp_config.py)가 CLI별 전역·워크스페이스 파일과 Claude Code의 로컬 프로젝트 항목을 찾는다. 조회 때의 파일 버전으로 수정 충돌을 검사하고, 기존 값에 수정 내용을 적용한 다음 CLI 옵션을 검사한다. Codex는 도구별 승인 모드와 출력 한도, 환경변수, OAuth 등 중첩 옵션도 검사한다. 검증이 끝난 파일은 원자적으로 교체한다. [runner.py](../ticket_pilot/runner.py)에서 시작한 작업·리뷰·검사·채팅 프로세스는 각 CLI의 기본 설정 탐색을 사용한다. [test_http_api.py](../tests/test_http_api.py)가 세 CLI의 파일 저장, 권한, 충돌 처리, 응답에 표시되는 필드와 잘못된 Codex 옵션을 거부할 때의 원본 파일 보존을 검증한다.
- **테스트** — [test_config.py](../tests/test_config.py), [test_agent_instructions.py](../tests/test_agent_instructions.py), [test_onboard.py](../tests/test_onboard.py), [test_notion.py](../tests/test_notion.py), [settings.check.mjs](../web/src/views/settings.check.mjs)

## 에이전트 스킬 관리

- [Skills.tsx](../web/src/views/settings/Skills.tsx)는 전역 설정과 저장소 설정의 스킬 섹션에서 에이전트별 설치 위치, 목록, `SKILL.md` 편집기와 설치 폼을 제공한다. `GET /api/agents/skills`는 에이전트와 선택적 등록 저장소 이름을 받아 목록을 읽고, 위치·이름·활성 상태를 함께 받으면 파일 본문과 리비전을 읽는다. `POST /api/agents/skills`는 설치, 편집, 활성화·비활성화, 삭제를 처리한다. [routes.py](../ticket_pilot/http_api/routes.py)가 두 경로에 호스트 루프백 또는 Docker 관리자 권한을 적용한다.
- [HTTP 핸들러](../ticket_pilot/http_api/skills.py)는 입력을 검사하고, [skills.py](../ticket_pilot/skills.py)는 에이전트별 전역 경로와 등록된 체크아웃에 있는 스킬 폴더를 관리한다. ZIP은 임시 폴더에 푼 후 설치한다. 저장은 `SKILL.md`의 `content_revision`을 검사하고 본문 파일을 교체한다. 활성화·비활성화와 삭제는 본문과 패키지 전체의 경로·파일 상태를 반영한 `revision`을 검사한다. 지원 폴더를 읽을 수 없으면 상세 조회에서도 본문과 `content_revision`을 반환하고 패키지 `revision`은 `null`로 돌려준다. 활성화·비활성화는 `skills`와 옆의 `skills.disabled` 사이에서 폴더를 이동한다. 심볼릭 링크는 링크 자체만 검사하며, 스킬 폴더가 링크이면 링크 자체를 이동하거나 지울 수 있다. [test_http_api.py](../tests/test_http_api.py)는 두 범위의 작업 흐름, 지원 파일 변경 후 삭제 충돌, 읽을 수 없는 지원 폴더가 있는 스킬의 편집, 경로와 권한 검사를 검증한다.

## 프로젝트 채팅과 압축

- **수신함** — [Inbox.tsx](../web/src/views/Inbox.tsx)는 `GET /api/chat/inbox`의 읽지 않은 답장과 파이프라인 알림을 함께 표시한다. 막힘 알림에는 티켓 키와 답변 필요 상태를 표시한다. 알림을 열면 `POST /api/notifications/read`로 읽음을 기록한다. [notifications.py](../ticket_pilot/notifications.py)는 조회할 때마다 기존 막힘 알림에도 상세 주소를 만들고, 상세를 열 수 없으면 마일스톤 보드, 원본 티켓, 전체 보드 순으로 가능한 화면에 연결한다.
- **화면·API** — [ProjectChat.tsx](../web/src/views/ProjectChat.tsx)가 해시에서 선택한 대화에 맞춰 [ConversationList.tsx](../web/src/views/chat/ConversationList.tsx)와 [ChatThread.tsx](../web/src/views/chat/ChatThread.tsx)를 배치한다. [Composer.tsx](../web/src/views/chat/Composer.tsx)는 입력·첨부·미리보기를, [Messages.tsx](../web/src/views/chat/Messages.tsx)는 메시지 렌더링과 스크롤을 담당한다. 채팅·도움말·배포 화면은 [markdown.tsx](../web/src/components/markdown.tsx)의 렌더링 규칙을 공유한다. 모니터링 → 지표의 채팅 압축 탭은 [ChatCompactions.tsx](../web/src/views/ChatCompactions.tsx)에서 `GET /api/chat/compactions`를 읽는다.
- **채팅 상태** — [useChat.ts](../web/src/views/chat/useChat.ts)가 대화 목록과 메시지를 [pollChat.ts](../web/src/views/chat/pollChat.ts)로 갱신하고, 화면에 표시된 대화의 읽음 처리와 전송 상태를 관리한다. [api.ts](../web/src/views/chat/api.ts)와 [types.ts](../web/src/views/chat/types.ts)에 `/api/chat/conversations`, `/api/chat/messages`, `/api/chat/read`, 새 대화와 전송 등 프로젝트 채팅의 요청과 응답을 모아 둔다.
- **처리** — [chat.py](../ticket_pilot/chat.py)가 대화, 첨부, 에이전트 세션과 응답을 관리한다. `tp tick`에서 호출되는 `compact_idle()`은 압축 대상을 고르고, `_finalize_compaction()`은 요약을 다음 세션에 전달할 수 있게 저장한다. 턴 토큰은 [runner.py](../ticket_pilot/runner.py)의 `turn_usage()`가 [에이전트 세션 읽기](#에이전트-세션-읽기) 어댑터로 Claude·Codex 세션에서 읽는다. [chat_usage.py](../ticket_pilot/chat_usage.py)는 토큰 집계 도우미와 `/compact` 사용량 수집을 맡고, `chat.compaction_report()`가 압축 이력을 제공한다.
- **테스트** — [test_chat_attach.py](../tests/test_chat_attach.py)에서 첨부와 압축 후 세션 인계를, [test_chat_unread.py](../tests/test_chat_unread.py)에서 읽음 상태를, [test_chat_usage.py](../tests/test_chat_usage.py)에서 사용량을, [test_agents.py](../tests/test_agents.py)에서 Codex 턴 토큰을, [pollChat.check.mjs](../web/src/views/chat/pollChat.check.mjs)에서 폴링 주기와 요청·타이머 정리를 확인한다.

## 프로젝트 막힘

- [Projects.tsx](../web/src/views/Projects.tsx)는 [lib.ts](../web/src/lib.ts)의 `inProject`, `onBoard`, `BLOCKED_COLUMN`으로 프로젝트 보드의 막힘 티켓을 세고 [BlockedTickets.tsx](../web/src/views/BlockedTickets.tsx)에 넘긴다. 전체·프로젝트·마일스톤 보드의 [TicketCard.tsx](../web/src/components/TicketCard.tsx)는 `inProject`로 첫 소속 프로젝트를 고르고 [navigation.ts](../web/src/app/navigation.ts)의 `blockedTicketHref`로 `#projects/<project id>/blocked/<ticket gid>`를 만든다. 프로젝트 목록을 불러오지 못했거나 소속 프로젝트를 찾을 수 없으면 카드를 펼쳐 사유를 확인하고 기존 답장·취소를 사용할 수 있다. 수신함은 [ticket_history.py](../ticket_pilot/ticket_history.py)의 상세 조회와 같은 소속·공개 범위 검사로 프로젝트를 정해 같은 주소를 사용한다. 각 ID는 별도의 URL 세그먼트로 인코딩한다.
- 막힘 상세는 `GET /api/tickets/history?project=<id>&ticket=<gid>`에서 티켓과 기록을 읽는다. [Timeline.tsx](../web/src/views/blocked/Timeline.tsx)는 [Messages.tsx](../web/src/views/chat/Messages.tsx)의 말풍선과 마크다운 컴포넌트를 공유하고 `current_block.record_id`의 기록으로 이동한다. 보드 상태에서 빠진 티켓도 기록 API가 프로젝트 소속을 확인해 상세를 제공한다.
- 상세에서 프로젝트 ID, 대상 기록의 `record_id`와 답장 본문 또는 빈 문자열을 `POST /api/reply`로 보낸다. [tickets.py](../ticket_pilot/http_api/tickets.py)는 한 쓰기 트랜잭션에서 새 답장에는 현재 막힘 ID와 답장 가능 여부를 확인하고, 취소에는 대기 답장이 연결된 막힘 ID를 확인한다. 연결 정보가 없는 예전 답장은 답장 기록 ID로 취소한다. [pipeline.py](../ticket_pilot/pipeline.py)의 답장 처리에 같은 연결을 전달하며 대상이 바뀌면 409를 반환한다. 보드 상태와 상세 기록을 각각 15초마다 조회하며 답장이나 취소 시도 직후 두 응답을 다시 읽는다. [test_http_api.py](../tests/test_http_api.py)와 [blockedTickets.check.mjs](../web/src/views/blockedTickets.check.mjs)는 질문이 바뀌었을 때의 보호 동작과 설정 오류 중 대기 답장 취소를 검증한다.

## 지표

- **화면·API** — 모니터링 목록의 지표 링크(`#metrics`)를 열면 [App.tsx](../web/src/App.tsx)가 [Metrics.tsx](../web/src/views/Metrics.tsx)를 불러온다. 채팅 압축 검색 항목(`#metrics/chat-compactions`)과 기존 `#chat-compactions` 주소는 지표의 채팅 압축 탭을 연다. 개요·주간 추이·시점 비교는 `GET /api/metrics`로 리포트를 읽고 `POST /api/metrics/mark`로 시점을 기록한다.
- **처리** — [metrics_usage.py](../ticket_pilot/metrics_usage.py)가 작업·리뷰 실행을 기록하고 `tp tick`에서 [에이전트 세션 읽기](#에이전트-세션-읽기) 어댑터로 에이전트 세션의 토큰(입력·캐시 읽기·캐시 쓰기·출력)과 도구 호출을 수집한다. 리뷰 실행의 티켓별 배분은 `metric_review_tokens`(합계, 이전 코드도 그대로 쓰는 네 칸)와 `metric_review_token_split`(나눈 값, 합이 합계와 다르면 쓰지 않음)에 저장한다. 토큰을 나누기 전에 집계한 실행(합계만 있음, 칸은 [migrations.py](../ticket_pilot/storage/migrations.py)가 추가)은 같은 구간을 한 번 더 읽어, 다시 읽은 합계가 기존 합계와 같을 때만 나눈 값을 채운다(리뷰 배분도 티켓별로 같을 때만). 세션 파일이 없거나 합계가 다르면 `split_unreadable`로 표시하고 기존 합계를 그대로 두며, 압축 세션을 풀 디코더가 지금 동작하지 않으면 표시하지 않고 다음 tick에 다시 읽는다(그 tick의 남은 압축 세션은 풀어 보지 않고 넘기되, 일반 `.jsonl` 세션은 계속 채운다). 토큰 없이 끝난 예전 Codex 실행은 이 호스트가 `.jsonl.zst`를 풀 수 있게 된 뒤 한 번 다시 읽는다(`_reread_codex`, tick마다 남은 시간만큼, 진행 위치는 `meta`의 `codex_zst_reread_after`, 끝나면 `codex_zst_reread`). 이번에 토큰을 읽은 행만 토큰(합계와 나눈 값)과 도구 호출 수를 바꾸고, 읽지 못한 행은 종료 시각과 지표를 그대로 둔다. 디코더 확인(`codex.can_decode_zst()`)은 `zstd` 파일을 찾는 데서 그치지 않고 작은 프레임을 실제로 풀어 본다. 압축 세션을 못 읽었는데 디코더가 동작하지 않으면(`DecoderUnavailable`) 파일 손상과 구분해, 다시 읽기는 진행 위치를 그대로 두고 멈추며, `collect()`는 그 실행을 토큰 없이 기록한 뒤 다시 읽기를 새로 연다. 그래서 디코더를 고친 다음 tick에 그 실행들의 토큰을 채운다. [metrics.py](../ticket_pilot/metrics.py)의 `report()`가 DB의 티켓, PR, 작업 기록을 기간별로 집계하며, 티켓당 토큰은 캐시 읽기를 뺀 값과 캐시 읽기를 따로 내고, 캐시 읽기를 뺀 티켓 토큰을 실행(작업 실행)과 검증(AI 리뷰)으로 나눈 값(`work_tokens`, `review_tokens`, `review_token_share`, 티켓당 값)도 낸다. 실행/검증 값은 연결된 실행·리뷰의 나눈 값이 모두 있는 티켓만 넣는다(한 단계가 없으면 0이 아니라 표본에서 빠지고, 화면은 표본이 코호트보다 적을 때 부분 집계로 표시하고, 시점 비교 표는 `partialSplit()`으로 값 옆에 `*`를 붙이고 표 위에 뜻을 적음). 지표마다 도구별 값(`<지표>_codex`, `<지표>_claude`)과 도구별 표본 수(`tools`)도 낸다. 티켓·PR 지표(실행/검증 토큰 포함)는 티켓의 첫 작업 실행 도구(`metric_agent_runs.started_at`이 있는 실행 중 가장 이른 것, 도구를 모르면 전체에만), 실행 지표는 각 실행의 도구로 나누고, 실행과 연결되지 않는 이벤트 지표(오류, 충돌 수정)는 도구별 값 없이 전체에만 집계한다. 실질 작업·리뷰 시간(`_active_time()`)은 작업 실행 길이와, `metrics_usage._review_windows(charge_setup=False)`의 리뷰 시작 구간(토큰 배분과 달리 기록된 첫 리뷰 시작 전 준비 시간은 제외)으로 나눈 리뷰 실행 몫을 티켓·실행 단위로 묶어 평균·p50·p75·p99를 낸다. [weeklyData.ts](../web/src/views/metrics/weeklyData.ts)의 `chartsFor()`·`comparisonRowsFor()`가 전체 / Codex / Claude / 비교 보기의 차트와 표 행을 만들고, `tokenSplit()`이 실행/검증 비율 문구를 정하며, `overviewChartsFor()`가 개요의 핵심 지표별 차트 후보(비교 보기의 실질 시간은 평균·p50·p75·p99 차트, Metrics.tsx가 통계 버튼으로 고름)를 만든다. [compactionData.ts](../web/src/views/metrics/compactionData.ts)는 압축 기록을 UTC 기준 일·주·월별로 묶는다. [MetricChart.tsx](../web/src/views/metrics/MetricChart.tsx)는 차트 크기, 텍스트 값, 누적 막대, 주간 차트의 시점선과 이름을 관리한다. [uPlot의 로케일 수정 커밋](https://github.com/leeoniya/uPlot/commit/8eafc9531b26596a2389cff331ad9cbfc5223f44)을 호출 시점에 불러오고, 로드나 초기화에 실패하면 차트 위치에 안내를 표시하면서 텍스트 값과 화면의 집계·기록은 제공한다. [Metrics.tsx](../web/src/views/Metrics.tsx)가 차트와 선택 상자의 시점을 비교 탭에 전달한다.
- **테스트** — [test_metrics.py](../tests/test_metrics.py), [compactionData.check.mjs](../web/src/views/metrics/compactionData.check.mjs), [weeklyData.check.mjs](../web/src/views/metrics/weeklyData.check.mjs)

## 에이전트 세션 읽기

- **처리** — [agents/](../ticket_pilot/agents/__init__.py)의 `reader(tool)`이 도구별 `SessionReader`를 돌려준다. `locate(meta, session)`은 실행 메타데이터(`<log>.json`)와 세션 ID로 세션 파일을 찾고, `read(path, start, end, on_call=, on_tool=, on_text=)`는 실행 구간의 요청별 토큰, 도구 호출, assistant 텍스트를 넘기고 구간 합계(`Usage`)를 돌려준다. [claude.py](../ticket_pilot/agents/claude.py)는 `~/.claude/projects`의 세션과 하위 에이전트 기록을, [codex.py](../ticket_pilot/agents/codex.py)는 `~/.codex/sessions`의 rollout을 읽는다. Codex는 누적 토큰의 차이를 요청별 값으로 쓰고 캐시 입력을 `cache_read`로 나눈다. 재개한 세션은 처음 시작한 날짜의 rollout에 이어 쓰므로 날짜 폴더 전체에서도 찾는다. Codex 0.171부터 끝난 세션은 `rollout-*.jsonl.zst`로 압축되므로 날짜 폴더와 `archived_sessions/`에서 `.jsonl`을 먼저, 없으면 `.jsonl.zst`를 찾는다. `.zst`는 Python 3.14 이상이면 표준 라이브러리 `compression.zstd`로, 그보다 낮으면 `zstd -dcq`를 하위 프로세스로 실행해 스트림으로 읽고, 둘 다 없거나 압축 해제가 실패하면 읽을 수 없는 세션(`None`)으로 둔다. assistant 텍스트는 `phase`가 `final_answer`인 메시지만 넘기고 진행 메시지(`commentary`)는 뺀다. `phase`가 없는 예전 rollout은 모든 assistant 메시지를 넘긴다. 첫 Codex 실행의 세션 ID는 [runner.py](../ticket_pilot/runner.py)의 `codex_header_session()`이 CLI 헤더(`OpenAI Codex v…`와 `--------` 사이의 `session id:` 줄)에서만 읽는다. stderr를 나눈 채팅은 `<log>.err`, 티켓 실행은 워크트리 setup 출력 뒤 `--- agent` 표시 다음의 로그를 본다. 래퍼(`SETUP_WRAPPER`)는 실행마다 만든 토큰(`TP_MARK`, setup에는 넘기지 않음)을 `--- worktree setup (<토큰>)`과 `--- agent (<토큰>)` 표시에 넣고, setup 출력이 줄바꿈 없이 끝나도 표시가 새 줄에서 시작하도록 앞에 줄바꿈을 넣는다. 그래서 setup 출력에 같은 글자가 있어도 경계로 보지 않는다. `agent_output()`도 같은 경계로 setup 뒤 출력을 자른다. setup 표시에 토큰이 없는 예전 로그는 setup이 어디서 끝나는지 알 수 없으므로 세션 ID를 찾지 않고(`None`) 토큰 집계와 답변 복구를 건너뛴다. 등록되지 않은 도구(agy 등)는 `None`이며 호출처는 사용량과 복구 답변을 비워 둔다.
- **호출처** — [runner.py](../ticket_pilot/runner.py)의 `turn_usage()`(채팅 턴 토큰, [chat.py](../ticket_pilot/chat.py))와 `transcript_answer()`(`last_message(final_only=True)`, [ticket_history.py](../ticket_pilot/ticket_history.py)), [metrics_usage.py](../ticket_pilot/metrics_usage.py)의 `measure()`.
- **테스트** — [test_agents.py](../tests/test_agents.py), [test_metrics.py](../tests/test_metrics.py), [test_chat_usage.py](../tests/test_chat_usage.py)

## 대시보드 탐색과 모니터링

- [navigation.ts](../web/src/app/navigation.ts)가 탭·검색·모니터링 목록과 프로젝트 하위 탭 주소를 정의한다. 기존 채팅 압축, 저장소 이름 기반 프로젝트, 설정 이력 링크도 여기서 해석하고, 없어진 탭 주소(예: 관계도였던 `#map`)는 보드로 보낸다. [useNavigation.ts](../web/src/app/useNavigation.ts)는 해시가 바뀌면 화면 위로 이동하며 `POST /api/view`와 Cmd/Ctrl+K를 처리한다. [Sidebar.tsx](../web/src/ui/Sidebar.tsx)는 데스크톱 메뉴와 모바일 메뉴에 모니터링 링크를 표시한다.
- [useDashboardData.ts](../web/src/app/useDashboardData.ts)는 `GET /api/state`를 60초마다(작업실은 15초) 읽고 `POST /api/refresh` 뒤 다시 조회한다. `GET /api/projects`와 읽지 않은 브라우저 알림은 15초마다 확인하고, [UsageCard.tsx](../web/src/components/UsageCard.tsx)의 사용량은 60초마다 또는 창에 포커스가 돌아올 때 갱신한다. [usePolling.ts](../web/src/app/usePolling.ts)는 조회에 30초 제한을 두고 갱신 타이머와 진행 중인 요청을 정리한다.
- `#monitoring`의 [Monitoring.tsx](../web/src/views/Monitoring.tsx)에서 각 상세 화면의 기존 해시 주소로 이동한다. [useMonitoringData.ts](../web/src/views/useMonitoringData.ts)는 자동화 로그와 리뷰 화면에서 사용하는 `GET /api/events`와 `GET /api/reviews` 응답을 개별적으로 불러온다.
- `npm run check`는 [monitoring.check.mjs](../web/src/monitoring.check.mjs)의 탐색 검사와 [usage-card.check.mjs](../web/src/components/usage-card.check.mjs)의 한도 초기화 시각 검사를 실행한다.

## 호스트 서비스 설치와 업데이트

- **호출 경로** — `tp setup`의 [setup.py](../ticket_pilot/setup.py), `tp update`의 [update.py](../ticket_pilot/update.py), `POST /api/lan/share`의 [connections.py](../ticket_pilot/http_api/connections.py), `tp mode host`의 [mode.py](../ticket_pilot/mode.py), `tp migrate`의 [migrate.py](../ticket_pilot/migrate.py)가 [launchd/install.sh](../launchd/install.sh)를 실행한다. Linux에서는 이 스크립트가 [systemd/install.sh](../systemd/install.sh)로 넘긴다.
- **처리** — 각 설치 스크립트가 Python과 서비스 경로를 선택하고 사용자 서비스를 등록·재시작한다. 두 스크립트가 읽는 [service-install.sh](../scripts/service-install.sh)는 [core.py](../ticket_pilot/core.py)의 `settings()`로 `dashboard_port`와 `lan_share`를 읽고, 각 플랫폼의 템플릿을 렌더링하고, 루프백 주소의 `/api/state` 응답을 기다린다.
- **설치 위치 이동** — [migrate.py](../ticket_pilot/migrate.py)는 DB 경로 치환을 미리 보여 주고 적용할 때 일반 테이블은 `rowid`로, 막힘 기록 상세 같은 `WITHOUT ROWID` 테이블은 선언된 기본 키로 각 행을 찾는다.
- **운영** — 공개 저장소의 [release.yml](../.github/workflows/release.yml)이 GitHub Release와 웹 자산, Docker 이미지를 발행한다. 호스트는 `tp update`로 릴리스를 적용한다. 별도의 레거시 설치 저장소에서 쓰는 `deploy.yml`은 호스트의 `tp update --to <sha>`를 호출한다. Docker에서는 [compose.yaml](../docker/compose.yaml)의 `tp run`이 `tp-data` 볼륨의 DB를 쓰고, 호스트의 [docker_update_manager.py](../ticket_pilot/docker_update_manager.py)가 배포 이미지를 교체한다.
- **테스트** — [test_install.py](../tests/test_install.py), [test_setup.py](../tests/test_setup.py), [test_update.py](../tests/test_update.py), [test_mode.py](../tests/test_mode.py), [test_lan.py](../tests/test_lan.py), [test_migrate.py](../tests/test_migrate.py)

## PR에서 코드 지도 갱신

코드 경로가 바뀌면 같은 PR에서 이 지도 파일을 추가하거나 내용을 수정한다. 경로, 호출 관계 또는 담당 범위가 바뀐 부분을 지도에 반영한다. 지도 삭제나 다른 경로로의 이동은 갱신으로 인정하지 않는다. 코드 변경이 없는 PR은 지도 변경 여부와 관계없이 통과한다.

[architecture-map.yml](../.github/workflows/architecture-map.yml)은 PR을 열거나 다시 열 때, 커밋을 올릴 때, 또는 대상을 바꿀 때 이벤트의 대상 커밋과 PR HEAD의 공통 조상부터 PR HEAD까지 비교한다. 마일스톤 하위 PR도 해당 PR의 대상 커밋을 사용한다. 제목이나 본문 편집은 진행 중인 검사와 기존 검사 결과에 영향을 주지 않는다. 추가, 수정, 삭제를 모두 검사하고 이동은 이전 경로의 삭제와 새 경로의 추가로 검사한다. 실패 시 갱신할 문서와 변경된 코드 경로를 출력한다.

[검사 스크립트](../scripts/check_architecture_map.py)는 다음 경로를 코드로 판정한다. 디렉터리 규칙은 하위 디렉터리에도 적용된다.

| 경로 | 확장자 또는 파일 |
| --- | --- |
| `ticket_pilot/` | `.py`, `.js`, `.mjs`, `.cjs` |
| `web/` | `.js`, `.jsx`, `.mjs`, `.cjs`, `.ts`, `.tsx`, `.css`, `.html`, `.svg`, 그리고 `web/package.json`, `web/package-lock.json`, `web/tsconfig.json`, `web/themes/` 아래의 `.json` |
| `tests/` | `.py`, `.js`, `.mjs`, `.cjs`, `.ts`, `.sh` |
| 저장소 루트, `bin/`, `scripts/` | `bin/tp`, `.py`, `.sh`, `.bash`, `.js`, `.mjs`, `.cjs`, `.ts`, 그리고 Git에서 실행 권한이 있는 확장자 없는 파일 |
| `docker/`와 루트의 Docker 빌드 입력 | `docker/Dockerfile`, 루트의 `.dockerignore`, `docker/` 아래의 `.py`, `.sh`, `.yml`, `.yaml` |
| `launchd/` | `.sh`, `.plist` |
| `systemd/` | `.sh`, `.service`, `.timer` |
| `.github/workflows/` | `.yml`, `.yaml` |

로컬에서는 PR의 실제 대상 브랜치 또는 대상 커밋을 지정한다. 두 커밋과 공통 이력이 로컬 Git에 있어야 한다. 두 번째 인자를 생략하면 `HEAD`를 사용하며, 커밋에 들어간 변경을 검사한다.

```bash
python3 scripts/check_architecture_map.py origin/<대상-브랜치> HEAD
python3 -m unittest discover tests -p 'test_architecture_map.py'
```

첫 번째 명령의 `<대상-브랜치>`는 실제 이름으로 바꿔 실행한다. [test_architecture_map.py](../tests/test_architecture_map.py)는 임시 Git 저장소에서 PR별 검사 결과를 검증한다.
