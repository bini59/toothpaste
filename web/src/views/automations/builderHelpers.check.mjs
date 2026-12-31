import assert from "node:assert/strict";
import { test } from "node:test";
import { createServer } from "vite";

test("builderHelpers schedule serialization, Korean preview, draft parsing, and diffing", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const {
      applyAiDraftUpdate, buildRoutinePayload, defaultScheduleForm, describeCronKorean, diffFormStates, draftToFormState,
      emptyRoutineFormState, formatSchedulePreview, isEditBuilderChatStale, parseBuilderMessageText, routineToFormState,
      scheduleFromSpec, serializeAgentOverride, serializeSchedule,
    } = await vite.ssrLoadModule("/src/views/automations/builderHelpers.ts");

    // 1. scheduleFromSpec
    const hourSpec = scheduleFromSpec("interval", { every_min: 120 }, "Asia/Seoul");
    assert.equal(hourSpec.kind, "interval");
    assert.equal(hourSpec.intervalUnit, "hour");
    assert.equal(hourSpec.intervalValue, "2");

    const minSpec = scheduleFromSpec("interval", { every_min: 45 }, "UTC");
    assert.equal(minSpec.intervalUnit, "min");
    assert.equal(minSpec.intervalValue, "45");
    assert.equal(minSpec.timezone, "UTC");

    const weeklySpec = scheduleFromSpec("weekly", { days: [5, 1, 3, 1], hour: 9, minute: 5 }, "Asia/Seoul");
    assert.deepEqual(weeklySpec.days, [1, 3, 5]);
    assert.equal(weeklySpec.time, "09:05");

    // 2. serializeSchedule & formatSchedulePreview
    const baseSched = defaultScheduleForm();
    assert.deepEqual(serializeSchedule(baseSched), {
      ok: true,
      schedule_kind: "daily",
      schedule_spec: { hour: 9, minute: 0 },
      timezone: "Asia/Seoul",
    });
    assert.deepEqual(formatSchedulePreview(baseSched), { ok: true, summary: "매일 09:00" });

    assert.deepEqual(
      formatSchedulePreview({ ...baseSched, kind: "interval", intervalValue: "15", intervalUnit: "min" }),
      { ok: true, summary: "15분마다" },
    );
    assert.deepEqual(
      formatSchedulePreview({ ...baseSched, kind: "interval", intervalValue: "2", intervalUnit: "hour" }),
      { ok: true, summary: "2시간마다" },
    );
    assert.equal(
      serializeSchedule({ ...baseSched, kind: "interval", intervalValue: "0", intervalUnit: "min" }).ok,
      false,
    );
    assert.equal(
      serializeSchedule({ ...baseSched, kind: "interval", intervalValue: "9000", intervalUnit: "hour" }).ok,
      false,
    );

    assert.deepEqual(
      formatSchedulePreview({ ...baseSched, kind: "weekly", days: [1, 2, 3, 4, 5], time: "18:30" }),
      { ok: true, summary: "평일 18:30" },
    );
    assert.deepEqual(
      formatSchedulePreview({ ...baseSched, kind: "weekly", days: [0, 6], time: "10:00", timezone: "UTC" }),
      { ok: true, summary: "주말 10:00 (UTC)" },
    );
    assert.equal(
      serializeSchedule({ ...baseSched, kind: "weekly", days: [], time: "09:00" }).ok,
      false,
    );
    assert.equal(
      serializeSchedule({ ...baseSched, kind: "daily", time: "25:00" }).ok,
      false,
    );
    assert.equal(
      serializeSchedule({ ...baseSched, timezone: "   " }).ok,
      false,
    );

    // 3. Cron Korean hints & preview
    assert.equal(describeCronKorean("*/15 * * * *"), "15분마다");
    assert.equal(describeCronKorean("0 */3 * * *"), "3시간마다");
    assert.equal(describeCronKorean("0 9 * * *"), "매일 09:00");
    assert.equal(describeCronKorean("30 9 * * 1-5"), "평일 09:30");
    assert.equal(describeCronKorean("0 10 * * 0,6"), "주말 10:00");
    assert.equal(describeCronKorean("0 8 * * 1,3,5"), "매주 월·수·금 08:00");
    assert.equal(describeCronKorean("0 9 1 * *"), null);

    assert.deepEqual(
      formatSchedulePreview({ ...baseSched, kind: "cron", cronExpr: "0  9  *  *  1-5" }),
      { ok: true, summary: "Cron · 0 9 * * 1-5 (평일 09:00)" },
    );
    assert.equal(
      serializeSchedule({ ...baseSched, kind: "cron", cronExpr: "0 9 * *" }).ok,
      false,
    );
    assert.equal(
      serializeSchedule({ ...baseSched, kind: "cron", cronExpr: "60 9 * * *" }).ok,
      false,
    );
    assert.equal(
      serializeSchedule({ ...baseSched, kind: "cron", cronExpr: "0 9 31 2 *" }).ok,
      false,
    );
    assert.equal(
      serializeSchedule({ ...baseSched, timezone: "Invalid/Zone" }).ok,
      false,
    );

    // 4. serializeAgentOverride
    assert.deepEqual(
      serializeAgentOverride({ agentTool: "", agentModel: "", agentEffort: "", agentUltracode: false }),
      { ok: true, agent: null },
    );
    assert.deepEqual(
      serializeAgentOverride({ agentTool: "claude", agentModel: "opus", agentEffort: "high", agentUltracode: true }),
      { ok: true, agent: { tool: "claude", model: "opus", effort: "high", ultracode: true } },
    );
    assert.equal(
      serializeAgentOverride({ agentTool: "codex", agentModel: "", agentEffort: "", agentUltracode: true }).ok,
      false,
    );
    assert.equal(
      serializeAgentOverride({ agentTool: "codex", agentModel: "bad model!", agentEffort: "", agentUltracode: false }).ok,
      false,
    );

    // 5. buildRoutinePayload & diffFormStates
    const empty = emptyRoutineFormState();
    assert.equal(buildRoutinePayload(empty).ok, false);

    const drafted = draftToFormState({
      name: "오픈 PR 요약",
      description: "매일 아침 PR을 요약합니다",
      schedule_kind: "daily",
      schedule_spec: { hour: 9, minute: 0 },
      timezone: "Asia/Seoul",
      project_id: "proj_tp",
      repo: "toothpaste",
      notify_mode: "on_change",
      timeout_min: 20,
      prompt: "열린 PR을 요약하고 이상 없으면 [NO_ALERT]를 출력하세요.",
    }, empty);

    const built = buildRoutinePayload(drafted);
    assert.equal(built.ok, true);
    if (built.ok) {
      assert.equal("run_now" in built.payload, false);
      assert.equal(built.payload.name, "오픈 PR 요약");
      assert.equal(built.payload.project_id, "proj_tp");
      assert.equal(built.payload.repo, "toothpaste");
      assert.equal(built.payload.notify_mode, "on_change");
      assert.equal(built.payload.timeout_min, 20);
      assert.equal(built.payload.agent, null);
    }

    const diff = diffFormStates(empty, drafted);
    assert.deepEqual(diff, ["name", "description", "project", "repo", "notifyMode", "timeoutMin", "prompt"]);
    assert.deepEqual(diffFormStates(drafted, { ...drafted }), []);

    const fromRoutine = routineToFormState({
      id: "r_1",
      name: "기존 루틴",
      description: "",
      enabled: false,
      schedule_kind: "interval",
      schedule_spec: { every_min: 60 },
      timezone: "Asia/Seoul",
      prompt: "점검하기",
      project_id: null,
      repo: null,
      agent: { tool: "codex", model: "gpt-5.4", effort: "medium" },
      timeout_min: 15,
      notify_mode: "on_error",
      builder_chat_id: null,
      last_run_at: null,
      next_run_at: null,
      last_status: null,
      created_at: "2026-12-01T00:00:00Z",
      updated_at: "2026-12-01T00:00:00Z",
      running: false,
    });
    assert.equal(fromRoutine.enabled, false);
    assert.equal(fromRoutine.schedule.intervalUnit, "hour");
    assert.equal(fromRoutine.schedule.intervalValue, "1");
    assert.equal(fromRoutine.agentTool, "codex");
    assert.equal(fromRoutine.agentModel, "gpt-5.4");

    // 6. parseBuilderMessageText
    const assistantReply = [
      "요청하신 자동화 초안을 준비했어요.",
      "",
      "```routine-draft",
      JSON.stringify({
        name: "오전 PR 브리핑",
        description: "매일 09시 PR 요약",
        schedule_kind: "daily",
        schedule_spec: { hour: 9, minute: 0 },
        timezone: "Asia/Seoul",
        project_id: null,
        repo: null,
        notify_mode: "on_change",
        timeout_min: 30,
        prompt: "열린 PR 목록을 확인하세요.",
      }, null, 2),
      "```",
      "",
      "필요하면 시간이나 대상을 말씀해 주세요.",
    ].join("\n");

    const parsed = parseBuilderMessageText(assistantReply);
    assert.equal(parsed.displayMarkdown, "요청하신 자동화 초안을 준비했어요.\n\n필요하면 시간이나 대상을 말씀해 주세요.");
    assert.equal(parsed.draftBlocks.length, 1);
    assert.equal(parsed.draftBlocks[0].valid, true);
    assert.equal(parsed.draftBlocks[0].draft?.name, "오전 PR 브리핑");
    assert.equal(parsed.draftBlocks[0].scheduleSummary, "매일 09:00");

    const invalidReply = "~~~routine-draft\n{bad json\n~~~";
    const invalidParsed = parseBuilderMessageText(invalidReply);
    assert.equal(invalidParsed.displayMarkdown, "");
    assert.equal(invalidParsed.draftBlocks.length, 1);
    assert.equal(invalidParsed.draftBlocks[0].valid, false);
    assert.equal(invalidParsed.draftBlocks[0].applied, false);
    assert.equal(invalidParsed.draftBlocks[0].draft, null);

    // Invalid schedule_spec must not fall back to defaults and pretend to be valid
    const invalidSpecReply = "```routine-draft\n" + JSON.stringify({
      name: "잘못된 초안",
      schedule_kind: "daily",
      schedule_spec: { hour: 99 },
      prompt: "확인",
    }) + "\n```";
    const invalidSpecParsed = parseBuilderMessageText(invalidSpecReply);
    assert.equal(invalidSpecParsed.draftBlocks[0].valid, false);
    assert.equal(invalidSpecParsed.draftBlocks[0].applied, false);

    // Multiple valid draft blocks: only the last valid block has applied=true
    const multiReply = [
      "```routine-draft",
      JSON.stringify({
        name: "1차 초안",
        schedule_kind: "daily",
        schedule_spec: { hour: 9, minute: 0 },
        prompt: "프롬프트 1",
      }),
      "```",
      "```routine-draft",
      JSON.stringify({
        name: "2차 초안",
        schedule_kind: "daily",
        schedule_spec: { hour: 10, minute: 0 },
        prompt: "프롬프트 2",
      }),
      "```",
    ].join("\n");
    const multiParsed = parseBuilderMessageText(multiReply);
    assert.equal(multiParsed.draftBlocks.length, 2);
    assert.equal(multiParsed.draftBlocks[0].valid, true);
    assert.equal(multiParsed.draftBlocks[0].applied, false);
    assert.equal(multiParsed.draftBlocks[1].valid, true);
    assert.equal(multiParsed.draftBlocks[1].applied, true);

    // 7. applyAiDraftUpdate preserves manual edits on fields AI did not change
    const prevAiDraft = {
      name: "초기 이름",
      description: "초기 설명",
      schedule_kind: "daily",
      schedule_spec: { hour: 9, minute: 0 },
      timezone: "Asia/Seoul",
      project_id: null,
      repo: null,
      notify_mode: "always",
      timeout_min: 30,
      prompt: "초기 프롬프트",
    };
    const manuallyEdited = {
      ...draftToFormState(prevAiDraft),
      name: "사용자가 직접 바꾼 이름",
      prompt: "사용자가 직접 보완한 프롬프트",
    };
    const nextAiDraft = {
      ...prevAiDraft,
      schedule_kind: "weekly",
      schedule_spec: { days: [1, 2, 3, 4, 5], hour: 8, minute: 30 },
      notify_mode: "on_change",
    };
    const merged = applyAiDraftUpdate(manuallyEdited, nextAiDraft, prevAiDraft);
    assert.equal(merged.name, "사용자가 직접 바꾼 이름");
    assert.equal(merged.prompt, "사용자가 직접 보완한 프롬프트");
    assert.equal(merged.schedule.kind, "weekly");
    assert.equal(merged.schedule.time, "08:30");
    assert.equal(merged.notifyMode, "on_change");

    // Tool-less agent override (inheriting global tool) is allowed
    assert.deepEqual(
      serializeAgentOverride({ agentTool: "", agentModel: "gpt-5.4", agentEffort: "high", agentUltracode: false }),
      { ok: true, agent: { model: "gpt-5.4", effort: "high" } },
    );

    // 8. isEditBuilderChatStale
    assert.equal(isEditBuilderChatStale(null, fromRoutine), false);
    assert.equal(isEditBuilderChatStale({ routine_id: "r_1", updated_at: "2026-12-01T00:00:00Z" }, null), false);
    assert.equal(
      isEditBuilderChatStale(
        { routine_id: "r_1", updated_at: "2026-12-02T00:00:00+00:00" },
        { id: "r_1", updated_at: "2026-12-01T00:00:00+00:00" },
      ),
      false,
    );
    assert.equal(
      isEditBuilderChatStale(
        { routine_id: "r_1", updated_at: "2026-12-01T00:00:00+00:00" },
        { id: "r_1", updated_at: "2026-12-01T00:00:00Z" },
      ),
      false,
    );
    assert.equal(
      isEditBuilderChatStale(
        { routine_id: "r_1", updated_at: "2026-12-01T00:00:00+00:00" },
        { id: "r_1", updated_at: "2026-12-02T00:00:00+00:00" },
      ),
      true,
    );
    assert.equal(
      isEditBuilderChatStale(
        { routine_id: "r_other", updated_at: "2026-12-05T00:00:00+00:00" },
        { id: "r_1", updated_at: "2026-12-01T00:00:00+00:00" },
      ),
      true,
    );
  } finally {
    await vite.close();
  }
});
