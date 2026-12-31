import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { createElement } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

const UI_FILES = [
  "src/views/Automations.tsx",
  "src/views/automations/CronEditor.tsx",
  "src/views/automations/cronHelpers.ts",
  "src/views/automations/RoutineBuilder.tsx",
  "src/views/automations/RoutineBuilderChatPanel.tsx",
  "src/views/automations/RoutineDraftForm.tsx",
  "src/views/automations/RoutineScheduleSection.tsx",
  "src/views/automations/RoutineAgentSection.tsx",
  "src/views/automations/useRoutineBuilder.ts",
  "src/views/automations/RoutineList.tsx",
  "src/views/automations/RoutineDetail.tsx",
  "src/views/automations/RoutineForm.tsx",
  "src/views/automations/RoutineRuns.tsx",
  "src/views/automations/RoutineRunDetail.tsx",
];

const FORBIDDEN_TOKEN_PATTERNS = [
  { name: "raw hex", re: /#[0-9a-fA-F]{3,8}\b/g },
  { name: "Tailwind default palette", re: /\b(?:bg|text|border|ring|fill|stroke)-(?:gray|slate|zinc|neutral|stone|red|blue|green|yellow|amber|emerald|indigo|violet|purple|pink|rose|sky|cyan|teal|lime|orange)-[0-9]{2,3}\b/g },
  { name: "opacity shade", re: /\b(?:bg|text|border|ring|fill|stroke)-[a-z0-9-]+\/[0-9]{1,3}\b/g },
];

test("Automations UI adheres to design tokens and renders all routes cleanly", async () => {
  for (const rel of UI_FILES) {
    const content = fs.readFileSync(path.resolve(rel), "utf8");
    for (const { name, re } of FORBIDDEN_TOKEN_PATTERNS) {
      const matches = content.match(re);
      assert.equal(matches, null, `${rel} contains forbidden ${name}: ${matches?.join(", ")}`);
    }
  }

  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  const clients = [];
  try {
    const {
      formatDuration, formatSchedule, formatTokens, routineTargetLabel,
    } = await vite.ssrLoadModule("/src/views/automations/format.ts");
    const {
      computeNextCronRun, describeCronHuman, parseCronExpr, splitCronFields,
    } = await vite.ssrLoadModule("/src/views/automations/cronHelpers.ts");
    const { CronEditor } = await vite.ssrLoadModule("/src/views/automations/CronEditor.tsx");
    const { createQueryClient, queryKeys } = await vite.ssrLoadModule("/src/app/query.ts");
    const { Automations } = await vite.ssrLoadModule("/src/views/Automations.tsx");

    assert.deepEqual(splitCronFields("0 9 * * 1-5"), ["0", "9", "*", "*", "1-5"]);
    assert.deepEqual(splitCronFields("0  * * 1-5"), ["0", "", "*", "*", "1-5"]);
    assert.equal(describeCronHuman("*/15 * * * *"), "15분마다");
    assert.equal(describeCronHuman("0 * * * *"), "매시간 정각");
    assert.equal(describeCronHuman("0 9 1 * *"), "매월 1일 09:00");
    assert.equal(describeCronHuman("0 9 * * 1-5"), "평일 09:00");
    assert.equal(parseCronExpr("0 9 31 2 *").ok, false);
    assert.equal(parseCronExpr("60 9 * * *").ok, false);

    const fixedNow = new Date("2026-12-31T00:00:00Z"); // 2026-12-31 09:00 KST (Thu)
    const nextWeekday = computeNextCronRun("0 9 * * 1-5", "Asia/Seoul", fixedNow);
    assert.equal(nextWeekday.ok, true);
    if (nextWeekday.ok) {
      assert.equal(nextWeekday.description, "평일 09:00");
      assert.equal(nextWeekday.formatted, "2027-01-01 (금) 09:00");
    }
    // DST fall-back repeated hour in America/New_York: 2026-11-01 01:30 EDT (05:30Z) -> 01:00 EST (06:00Z)
    const dstNow = new Date("2026-11-01T05:30:00Z");
    const dstNext = computeNextCronRun("0 1 * * *", "America/New_York", dstNow);
    assert.equal(dstNext.ok, true);
    if (dstNext.ok) {
      assert.equal(dstNext.nextDate.toISOString(), "2026-11-01T06:00:00.000Z");
    }
    // DST fall-back in Europe/Berlin: before 02:30 CEST (00:30Z) picks fold=0 (00:30Z), not fold=1 (01:30Z)
    const berlinNext = computeNextCronRun("30 2 * * *", "Europe/Berlin", new Date("2026-10-25T00:00:00Z"));
    assert.equal(berlinNext.ok, true);
    if (berlinNext.ok) {
      assert.equal(berlinNext.nextDate.toISOString(), "2026-10-25T00:30:00.000Z");
    }
    assert.equal(computeNextCronRun("0 9 * * *", "Invalid/Zone", fixedNow).ok, false);
    const cronHtml = renderToStaticMarkup(
      createElement(CronEditor, {
        idPrefix: "test-cron",
        value: "0 9 * * 1-5",
        timezone: "Asia/Seoul",
        onChange: () => {},
      }),
    );
    assert.match(cronHtml, /매 15분/);
    assert.match(cronHtml, /평일 09:00/);
    assert.match(cronHtml, /다음 실행/);
    assert.match(cronHtml, /id="test-cron-min"/);
    assert.match(cronHtml, /id="test-cron-dow"/);

    assert.equal(formatSchedule("interval", { every_min: 15 }, "Asia/Seoul"), "15분마다");
    assert.equal(formatSchedule("interval", { every_min: 120 }, "Asia/Seoul"), "2시간마다");
    assert.equal(formatSchedule("daily", { hour: 9, minute: 5 }, "Asia/Seoul"), "매일 09:05");
    assert.equal(formatSchedule("weekly", { days: [1, 2, 3, 4, 5], hour: 9, minute: 0 }, "Asia/Seoul"), "평일 09:00");
    assert.equal(formatSchedule("weekly", { days: [0, 6], hour: 10, minute: 30 }, "Asia/Seoul"), "주말 10:30");
    assert.equal(formatSchedule("weekly", { days: [1, 3, 5], hour: 8, minute: 0 }, "UTC"), "매주 월·수·금 08:00 (UTC)");
    assert.equal(formatSchedule("cron", { expr: "0 9 * * 1-5" }, "Asia/Seoul"), "Cron · 0 9 * * 1-5");
    assert.equal(formatDuration(45), "45초");
    assert.equal(formatDuration(125), "2분 5초");
    assert.equal(formatDuration(3660), "1시간 1분");
    assert.equal(formatTokens(12345), "12,345");

    const projects = [{
      id: "proj_tp",
      name: "치약",
      source: "github",
      asana_gid: null,
      unsorted: false,
      repos: [{ name: "toothpaste", role: null, default: true, description: "", github: "bini59/toothpaste", path: "/tmp/tp", path_ok: true }],
      repo: "toothpaste",
      description: "",
      github: "bini59/toothpaste",
      path: "/tmp/tp",
      path_ok: true,
      agent: "codex",
      conversations: 0,
      running: 0,
      unread: 0,
      last_at: null,
    }];

    const sampleRoutine = {
      id: "r_demo1",
      name: "PR 정체 점검",
      description: "오래 열린 PR을 요약합니다",
      enabled: true,
      schedule_kind: "weekly",
      schedule_spec: { days: [1, 2, 3, 4, 5], hour: 9, minute: 0 },
      timezone: "Asia/Seoul",
      prompt: "열린 PR을 점검하고 요약을 작성하세요.",
      project_id: "proj_tp",
      repo: "toothpaste",
      agent: null,
      timeout_min: 30,
      notify_mode: "on_change",
      builder_chat_id: null,
      last_run_at: "2026-12-04T00:00:00Z",
      next_run_at: "2026-12-05T00:00:00Z",
      last_status: "completed",
      created_at: "2026-12-01T00:00:00Z",
      updated_at: "2026-12-04T00:00:00Z",
      running: false,
      last_run: {
        id: 7,
        routine_id: "r_demo1",
        trigger: "schedule",
        status: "completed",
        handle: null,
        log_path: "/tmp/r7.log",
        started_at: "2026-12-04T00:00:00Z",
        finished_at: "2026-12-04T00:01:30Z",
        duration_s: 90,
        exit_code: 0,
        summary: "특이사항 없음",
        error: null,
        notify_skipped: true,
        input_tokens: 100,
        cache_read_input_tokens: 200,
        cache_creation_input_tokens: 0,
        output_tokens: 50,
      },
    };

    assert.equal(routineTargetLabel(sampleRoutine, projects), "치약 · toothpaste");
    assert.equal(routineTargetLabel({ project_id: null, repo: null }, projects), "공용 작업공간");

    const renderWithData = (sub, seed) => {
      const client = createQueryClient();
      clients.push(client);
      seed?.(client);
      return renderToStaticMarkup(
        createElement(QueryClientProvider, { client }, createElement(Automations, { sub, projects })),
      );
    };

    // 1. Empty state
    const emptyHtml = renderWithData("", (qc) => {
      qc.setQueryData(queryKeys.routines(), {
        routines: [],
        stats: { total: 0, enabled: 0, running: 0, recent_24h_completed: 0, recent_24h_failed: 0 },
      });
    });
    assert.match(emptyHtml, /등록된 자동화가 아직 없어요/);
    assert.match(emptyHtml, /href="#automations\/new"/);

    // 2. Populated routine list
    const listHtml = renderWithData("", (qc) => {
      qc.setQueryData(queryKeys.routines(), {
        routines: [sampleRoutine],
        stats: { total: 1, enabled: 1, running: 0, recent_24h_completed: 1, recent_24h_failed: 0 },
      });
    });
    assert.match(listHtml, /PR 정체 점검/);
    assert.match(listHtml, /평일 09:00/);
    assert.match(listHtml, /치약 · toothpaste/);
    assert.match(listHtml, /변경 시 알림/);
    assert.match(listHtml, /지금 실행/);

    // 3. New conversational builder
    const newHtml = renderWithData("new");
    assert.match(newHtml, /새 자동화 만들기/);
    assert.match(newHtml, /AI 자동화 빌더/);
    assert.match(newHtml, /AI와 대화/);
    assert.match(newHtml, /직접 입력/);
    assert.match(newHtml, /매일 아침 9시에 열려 있는 PR 상태를 요약해서 알려줘/);
    assert.match(newHtml, /자동화 저장/);
    assert.match(newHtml, /저장 후 바로 실행/);

    // 4. Routine detail (includes AI와 수정하기 link)
    const detailHtml = renderWithData("r_demo1", (qc) => {
      qc.setQueryData(queryKeys.routineDetail("r_demo1"), {
        routine: sampleRoutine,
        runs: [sampleRoutine.last_run],
      });
    });
    assert.match(detailHtml, /열린 PR을 점검하고 요약을 작성하세요\./);
    assert.match(detailHtml, /#automations\/r_demo1\/runs\/7/);
    assert.match(detailHtml, /href="#automations\/r_demo1\/edit"/);
    assert.match(detailHtml, /AI와 수정하기/);

    // 4b. Routine edit conversational builder
    const editHtml = renderWithData("r_demo1/edit", (qc) => {
      qc.setQueryData(queryKeys.routineDetail("r_demo1"), {
        routine: sampleRoutine,
        runs: [sampleRoutine.last_run],
      });
    });
    assert.match(editHtml, /PR 정체 점검 · AI와 수정하기/);
    assert.match(editHtml, /수정 반영/);
    assert.match(editHtml, /저장 후 바로 실행/);
    assert.match(editHtml, /실행 주기 미리보기/);

    // 5. Runs list
    const runsHtml = renderWithData("runs", (qc) => {
      qc.setQueryData(queryKeys.routines(), {
        routines: [sampleRoutine],
        stats: { total: 1, enabled: 1, running: 0, recent_24h_completed: 1, recent_24h_failed: 0 },
      });
      qc.setQueryData(queryKeys.routineRuns({ limit: 50, offset: 0 }), {
        runs: [{ ...sampleRoutine.last_run, routine_name: "PR 정체 점검" }],
        total: 1,
      });
    });
    assert.match(runsHtml, /PR 정체 점검/);
    assert.match(runsHtml, /특이사항 없음/);

    // 6. Run detail (completed with markdown + running with stop button)
    const runCompletedHtml = renderWithData("r_demo1/runs/7", (qc) => {
      qc.setQueryData(queryKeys.routineRunDetail(7), {
        routine: sampleRoutine,
        run: {
          ...sampleRoutine.last_run,
          output: "## 점검 결과\n\n- PR #10 정상",
          tokens: { input: 100, cache_read_input: 200, cache_creation_input: 0, output: 50, total: 350 },
        },
        log_tail: {
          run_id: 7,
          log_path: "/tmp/r7.log",
          stdout: "log line",
          stderr: "",
          truncated: false,
          stdout_truncated: false,
          stderr_truncated: false,
        },
      });
    });
    assert.match(runCompletedHtml, /<h2[^>]*>점검 결과<\/h2>/);
    assert.match(runCompletedHtml, /350/);
    assert.match(runCompletedHtml, /원본 실행 로그/);
    assert.match(runCompletedHtml, /생략됨/);

    const runRunningHtml = renderWithData("r_demo1/runs/8", (qc) => {
      qc.setQueryData(queryKeys.routineRunDetail(8), {
        routine: { ...sampleRoutine, running: true },
        run: {
          ...sampleRoutine.last_run,
          id: 8,
          status: "running",
          finished_at: null,
          duration_s: null,
          exit_code: null,
          output: null,
          notify_skipped: false,
          tokens: { input: null, cache_read_input: null, cache_creation_input: null, output: null, total: null },
        },
        log_tail: {
          run_id: 8,
          log_path: "/tmp/r8.log",
          stdout: "",
          stderr: "",
          truncated: false,
          stdout_truncated: false,
          stderr_truncated: false,
        },
      });
    });
    assert.match(runRunningHtml, /중지/);
    assert.match(runRunningHtml, /3초마다 자동 갱신 중/);
  } finally {
    for (const client of clients) client.clear();
    await vite.close();
  }
});
