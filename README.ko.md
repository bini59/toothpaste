<p align="right">
  <a href="README.md">English</a> · <strong>한국어</strong>
</p>

<p align="center">
  <img src="docs/assets/hero.svg" alt="toothpaste — 티켓을 짜내면 검증된 PR이 나오는 자율 파이프라인" width="100%" />
</p>

<h1 align="center">toothpaste (치약)</h1>

<p align="center">
  <strong>티켓을 짜내면 검증된 PR이 나옵니다 — 로컬 우선, 역할별 멀티 에이전트, 사람 승인 게이트.</strong><br/>
  <code>tp</code> = <strong>T</strong>ooth<strong>P</strong>aste · Python pip 의존성 없음 · macOS, Linux (systemd), Docker 지원
</p>

---

**toothpaste**는 **Asana**, **GitHub Issues**, **Notion** 티켓을 받아 격리된 git worktree에서 헤드리스 코딩 에이전트(**Claude Code** `claude`, **Codex** `codex`, **Antigravity** `agy` — 본인 CLI 로그인 사용)를 실행하는 로컬 파이프라인 오케스트레이터입니다. 모든 PR은 호스트 격리 검증(`tp check`)과 AI 코드 리뷰를 거친 뒤 로컬 대시보드(`http://127.0.0.1:43032`)에서 사람의 승인으로 머지·배포됩니다.

- **의존성 없는 호스트 런타임**: Python 3.11+ 표준 라이브러리 전용, SQLite(`data/tp.db`), `git`, `gh`만 필요하며, 릴리즈에 빌드된 UI(`web/dist`)가 포함돼 실행에 Node.js가 필요하지 않습니다.
- **이벤트 기반 즉시 깨우기 + 안전 틱**: 상태 변화 시 `tp wake`가 1~2초 내로 다음 단계를 깨우고, 1분 주기 `tp tick`이 안전망 역할을 합니다.
- **역할별 멀티 에이전트 라우팅**: 전역 기본값뿐 아니라 역할(`work` / `review` / `check`)과 레포별로 CLI·모델·추론 강도를 다르게 지정할 수 있습니다.
- **엄격한 호스트 안전 경계**: 에이전트는 전용 워크트리 또는 읽기 전용 컨텍스트에서만 동작하며, 머지·배포·워크트리 삭제·불변식 검증은 결정론적 호스트 코드만 수행합니다.

> [!WARNING]
> 에이전트는 샌드박스 없이 실행 사용자 권한과 `gh` 로그인으로 동작합니다. 로컬망 공유나 Docker 모드의 Cloudflare Tunnel 외부 공개 전 반드시 [SECURITY.md](SECURITY.md)를 확인하세요.

---

## 티켓 소스 & 멀티 레포 투입

| 티켓 소스 | 동기화 대상 | 티켓 키 형식 | 완료 처리 방식 |
|---|---|---|---|
| **Asana** | 본인 담당 미완료 태스크 + 지정 태그(기본 `tp`) | 커스텀 `ID` 필드 또는 `AS-<gid>` | 프로덕션 실반영 확인 후에만 완료 처리 |
| **GitHub Issues** | 매핑된 레포의 열린 이슈(`source: github`는 `tp` 라벨) | `<PREFIX>-<number>` | 프로덕션 반영 시 코멘트 후 이슈 자동 닫기 |
| **Notion** | 연결된 Notion 데이터베이스·데이터 소스 및 상태 매핑 | `NT-<32자리 hex 페이지 ID>` | `notion_status_queue`를 통해 안전하게 상태 역동기화 |

- **선행 의존성 & 슬롯 제어**: 미완료 선행 작업이 있으면 `waiting_dep` 상태로 대기하며, `max_active_runs`(기본 `3`) 슬롯 내에서 `conflict` → `rework` → `queued` 순으로 우선 투입합니다.
- **자동 워크트리 준비**: 호스트 코드가 `<worktree_root>/<repo>/<ticket>`(`tp/<ticket>` 브랜치)를 만들고 `.env*` 파일 복사, lockfile 의존성 설치, 레포 `setup` 스크립트 실행 후 에이전트를 백그라운드로 띄웁니다.

---

## End-to-End Agent 파이프라인

<p align="center">
  <img src="docs/assets/pipeline.svg" alt="End-to-End Agent Pipeline" width="100%" />
</p>

