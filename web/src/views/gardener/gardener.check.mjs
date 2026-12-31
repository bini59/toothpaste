import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { createElement } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

const UI_FILES = [
  "src/views/Gardener.tsx",
  "src/views/gardener/GardenerProposals.tsx",
  "src/views/gardener/GardenerRecurrence.tsx",
  "src/views/gardener/GardenerHistory.tsx",
  "src/views/gardener/GardenerFindings.tsx",
];

const FORBIDDEN_TOKEN_PATTERNS = [
  { name: "raw hex", re: /#[0-9a-fA-F]{3,8}\b/g },
  {
    name: "Tailwind default palette",
    re: /\b(?:bg|text|border|ring|fill|stroke)-(?:gray|slate|zinc|neutral|stone|red|blue|green|yellow|amber|emerald|indigo|violet|purple|pink|rose|sky|cyan|teal|lime|orange)-[0-9]{2,3}\b/g,
  },
  { name: "opacity shade", re: /\b(?:bg|text|border|ring|fill|stroke)-[a-z0-9-]+\/[0-9]{1,3}\b/g },
];

test("Gardener UI adheres to design tokens, helpers preserve repo fields, and all views render cleanly", async () => {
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
      buildRepoGardenPatch,
      formatDuration,
      formatRecurrenceChange,
      formatRecurrenceRate,
      formatRecurrenceSource,
      formatTarget,
      formatTrigger,
      normalizeRepoGarden,
      prLabel,
      recurrenceTicketKey,
      repoSettingsHref,
      summarizeRecurrence,
    } = await vite.ssrLoadModule("/src/views/gardener/format.ts");
    const { createQueryClient, queryKeys } = await vite.ssrLoadModule("/src/app/query.ts");
    const { Gardener } = await vite.ssrLoadModule("/src/views/Gardener.tsx");
    const { GardenerProposals } = await vite.ssrLoadModule("/src/views/gardener/GardenerProposals.tsx");
    const { GardenerRecurrence } = await vite.ssrLoadModule("/src/views/gardener/GardenerRecurrence.tsx");
    const { GardenerHistory } = await vite.ssrLoadModule("/src/views/gardener/GardenerHistory.tsx");
    const { GardenerFindings } = await vite.ssrLoadModule("/src/views/gardener/GardenerFindings.tsx");

    // 1. Pure helpers
    assert.equal(formatTrigger("manual"), "수동");
    assert.equal(formatTrigger("schedule"), "정기");
    assert.equal(formatDuration(null), "-");
    assert.equal(formatDuration(45), "45초");
    assert.equal(formatDuration(125), "2분 5초");
    assert.equal(formatDuration(3660), "1시간 1분");
    assert.equal(formatTarget("src/app.py", "parse"), "src/app.py · parse");
    assert.equal(formatTarget("src/app.py", ""), "src/app.py");
    assert.equal(formatTarget("", ""), "-");
    assert.equal(prLabel("https://github.com/example/toothpaste/pull/265"), "#265");
    assert.equal(formatRecurrenceChange(null), "-");
    assert.equal(formatRecurrenceChange(0), "0%");
    assert.equal(formatRecurrenceChange(-66.74), "-66.7%");
    assert.equal(formatRecurrenceChange(25), "+25%");
    assert.equal(formatRecurrenceRate(null), "-");
    assert.equal(formatRecurrenceRate(0.3333), "33%");
    assert.equal(formatRecurrenceSource(12), "제안 #12");
    assert.equal(formatRecurrenceSource(null), "자동 발행");

    const projects = [{
      id: "proj-tp",
      name: "치약",
      source: "github",
      asana_gid: null,
      unsorted: false,
      repos: [{
        name: "toothpaste",
        role: "app",
        default: true,
        description: "",
        github: "example/toothpaste",
        path: "/tmp/tp",
        path_ok: true,
      }],
      repo: "toothpaste",
      description: "",
      github: "example/toothpaste",
      path: "/tmp/tp",
      path_ok: true,
      agent: "codex",
      conversations: 0,
      running: 0,
      unread: 0,
      last_at: null,
    }];
    assert.equal(repoSettingsHref("toothpaste", projects), "#projects/proj-tp/settings/toothpaste/garden");
    assert.equal(repoSettingsHref("unknown", projects), "#settings/garden");

    const repoConf = {
      path: "/tmp/tp",
      github: "example/toothpaste",
      description: "치약",
      checks: [{ name: "test", cmd: "npm test" }],
      ci: true,
      review: { max_rework_rounds: 3 },
      garden: {
        enabled: false,
        mode: "propose",
        interval: "weekly",
        max_prs: 2,
        min_occurrences: 3,
        min_merged_prs: 1,
        scope: ["findings"],
        prose_audit: true,
      },
      deploy: null,
      depends_on: ["core"],
      links: [{ project_id: "proj-tp", role: "app", default: true }],
    };
    const patched = buildRepoGardenPatch(repoConf, { enabled: true, mode: "auto_ticket" });
    assert.equal("links" in patched, false);
    assert.deepEqual(patched.depends_on, ["core"]);
    assert.equal(patched.ci, true);
    assert.deepEqual(patched.checks, [{ name: "test", cmd: "npm test" }]);
    assert.equal(patched.garden.enabled, true);
    assert.equal(patched.garden.mode, "auto_ticket");
    assert.equal(patched.garden.max_prs, 2);
    assert.equal(patched.garden.prose_audit, true);
    assert.equal(normalizeRepoGarden(null).mode, "propose");

    const sampleProposal = {
      id: 11,
      run_id: 21,
      repo: "toothpaste",
      title: "[gardener][toothpaste] raw hex 금지 규칙 체크 추가",
      body: "## 배경\n\n디자인 토큰 위반이 3개 PR에서 반복됐어요.\n\n- `web/src/ui/design.check.mjs`에 검사 유지",
      category: "boundary",
      path: "web/src/views/Gardener.tsx",
      symbol: "Gardener",
      pr_count: 3,
      finding_ids: [1, 2, 3],
      evidence: {},
      status: "pending",
      ticket_key: null,
      ticket_gid: null,
      ticket_url: null,
      decided_at: null,
      decided_by: null,
      dismiss_reason: null,
      created_at: "2026-12-07T10:00:00Z",
    };

    const sampleRuns = [
      {
        id: 21,
        repo: "toothpaste",
        trigger: "manual",
        status: "proposed",
        summary: "toothpaste: 정원사 제안 1건 등록",
        note: "수동 분석",
        tickets: [],
        proposal_ids: [11],
        handle: null,
        log_path: "/tmp/gardener-21.log",
        error: null,
        started_at: "2026-12-07T10:00:00Z",
        finished_at: "2026-12-07T10:01:20Z",
        duration_s: 80,
        created_at: "2026-12-07T10:00:00Z",
      },
      {
        id: 20,
        repo: "other-app",
        trigger: "schedule",
        status: "noop",
        summary: "other-app: 반복 실수 없음 (no-op)",
        note: "반복 없음",
        tickets: [],
        proposal_ids: [],
        handle: null,
        log_path: null,
        error: null,
        started_at: "2026-12-06T10:00:00Z",
        finished_at: "2026-12-06T10:00:15Z",
        duration_s: 15,
        created_at: "2026-12-06T10:00:00Z",
      },
      {
        id: 19,
        repo: "toothpaste",
        trigger: "schedule",
        status: "created",
        summary: "toothpaste: 정원사 티켓 1건 발행 (TP-260)",
        note: "",
        tickets: ["TP-260"],
        proposal_ids: [],
        handle: null,
        log_path: null,
        error: null,
        started_at: "2026-12-05T10:00:00Z",
        finished_at: "2026-12-05T10:02:00Z",
        duration_s: 120,
        created_at: "2026-12-05T10:00:00Z",
      },
      {
        id: 18,
        repo: "toothpaste",
        trigger: "manual",
        status: "failed",
        summary: "toothpaste: 정원사 실행 실패",
        note: "",
        tickets: [],
        proposal_ids: [],
        handle: null,
        log_path: "/tmp/gardener-18.log",
        error: "exit 1",
        started_at: "2026-12-04T10:00:00Z",
        finished_at: "2026-12-04T10:00:05Z",
        duration_s: 5,
        created_at: "2026-12-04T10:00:00Z",
      },
      {
        id: 22,
        repo: "other-app",
        trigger: "manual",
        status: "running",
        summary: "other-app: 수동 정원사 분석 실행 중",
        note: "",
        tickets: [],
        proposal_ids: [],
        handle: "h1",
        log_path: "/tmp/gardener-22.log",
        error: null,
        started_at: "2026-12-07T11:00:00Z",
        finished_at: null,
        duration_s: null,
        created_at: "2026-12-07T11:00:00Z",
      },
    ];

    const sampleRecurrenceTickets = [
      {
        proposal_id: 12,
        repo: "toothpaste",
        title: "[gardener][toothpaste] raw hex 금지 규칙 체크 추가",
        category: "boundary",
        path: "web/src/views/Gardener.tsx",
        symbol: "Gardener",
        ticket_key: "TP-270",
        ticket_gid: "gh:example/toothpaste#270",
        ticket_url: "https://github.com/example/toothpaste/issues/270",
        decided_at: "2026-12-01T10:00:00Z",
        completed_at: "2026-12-03T10:00:00Z",
        window_days: 30,
        observed_after_days: 4.1,
        before_findings: 4,
        after_findings: 1,
        before_prs: 3,
        after_prs: 1,
        before_reviewed_prs: 6,
        after_reviewed_prs: 4,
        before_rate: 0.5,
        after_rate: 0.25,
        rate_delta: -0.25,
        change_pct: -75.0,
        status: "improved",
      },
      {
        proposal_id: 14,
        repo: "other-app",
        title: "[gardener][other-app] unused import lint",
        category: "dead-code",
        path: "src/app.py",
        symbol: "",
        ticket_key: "OTH-14",
        ticket_gid: "gh:example/other-app#14",
        ticket_url: null,
        decided_at: "2026-12-02T10:00:00Z",
        completed_at: "2026-12-04T10:00:00Z",
        window_days: 30,
        observed_after_days: 3.1,
        before_findings: 2,
        after_findings: 0,
        before_prs: 2,
        after_prs: 0,
        before_reviewed_prs: 4,
        after_reviewed_prs: 3,
        before_rate: 0.5,
        after_rate: 0,
        rate_delta: -0.5,
        change_pct: -100.0,
        status: "no_recurrence",
      },
      {
        proposal_id: null,
        repo: "toothpaste",
        title: "[gardener][toothpaste] auto ticket security guard",
        category: "security",
        path: "src/auth.py",
        symbol: "check",
        ticket_key: "TP-280",
        ticket_gid: "gh:example/toothpaste#280",
        ticket_url: "https://github.com/example/toothpaste/issues/280",
        decided_at: null,
        completed_at: "2026-12-05T10:00:00Z",
        window_days: 30,
        observed_after_days: 2.1,
        before_findings: 3,
        after_findings: 0,
        before_prs: 2,
        after_prs: 0,
        before_reviewed_prs: 4,
        after_reviewed_prs: 2,
        before_rate: 0.5,
        after_rate: 0,
        rate_delta: -0.5,
        change_pct: -100.0,
        status: "no_recurrence",
      },
    ];
    assert.equal(recurrenceTicketKey(sampleRecurrenceTickets[0]), "proposal:12");
    assert.equal(
      recurrenceTicketKey(sampleRecurrenceTickets[2]),
      "ticket:toothpaste:gh:example/toothpaste#280:2026-12-05T10:00:00Z",
    );
    const sampleRecurrence = summarizeRecurrence(sampleRecurrenceTickets, 30);
    assert.equal(sampleRecurrence.summary.completed_tickets, 3);
    assert.equal(sampleRecurrence.summary.before_findings, 9);
    assert.equal(sampleRecurrence.summary.after_findings, 1);
    assert.equal(sampleRecurrence.summary.no_recurrence_count, 2);
    assert.equal(sampleRecurrence.summary.improved_count, 3);

    const sampleOverview = {
      global_enabled: false,
      garden: { enabled: false },
      eligible_count: 1,
      pending_proposals_count: 1,
      repos: [
        {
          repo: "toothpaste",
          eligible: false,
          reasons: ["global.garden.enabled is false"],
          garden: {
            enabled: true,
            mode: "propose",
            interval: "weekly",
            max_prs: 1,
            min_occurrences: 2,
            min_merged_prs: 1,
            scope: ["findings", "checks", "reverts"],
            prose_audit: true,
          },
          last_run_at: "2026-12-07T10:01:20Z",
          last_result: "proposed",
          last_tickets: [],
          last_run: sampleRuns[0],
          running_run: null,
          merged_prs_since: 3,
          open_findings_count: 4,
          new_open_findings: 2,
          open_gardener_tickets: [],
          open_gardener_prs: [],
          pending_proposals: [sampleProposal],
          pending_proposals_count: 1,
        },
        {
          repo: "other-app",
          eligible: false,
          reasons: ["gardener run already in progress"],
          garden: normalizeRepoGarden({ enabled: false, mode: "auto_ticket" }),
          last_run_at: "2026-12-06T10:00:15Z",
          last_result: "noop",
          last_tickets: [],
          last_run: sampleRuns[1],
          running_run: sampleRuns[4],
          merged_prs_since: 0,
          open_findings_count: 0,
          new_open_findings: 0,
          open_gardener_tickets: [],
          open_gardener_prs: [],
          pending_proposals: [],
          pending_proposals_count: 0,
        },
      ],
      proposals: [sampleProposal],
      runs: sampleRuns,
      recurrence: sampleRecurrence,
    };

    const renderWithClient = (node, seed) => {
      const client = createQueryClient();
      clients.push(client);
      seed?.(client);
      return renderToStaticMarkup(createElement(QueryClientProvider, { client }, node));
    };

    // 2. Empty Gardener overview
    const emptyHtml = renderWithClient(createElement(Gardener, { sub: "", projects }), (qc) => {
      qc.setQueryData(queryKeys.gardenerOverview(), {
        global_enabled: true,
        garden: { enabled: true },
        eligible_count: 0,
        pending_proposals_count: 0,
        repos: [],
        proposals: [],
        runs: [],
      });
    });
    assert.match(emptyHtml, /등록된 레포가 없어요/);

    // 3. Populated Gardener overview (global disabled warning + controls + proposals + history)
    const overviewHtml = renderWithClient(createElement(Gardener, { sub: "", projects }), (qc) => {
      qc.setQueryData(queryKeys.gardenerOverview(), sampleOverview);
      qc.setQueryData(queryKeys.gardenerRuns({ limit: 50, offset: 0 }), { runs: sampleRuns, total: sampleRuns.length });
    });
    assert.match(overviewHtml, /전역 정원사/);
    assert.match(overviewHtml, /정기 꺼짐 · 수동 가능/);
    assert.match(overviewHtml, /global\.garden\.enabled/);
    assert.match(overviewHtml, /toothpaste/);
    assert.match(overviewHtml, /other-app/);
    assert.match(overviewHtml, /지금 분석 실행/);
    assert.match(overviewHtml, /\/no-prose 감사/);
    assert.match(overviewHtml, /열린 리뷰 지적 4건/);
    assert.match(overviewHtml, /#projects\/proj-tp\/settings\/toothpaste\/garden/);
    assert.match(overviewHtml, /raw hex 금지 규칙 체크 추가/);
    assert.match(overviewHtml, /티켓 발행/);
    assert.match(overviewHtml, /기각/);
    assert.match(overviewHtml, /제안 생성/);
    assert.match(overviewHtml, /반복 실수 없음/);
    assert.match(overviewHtml, /실패/);
    assert.match(overviewHtml, /TP-260/);

    // 4. Filtered repo subroute (#gardener/toothpaste) and unknown repo notice
    const repoHtml = renderWithClient(createElement(Gardener, { sub: "toothpaste", projects }), (qc) => {
      qc.setQueryData(queryKeys.gardenerOverview(), sampleOverview);
      qc.setQueryData(queryKeys.gardenerRuns({ repo: "toothpaste", limit: 50, offset: 0 }), {
        runs: sampleRuns.filter((r) => r.repo === "toothpaste"),
        total: 3,
      });
    });
    assert.match(repoHtml, /필터: toothpaste/);
    assert.match(repoHtml, /전체 레포 보기/);
    assert.doesNotMatch(repoHtml, /other-app: 반복 실수 없음/);

    const unknownHtml = renderWithClient(createElement(Gardener, { sub: "missing-repo", projects }), (qc) => {
      qc.setQueryData(queryKeys.gardenerOverview(), sampleOverview);
    });
    assert.match(unknownHtml, /설정에 없는 레포예요:.*missing-repo/);

    // 5. GardenerProposals directly with pending, approved, dismissed
    const proposalsHtml = renderWithClient(
      createElement(GardenerProposals, {
        proposals: [
          sampleProposal,
          {
            ...sampleProposal,
            id: 12,
            status: "approved",
            ticket_key: "TP-270",
            ticket_url: "https://github.com/example/toothpaste/issues/270",
            decided_at: "2026-12-07T10:30:00Z",
            decided_by: "owner",
          },
          {
            ...sampleProposal,
            id: 13,
            status: "dismissed",
            dismiss_reason: "중복 제안",
            decided_at: "2026-12-07T10:40:00Z",
            decided_by: "owner",
          },
        ],
        repos: ["toothpaste"],
        repoFilter: "",
        onRepoFilterChange: () => {},
        onChanged: async () => {},
      }),
    );
    assert.match(proposalsHtml, /승인 대기 1/);
    assert.match(proposalsHtml, /발행됨 1/);
    assert.match(proposalsHtml, /기각됨 1/);
    assert.match(proposalsHtml, /근거 PR 3건/);
    assert.match(proposalsHtml, /지적 3건/);
    assert.match(proposalsHtml, /경계\/검증/);

    // 5b. GardenerRecurrence directly (empty, full, and repo-filtered)
    const recurrenceEmptyHtml = renderWithClient(
      createElement(GardenerRecurrence, {
        recurrence: summarizeRecurrence([], 30),
        repoFilter: "",
      }),
    );
    assert.match(recurrenceEmptyHtml, /재발률 추적/);
    assert.match(recurrenceEmptyHtml, /아직 완료된 정원사 티켓이 없어/);

    const recurrenceFullHtml = renderWithClient(
      createElement(GardenerRecurrence, {
        recurrence: sampleRecurrence,
        repoFilter: "",
      }),
    );
    assert.match(recurrenceFullHtml, /완료된 정원사 티켓/);
    assert.match(recurrenceFullHtml, /3건/);
    assert.match(recurrenceFullHtml, /TP-270/);
    assert.match(recurrenceFullHtml, /TP-280/);
    assert.match(recurrenceFullHtml, /OTH-14/);
    assert.match(recurrenceFullHtml, /제안 #12/);
    assert.match(recurrenceFullHtml, /자동 발행/);
    assert.doesNotMatch(recurrenceFullHtml, /#null/);
    assert.match(recurrenceFullHtml, /개선됨/);
    assert.match(recurrenceFullHtml, /재발 없음/);

    const recurrenceFilteredHtml = renderWithClient(
      createElement(GardenerRecurrence, {
        recurrence: sampleRecurrence,
        repoFilter: "toothpaste",
      }),
    );
    assert.match(recurrenceFilteredHtml, /TP-270/);
    assert.match(recurrenceFilteredHtml, /TP-280/);
    assert.doesNotMatch(recurrenceFilteredHtml, /OTH-14/);

    // 6. GardenerHistory directly
    const historyHtml = renderWithClient(
      createElement(GardenerHistory, {
        repos: ["toothpaste", "other-app"],
        repoFilter: "",
        onRepoFilterChange: () => {},
        proposals: [sampleProposal],
        initialRuns: sampleRuns,
        onSelectProposal: () => {},
      }),
      (qc) => {
        qc.setQueryData(queryKeys.gardenerRuns({ limit: 50, offset: 0 }), { runs: sampleRuns, total: sampleRuns.length });
      },
    );
    assert.match(historyHtml, /실행 중/);
    assert.match(historyHtml, /제안 생성/);
    assert.match(historyHtml, /티켓 발행/);
    assert.match(historyHtml, /반복 실수 없음/);
    assert.match(historyHtml, /실패/);
    assert.match(historyHtml, /제안 #11/);

    // 7. GardenerFindings directly
    const findingsHtml = renderWithClient(
      createElement(GardenerFindings, {
        repos: ["toothpaste"],
        repoFilter: "toothpaste",
        onRepoFilterChange: () => {},
        onChanged: async () => {},
      }),
      (qc) => {
        qc.setQueryData(
          queryKeys.gardenerFindings({ repo: "toothpaste", status: "open", limit: 200 }),
          {
            findings: [
              {
                id: 101,
                review_id: 5,
                repo: "toothpaste",
                pr_url: "https://github.com/example/toothpaste/pull/260",
                head_sha: "abc1234",
                category: "boundary",
                path: "web/src/views/Gardener.tsx",
                symbol: "Gardener",
                summary: "null 입력 검증 누락",
                rule_candidate: "boundary helper 테스트 추가",
                status: "open",
                encoded_by: null,
                created_at: "2026-12-07T09:00:00Z",
              },
            ],
            summary: [
              {
                category: "boundary",
                path: "web/src/views/Gardener.tsx",
                symbol: "Gardener",
                pr_urls: ["https://github.com/example/toothpaste/pull/259", "https://github.com/example/toothpaste/pull/260"],
                pr_count: 2,
                finding_ids: [100, 101],
                finding_count: 2,
                summaries: ["null 입력 검증 누락"],
                rule_candidates: ["boundary helper 테스트 추가"],
                first_seen: "2026-12-06T09:00:00Z",
                last_seen: "2026-12-07T09:00:00Z",
              },
            ],
            counts: { open: 1, encoded: 2, wontfix: 1, total: 4 },
          },
        );
      },
    );
    assert.match(findingsHtml, /열림 1/);
    assert.match(findingsHtml, /강제됨 2/);
    assert.match(findingsHtml, /무시 1/);
    assert.match(findingsHtml, /반복 지적 후보/);
    assert.match(findingsHtml, /null 입력 검증 누락/);
    assert.match(findingsHtml, /무시 \(wontfix\)/);
  } finally {
    for (const client of clients) client.clear();
    await vite.close();
  }
});