1. **수집 및 즉시 깨우기 (`tp tick` / `tp wake`)**: 모든 자동화는 빠른 결정론적 Python precheck를 먼저 통과하고, 실제 작업이 있을 때만 LLM을 실행합니다.
2. **워크트리 구현 및 완료 신호**: 에이전트가 코드를 구현하고 커밋·draft PR 생성 후 `tp ws-set --status in-review`로 완료를 알리거나 `BLOCKED: ...` 질문으로 오너에게 확인을 요청합니다.
3. **호스트 격리 검증 (`tp check`)**: 라이브 워크트리를 건드리지 않고 `git archive <head>`를 임시 디렉터리에 풀어 lockfile이 일치하는 `node_modules`를 연결한 뒤 설정된 린트·타입체크·테스트를 실행합니다. 실패 시 1회 재시도(`flaky`) 후 지속 실패하면 로그와 함께 재작업으로 돌려보냅니다.
4. **AI 코드 리뷰**: PR diff, `tp check` 결과, Playwright UI 스크린샷(`tp screenshot`)을 근거로 리뷰 코멘트와 구조화된 ```` ```findings ```` JSON(`approve`, `changes`, `blocked`)을 기록합니다. GitHub에서 직접 approve/merge는 하지 않습니다.
5. **사람 승인 → 프로덕션 검증 → 자동 정리**: 오너가 대시보드에서 머지·배포(staging, direct, promote, 전체 배포, 평일 배포 열차)를 승인합니다. 프로덕션 실반영(`merge`, `cherry`, `patch`, 코드 대조)이 확인되면 원본 티켓을 완료하고 `tp cleanup`이 워크트리를 안전하게 정리합니다.

<details>
<summary>Mermaid 다이어그램: 단계 전이 및 자동 복구 경로</summary>

```mermaid
flowchart LR
  S[Asana / GitHub / Notion] --> Q[queued]
  Q --> W[Worktree + Ticket Worker]
  W -->|tp ws-set in-review| C[tp check on git archive]
  W -->|BLOCKED| B[Owner Reply / Unblock]
  B -->|Handoff Snapshot| W
  C -->|fail / timeout| R[rework]
  C -->|pass / flaky| RV[AI Reviewer]
  RV -->|changes| R
  R -->|Handoff Snapshot| W
  PR[CONFLICTING PR] -->|Handoff Snapshot| W
  RV -->|approve| G{Human Gate}
  G -->|staging / direct / train| P[Production Verify]
  P -->|live| CL[tp cleanup + close ticket]
```

</details>

---

## 멀티 에이전트 라우팅 & 6가지 전문 역할

`tp config` 또는 **설정 → 에이전트**에서 단계별 최적 CLI·모델·추론 강도를 조합할 수 있습니다:

```bash
# 예: 구현은 Codex, PR 리뷰는 Claude Opus, 검사·루틴은 Claude Sonnet
bin/tp config set global.agents.work   '{"tool":"codex","effort":"high"}'
bin/tp config set global.agents.review '{"tool":"claude","model":"opus","effort":"high"}'
bin/tp config set global.agents.check  '{"tool":"claude","model":"sonnet","effort":"medium"}'
```

`claude`, `codex`와 함께 Antigravity(`agy`)를 지원하며 레포별 별도 오버라이드도 가능합니다. 각 역할은 명확한 권한 경계 아래 실행됩니다.

<p align="center">
  <img src="docs/assets/agent-roles.svg" alt="Multi-Agent Role and Isolation Map" width="100%" />
</p>

| 역할 | 프롬프트 / 진입점 | 입력 및 컨텍스트 | 출력 및 격리 경계 |
|---|---|---|---|
| **1. Ticket Worker** | `prompts/work_brief.md` | 티켓 브리프, 레포 지침, 기준 브랜치 | 지정된 **단일 워크트리 내부**에서만 수정·커밋, draft PR 생성 및 `tp ws-set` 호출. |
| **2. Rework / Conflict / Unblock** | `prompts/*_brief.md` | 리뷰 지적, `CONFLICTING` 상태, 오너 답장 + **핸드오프 스냅샷** | 비밀값이 마스킹된 직전 워크트리·실행 스냅샷을 받아 **동일 워크트리**에서 재개. rebase·force-push 금지. |
| **3. AI Reviewer** | `prompts/automation_review.md` | 큐 항목, `tp check` 로그, PR diff, UI 스크린샷 | PR 코멘트 + 구조화된 ```` ```findings ```` 저장; 2라운드부터 diff만 리뷰. **읽기 전용**, GitHub 머지 금지. |
| **4. Project Chat Assistant** | `prompts/chat.md` | 메인 체크아웃(읽기 전용), 대화 히스토리 | 실시간 SSE 응답, 이미지 주석, **인라인 샌드박스 HTML/SVG 아티팩트**, `tp ticket create`. |
| **5. Routines & Builder** | `prompts/routine_*.md` | cron / 주기 / 일간 / 주간 스케줄 또는 빌더 대화 | 대화형 `routine-draft` JSON 생성, 예약 보고서, `[NO_ALERT]` 제어. **읽기 전용** 체크아웃. |
| **6. Codebase Gardener** | `prompts/automation_gardener.md` | 열린 `review_findings`, 검사 통계, git revert 이력 | 반복 실수를 `/correct` 구조 개선 제안·자동 티켓으로 전환, `/no-prose` 감사. **읽기 전용**. |

---

## 자가 치유(Self-Healing) & 지속 개선 루프

toothpaste는 개별 티켓의 빠른 복구 루프와 저장소 전체의 구조적 재발 방지 루프를 함께 돌립니다.

<p align="center">
  <img src="docs/assets/self-healing-loop.svg" alt="Self-Healing and Continuous Improvement Loops" width="100%" />
</p>

### 내부 루프: 결정론적 핸드오프 스냅샷 재투입
`tp check` 실패, AI 리뷰 `changes`, PR 충돌, 오너 답변 후 재개 시 다음 에이전트가 상태를 처음부터 다시 탐색하지 않도록 `ticket_pilot/briefs.py`가 **워크트리·직전 실행 핸드오프 스냅샷**을 결정론적으로 주입합니다.
- 현재 브랜치, base 대비 커밋 목록, `git status --short`, `--stat` 변경 요약.
- 직전 실행 종료 코드·시그널·`ws_status`·코멘트 및 로그 tail(비밀 토큰 자동 마스킹, 크기 상한 적용).
- 충돌 해결은 재작업 및 신규 티켓보다 우선 투입되며, `review.max_rework_rounds`(기본 3회)를 초과하면 오너 확인(`blocked`)으로 에스컬레이션합니다.

### 외부 루프: Codebase Gardener
리뷰에서 같은 지적이 반복되지 않도록 Gardener가 PR 단위 중복이 제거된 `review_findings`, 실패 없이 시간만 쓰는 검사, revert 이력을 집계합니다.
- 동일 유형의 지적이 `min_occurrences` 이상 누적되면 **아키텍처 → 타입 → 린트/정적 검사 → 테스트 → 문서** 중 가장 높은 강제 계층을 택해 과거 실패 증명을 포함한 `/correct` 개선 제안을 올립니다.
- 오너가 승인해 티켓이 머지되면 연결된 지적은 `encoded` 상태로 전환되고 이후 재발률 변화를 추적합니다.

---

## 결정론적 호스트 안전장치

LLM은 머지·배포·삭제를 직접 실행하지 않습니다. 모든 위험 경계는 결정론적 Python 호스트 코드가 담당합니다.

- **깨끗한 아카이브 기반 검증 (`tp check`)**: 에이전트의 자체 보고를 믿지 않고 `git archive <head>` 복사본에서 레포 설정 명령(또는 GitHub CI 검사)을 실행해 검증합니다.
- **사람 승인 게이트 & 사후 규칙 위반 감사**: staging 머지, `direct`/`promote`/`all` 배포, 마일스톤, 평일 배포 열차는 오너 승인 후 호스트 코드가 실행합니다. 매 스캔마다 보호 브랜치 직접 push나 실행 중 PR 머지가 감지되면 즉시 에이전트를 중지하고 티켓을 차단합니다.
- **프로덕션 실반영 검증 후 정리 (`tp cleanup`)**: 머지 커밋 조상 확인 → `git cherry` → diff 역적용 → 코드 비교까지 통과하고, 미커밋 변경·미반영 커밋·열린 PR·실행 중 에이전트·사용 중인 dev 서버가 없을 때만 워크트리를 안전하게 제거합니다.
- **런타임 불변식 점검 (`tp doctor`)**: `tp tick`에서 5분마다 실행되며 수동(`bin/tp doctor`)으로도 DB·워크트리·PR 상태 정합성을 검증하고 이상 발견 시 수신함 긴급 알림을 띄웁니다.

---

## 마일스톤 · 배포 모드 · 채팅 아티팩트 · 사용량 바

| 배포 모드 | 동작 방식 |
|---|---|
| `staging` | AI 리뷰를 통과한 PR을 staging 브랜치(`staging` 또는 `dev`)에 merge commit으로 합칩니다. |
| `direct` | 프로덕션 브랜치로 직접 머지(또는 릴리즈 브랜치 cherry-pick 후 staging 역동기화)합니다. |
| `promote` | 이미 staging에 들어간 PR의 커밋만 골라 프로덕션 릴리즈 브랜치로 승격합니다. |
| `all` | staging 파이프라인 통과를 확인한 뒤 `staging → <prod>` PR을 열어 일괄 배포합니다. |

- **평일 배포 열차**: `train: true` 레포는 지정 시간대(`release.weekdays` / `release.at`)에 스테이징된 PR을 묶어 배포하며, 예상치 못한 커밋이나 스테이징 실패 시 즉시 중단합니다.
- **마일스톤 & 통합 dev 서버**: 여러 티켓을 `milestone/<parent>` 브랜치로 묶어 승인된 하위 PR을 자동 합치고, 통합 dev 서버(`.env` 점검 및 `lsof` 포트 충돌 감지)로 검증한 뒤 단일 마일스톤 PR로 배포합니다.
- **프로젝트 채팅 & 인라인 아티팩트**: 실시간 SSE 응답에 이미지(펜·화살표·텍스트 주석 지원)나 `.html` / `.svg` 파일을 첨부하면 격리된 `sandbox="allow-scripts"` 카드와 전체화면 뷰어로 바로 확인합니다. 50분 유휴 + 10만 토큰 초과 Claude 대화는 자동 압축됩니다.
- **실시간 한도 바**: 사이드바 하단에서 **Claude**(토큰 갱신 없는 읽기 전용 OAuth), **Codex**(`codex app-server` stdio), **Antigravity**(`agy -p /usage`) 사용량을 백그라운드로 추적합니다.

---

## 대시보드 둘러보기

<details open>
<summary><strong>칸반 보드 — 단계별 티켓 흐름 · 검사 배지 · Staging 승인</strong></summary>
<p><code>대기</code>, <code>작업 중</code>, <code>막힘</code>, <code>PR / 리뷰 대기</code>, <code>리뷰 완료</code>, <code>배포 대기</code> 열에서 <code>tp check</code> 배지, AI 리뷰 판정, 원클릭 staging 머지 승인을 한눈에 처리합니다.</p>
<img src="docs/assets/dashboard-board.png" alt="toothpaste 칸반 보드" width="100%" />
</details>

<details open>
<summary><strong>AI 리뷰어 — 호스트 검사 근거와 구조화 지적</strong></summary>
<p><code>tp check</code> 소요 시간과 diff 범위별 리뷰 본문, PR 코멘트 링크, 구조화 지적 결과를 확인합니다.</p>
<img src="docs/assets/dashboard-reviews.png" alt="toothpaste AI 리뷰어 화면" width="100%" />
</details>

<details open>
<summary><strong>프로젝트 채팅 — 인라인 샌드박스 HTML/SVG 아티팩트</strong></summary>
<p>SSE 실시간 스트리밍 응답과 함께 첨부된 <code>.html</code> / <code>.svg</code> 파일을 격리된 <code>sandbox="allow-scripts"</code> 카드에서 미리보기·코드 전환·높이 조절·전체화면 뷰어로 바로 확인하며, 사이드바 하단에서 Claude·Codex·Antigravity 사용량 바를 추적합니다.</p>
<img src="docs/assets/dashboard-chat-artifact.png" alt="toothpaste 프로젝트 채팅 인라인 HTML 아티팩트 미리보기" width="100%" />
</details>

<details open>
<summary><strong>자동화 (Routines) — 예약 루틴 및 대화형 빌더</strong></summary>
<p>cron·주기·일간·주간 스케줄과 <code>on_change</code> / <code>[NO_ALERT]</code> 알림 정책, 수동 실행, AI 대화형 루틴 빌더를 관리합니다.</p>
<img src="docs/assets/dashboard-automations.png" alt="toothpaste 자동화 루틴 화면" width="100%" />
</details>

<details open>
<summary><strong>코드베이스 정원사 (Gardener) — 반복 실수 분석 &amp; 제안 승인 게이트</strong></summary>
<p>열린 <code>review_findings</code> 현황, 수동 분석 및 <code>/no-prose</code> 감사 실행, 레포별 구조 개선 제안 승인/기각을 한곳에서 제어합니다.</p>
<img src="docs/assets/dashboard-gardener.png" alt="toothpaste 코드베이스 정원사 화면" width="100%" />
</details>

---

## 빠른 시작

### 호스트 설치 (macOS launchd / Linux systemd)

Python 3.11+, `git`, 로그인된 `gh`, 그리고 로그인된 에이전트 CLI(`claude`, `codex`, `agy` 중 하나 이상)가 필요합니다. Linux에서는 `systemctl --user`와 `lsof`가 동작해야 합니다.

```bash
gh repo clone bini59/toothpaste ~/tp-work/app
~/tp-work/app/bin/tp setup
```

`tp setup`은 사전 요구사항을 점검하고 Node 없이 `web/dist`를 준비한 뒤 대시보드와 1분 주기 `tp tick` 서비스를 등록해 `http://127.0.0.1:43032/#start` 온보딩 화면을 엽니다:

1. **Asana 연결** *(선택)* — Personal Access Token을 저장하거나 GitHub Issues·Notion만 사용할 경우 비활성화합니다.
2. **GitHub 연결** — Device Flow로 계정을 인증합니다.
3. **에이전트 CLI** — `claude`, `codex`, `agy` 로그인 상태를 확인합니다.
4. **사용자 이름** — 에이전트가 `BLOCKED` 질문이나 보고 시 부를 이름을 지정합니다.
5. **첫 프로젝트 추가** — 레포와 검증 명령(`repo.<name>.checks`), 티켓 출처를 연결합니다.

모든 호스트 파일은 `~/tp-work/`(`app/`, `worktrees/`, `repos/`, `logs/`) 아래에 모이며, 설정은 SQLite(`data/tp.db`)에 유효성 검사·`settings_history`·자동 JSON 백업과 함께 저장됩니다.

```bash
# 레포별 호스트 격리 검사(tp check) 및 staging -> main 배포 규칙 설정 예시
bin/tp config set repo.web-app.checks '[{"name":"types","cmd":"npm run typecheck"},{"name":"tests","cmd":"npm test"}]'
bin/tp config set repo.web-app.deploy '{"train":true,"modes":["staging","direct","promote","all"],"staging":{"branch":"staging"},"prod":{"branch":"main"}}'
```

### 선택 사항: Docker 모드

모든 요청에 GitHub Device Flow 로그인(`TP_ADMINS` / `TP_ORG`)을 요구하며, Cloudflare Tunnel 외부 공개를 지원하는 non-root 컨테이너로 실행할 수 있습니다.

```bash
gh repo clone bini59/toothpaste tp && cd tp
cp docker/.env.example docker/.env   # TP_ADMINS=<github_login> 및/또는 TP_ORG=<org> 설정
python3 -m ticket_pilot.docker_update_manager install
```

호스트의 에이전트 지침·스킬만 자격 증명 없이 읽기 전용으로 연결하려면 호스트에서 `bin/tp mode agents --apply`를 실행하세요. 호스트 ↔ Docker 전환(`tp mode`), Cloudflare Tunnel, macOS/Linux 세부 설정은 [docs/operations.md](docs/operations.md)를 참고하세요.

### 선택 사항: 네이티브 데스크톱 앱 (macOS · Windows, GPUI)

Rust + GPUI 기반 네이티브 데스크톱 클라이언트(`desktop/`)로 로컬·원격 `toothpaste` 서버 여러 대에 연결해 웹 대시보드의 거의 모든 화면을 한 창에서 사용할 수 있으며, OS 네이티브 알림(딥링크), 시스템 트레이·macOS 메뉴바 상주, 단축키, 인앱 자동 업데이트를 제공합니다.

> [!NOTE]
> 현재 배포되는 데스크톱 릴리즈 바이너리(`.dmg`, `.msi`, `.zip`)는 **미서명/미공증 베타** 상태입니다. 가장 간편한 사용을 원하면 위의 **호스트 설치** 또는 **Docker 모드** 웹 대시보드를 우선 사용하고, 데스크톱 앱은 아래 안내에 따라 소스에서 직접 빌드해 사용할 수 있습니다.

- **설치 (macOS Apple Silicon `arm64`)**: [GitHub Releases](https://github.com/bini59/toothpaste/releases)에서 `toothpaste-<버전>-macos-arm64.dmg`를 내려받아 `toothpaste.app`을 `Applications`로 드래그합니다.
  - 릴리즈 `.dmg`는 ad-hoc 서명(Apple 미공증) 상태이므로 처음 실행 시 앱을 우클릭 → **열기**하거나 `xattr -dr com.apple.quarantine /Applications/toothpaste.app`을 실행하세요.
- **설치 (Windows `x64`)**: [GitHub Releases](https://github.com/bini59/toothpaste/releases)에서 `toothpaste-<버전>-windows-x64.msi`(관리자 권한 없이 `%LOCALAPPDATA%\Programs\toothpaste`에 설치 + 시작 메뉴 바로가기 생성) 또는 포터블 `toothpaste-<버전>-windows-x64.zip`을 내려받습니다.
  - 릴리즈 바이너리는 Authenticode 코드 서명이 아직 적용되지 않았으므로, 처음 실행 시 Windows Defender SmartScreen 경고가 뜨면 **추가 정보** → **실행**을 누르세요.
  - 프로필 설정은 `%APPDATA%\toothpaste\profiles.json`에, 원격 서버 토큰은 Windows 자격 증명 관리자(Windows Credential Manager)에 저장됩니다.
- **OS 네이티브 알림 · 트레이/메뉴바 상주**:
  - 백그라운드 멀티 프로필 SSE/수신함 스트림에서 각 서버의 `push_min_priority`(기본 `action`) 이상 새 알림과 미읽음 채팅이 도착하면 중복 없이 `[서버 프로필 이름] 제목`으로 OS 네이티브 알림을 발송하고, 클릭 시 앱 창 포커스 및 해당 프로필·화면으로 바로 이동합니다.
  - 창을 닫아도 기본으로 트레이(Windows) / 상단 메뉴바(macOS)에 상주하며(**설정 → 알림**에서 ON/OFF), 긴급·조치 필요·채팅 카운트 툴팁/배지 및 컨텍스트 메뉴(**열기**, **업데이트 확인**, **종료**)를 제공합니다.
- **단축키**: 명령 팔레트(`Cmd+K` / `Ctrl+K`), UI 배율 조절(`Cmd/Ctrl` + `=`/`-`/`0`, `90%~140%`), 채팅 전송(`Enter` 또는 `Cmd/Ctrl+Enter`, 줄바꿈 `Shift+Enter`).
- **인앱 자동 업데이트**: 시작 시 또는 **설정 → 고급 → 앱 업데이트**(트레이 **업데이트 확인**)에서 최신 데스크톱 릴리즈를 확인하고, `desktop-SHA256SUMS.txt` SHA-256 검증 후 OS별 자동 교체·재실행을 수행합니다.
- **로컬 빌드 및 패키징**:
  - macOS: Rust stable(`rustup`), Xcode Command Line Tools 필요(`web/public/icon-512.png`와 macOS 내장 `sips` + `iconutil`로 `.icns` 자동 생성).
  - Windows: Rust stable(`x86_64-pc-windows-msvc`), Visual Studio C++ Build Tools, WiX Toolset v3(`.msi` 생성용; 포터블 `.zip`만 만들 때는 `-SkipMsi` 사용) 필요. `.ico` 아이콘과 실행 파일 버전 정보는 `build.rs`가 `web/public/icon.svg`에서 자동 임베드합니다.

```bash
# 개발 모드로 바로 실행
cd desktop && cargo run -p tp-desktop

# macOS: toothpaste.app, .app.tar.gz 및 .dmg 패키징 + 검증
desktop/macos/package-macos.sh
desktop/macos/verify-bundle.sh desktop/dist/toothpaste.app desktop/dist/toothpaste-<버전>-macos-arm64.dmg --tarball desktop/dist/toothpaste-<버전>-macos-arm64.app.tar.gz --expected-arch arm64

# Windows (PowerShell): .msi 및 포터블 .zip 패키징 + 검증
pwsh -File desktop/windows/package-windows.ps1
pwsh -File desktop/windows/verify-package.ps1 -ZipPath desktop/dist/toothpaste-<버전>-windows-x64.zip -MsiPath desktop/dist/toothpaste-<버전>-windows-x64.msi -ExpectedSubsystem gui
```

| 영역 | GPUI 데스크톱 앱 (`desktop/`) | 웹 대시보드 (`web/`) |
|---|---|---|
| **멀티 서버 프로필 · 인증** | 로컬·원격 HTTPS 스위처, `/api/meta` 호환성 배너, GitHub Device Flow(OS 키체인 토큰 저장) | 동일(브라우저 `localStorage` + PWA 셸) |
| **통합 수신함 · 알림** | 전체/현재 서버 전환, 중요도·종류 필터, 읽음 동기화, 백그라운드 SSE + **OS 네이티브 알림(딥링크)**, **트레이·메뉴바 상주** | 동일 + 완전 종료 시 Web Push 푸시 |
| **칸반 보드 · 티켓 · 막힘** | 단계별 열, 티켓 상세·이력, 레포 선택, staging 승인·예외, 막힘 답장, 프로젝트별 보드/티켓/막힘, 로컬 dev 서버 제어 | 동일 지원 |
| **마일스톤 · 배포** | 마일스톤 칸반·상세·하위 티켓 완료/충돌 제어, 배포 후보·버전 범프·diff 리뷰·staging/prod 배포 | 동일 지원 |
| **프로젝트 채팅** | 프로젝트 즐겨찾기, 실시간 SSE 스트리밍·폴링 폴백, 턴 중지, 파일/이미지 첨부·뷰어, 읽음 커서 동기화 | 동일 + 이미지 주석 편집기·인라인 HTML/SVG 아티팩트(**웹에서 열기** 연동) |
| **자동화(루틴) · 정원사** | 루틴 CRUD·AI 빌더·실행 모니터링/로그, 정원사 개요·제안·발견 사항·재발 지표·실행 로그 | 동일 지원 |
| **모니터링 · 작업실 · 도움말 · 시작하기** | 지표(개요·추이·비교·CI/CD·압축), 리뷰어, 전체 로그, 시스템 자동화, 설정 이력, 작업실, 도움말, 시작하기 온보딩 | 동일 지원 |
| **설정 · 업데이트** | 전역·프로젝트·레포 설정, 서버 업데이트, 테마·UI 배율(`90%~140%`), **인앱 데스크톱 자동 업데이트**(SHA-256 검증) | 서버 설정·서버 업데이트 지원 |

### 주요 진단 명령

```bash
bin/tp doctor                                      # DB·워크트리·PR 불변식 점검
bin/tp attach KEY                                  # 티켓 에이전트 세션 수동 재개 명령 출력
bin/tp check --repo <name> --ref origin/main       # base 브랜치에서 검사 명령 사전 시험
```

---

## 문서 안내

| 문서 | 내용 |
|---|---|
| [docs/architecture.md](docs/architecture.md) | `tp tick`/`tp wake`, 티켓 단계, 핸드오프 스냅샷, `tp check`, 배포/열차, 마일스톤, 자동 정리, `tp doctor`, Gardener, 사용량 바, SQLite 스키마 |
| [docs/operations.md](docs/operations.md) | 호스트 설치, Docker 모드, Cloudflare Tunnel, `tp mode`, `tp migrate`, Asana/GitHub/Notion 연동, `tp update`, 설정 및 전체 CLI 레퍼런스 |
| [docs/guide.md](docs/guide.md) | 인앱 한국어 사용 설명서 (`tp guide [주제]`) |
| [CONTRIBUTING.md](CONTRIBUTING.md) | 로컬 개발 환경, PR 전 검증 절차, 이슈/PR 기여 흐름 |
| [SECURITY.md](SECURITY.md) | 위협 모델, 로컬/LAN/Docker 인증 경계, 시크릿 저장소, 취약점 제보 |

---

## 라이선스

MIT — [LICENSE](LICENSE)를 참고하세요. 공개 저장소 내보내기 전 `scripts/oss-check.sh`(또는 `scripts/export-public.sh <dir>`)로 하드코딩된 홈 경로, 토큰 형태 문자열, PEM 개인키 유입을 차단합니다(추가 차단 패턴은 `OSS_CHECK_EXTRA_PATTERN_FILE` 환경변수로 주입할 수 있습니다).
