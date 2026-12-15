import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { test } from "node:test";
import { createElement } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

globalThis.matchMedia ??= () => ({ matches: false, addEventListener() {} });

const UI_FILES = [
  "src/views/Inbox.tsx",
  "src/views/settings/GlobalSettings.tsx",
  "src/App.tsx",
  "src/app/notifications.ts",
];

const FORBIDDEN_TOKEN_PATTERNS = [
  {
    name: "raw hex",
    re: /(?<![a-zA-Z0-9_/-])#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})(?![0-9a-fA-F_-])/g,
  },
  {
    name: "Tailwind default palette",
    re: /\b(?:bg|text|border|ring|outline|fill|stroke)-(?:gray|slate|zinc|neutral|stone|red|blue|green|yellow|amber|emerald|indigo|violet|purple|pink|rose|sky|cyan|teal|lime|orange)-[0-9]{2,3}\b/g,
  },
  {
    name: "opacity shade",
    re: /\b(?:bg|text|border|ring|outline|fill|stroke)-[a-z0-9-]+\/[0-9]{1,3}\b/g,
  },
];

test("Inbox priority partitioning, browser push threshold, sidebar badge, and SSR views", async () => {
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
      isReviewNotificationKind,
      meetsNotificationPriority,
      partitionInbox,
      resolveNotificationPriority,
      selectBrowserPushAlerts,
      summarizeInboxBadge,
    } = await vite.ssrLoadModule("/src/app/notifications.ts");
    const { createQueryClient, queryKeys } = await vite.ssrLoadModule("/src/app/query.ts");
    const { Inbox } = await vite.ssrLoadModule("/src/views/Inbox.tsx");
    const { GlobalSettings } = await vite.ssrLoadModule("/src/views/settings/GlobalSettings.tsx");

    // 1. Priority resolution (explicit + legacy title inference) & thresholds
    assert.equal(resolveNotificationPriority({ kind: "blocked", title: "TP-1 답변 필요: 확인" }), "urgent");
    assert.equal(resolveNotificationPriority({ kind: "deploy", title: "demo 프로덕션 배포 실패: timeout" }), "urgent");
    assert.equal(resolveNotificationPriority({ kind: "review", title: "TP-2 PR #1 AI 리뷰: 승인" }), "action");
    assert.equal(resolveNotificationPriority({ kind: "review_changes", title: "TP-3 PR #2 AI 리뷰: 막힘" }), "urgent");
    assert.equal(resolveNotificationPriority({ kind: "gardener", title: "[정원사] demo: 승인 대기 제안 1건" }), "action");
    assert.equal(resolveNotificationPriority({ kind: "deploy_done", title: "demo 프로덕션 배포 완료" }), "info");
    assert.equal(resolveNotificationPriority({ kind: "deploy_done", title: "override", priority: "urgent" }), "urgent");

    assert.equal(meetsNotificationPriority("urgent", "action"), true);
    assert.equal(meetsNotificationPriority("action", "action"), true);
    assert.equal(meetsNotificationPriority("info", "action"), false);
    assert.equal(meetsNotificationPriority("action", "urgent"), false);
    assert.equal(meetsNotificationPriority("info", "info"), true);

    assert.equal(isReviewNotificationKind("review"), true);
    assert.equal(isReviewNotificationKind("review_approved"), true);
    assert.equal(isReviewNotificationKind("review_changes"), true);
    assert.equal(isReviewNotificationKind("blocked"), false);

    // 2. Browser push selection filters by minPriority while advancing watermark past info alerts
    const sampleAlerts = [
      {
        id: 10,
        ts: "2026-12-08T10:00:00Z",
        kind: "deploy_done",
        priority: "info",
        ticket_gid: null,
        title: "demo 프로덕션 배포 완료: TP-10",
        body: "",
        href: "#release",
        ticket_key: null,
        ticket_url: null,
      },
      {
        id: 11,
        ts: "2026-12-08T10:05:00Z",
        kind: "review_approved",
        priority: "action",
        ticket_gid: "t11",
        title: "TP-11 PR #4 AI 리뷰: 승인",
        body: "LGTM",
        href: "#projects/demo/board",
        pr_url: "https://github.com/example/toothpaste/pull/4",
        ticket_key: "TP-11",
        ticket_url: "https://github.com/example/toothpaste/issues/11",
      },
      {
        id: 12,
        ts: "2026-12-08T10:01:00Z",
        kind: "blocked",
        priority: "urgent",
        ticket_gid: "t12",
        title: "TP-12 답변 필요: 스키마 선택",
        body: "옵션 A/B 중 선택해 주세요",
        href: "#projects/demo/blocked/t12",
        ticket_key: "TP-12",
        ticket_url: "https://github.com/example/toothpaste/issues/12",
      },
    ];

    const pushDefault = selectBrowserPushAlerts(sampleAlerts, 9, "action");
    assert.equal(pushDefault.nextSeenId, 12);
    assert.deepEqual(
      pushDefault.toPush.map((a) => a.id),
      [11, 12],
    );

    const pushUrgent = selectBrowserPushAlerts(sampleAlerts, 9, "urgent");
    assert.equal(pushUrgent.nextSeenId, 12);
    assert.deepEqual(
      pushUrgent.toPush.map((a) => a.id),
      [12],
    );

    const pushAll = selectBrowserPushAlerts(sampleAlerts, 9, "info");
    assert.deepEqual(
      pushAll.toPush.map((a) => a.id),
      [10, 11, 12],
    );

    // 3. Sidebar badge summary excludes info noise
    const infoOnlyBadge = summarizeInboxBadge(
      [{ unread: 0 }],
      { total: 3, urgent: 0, action: 0, info: 3, actionable: 0 },
      3,
    );
    assert.equal(infoOnlyBadge.count, 0);
    assert.equal(infoOnlyBadge.label, "수신함");
    assert.equal(infoOnlyBadge.status, "참고 3");

    const mixedBadge = summarizeInboxBadge(
      [{ unread: 2 }, { unread: 1 }],
      { total: 5, urgent: 1, action: 1, info: 3, actionable: 2 },
      5,
    );
    assert.equal(mixedBadge.count, 5); // 2 + 1 chats + 1 urgent + 1 action (excludes 3 info)
    assert.equal(mixedBadge.label, "수신함 · 5");
    assert.equal(mixedBadge.status, "긴급 1 · 조치 1 · 채팅 3 · 참고 3");

    // 4. Inbox partitioning: urgent sorts ahead of newer action; info stays isolated; filters work
    const sampleChats = [
      {
        id: "c1",
        title: "테스트 대화",
        project_id: "demo",
        project: "치약",
        unread: 2,
        last_id: 99,
        preview: "새 답장이 도착했어요",
        failed: false,
        at: "2026-12-08T10:04:00Z",
      },
    ];
    const partAll = partitionInbox(sampleChats, sampleAlerts, { priority: "all", kind: "all" });
    assert.deepEqual(
      partAll.attentionAlerts.map((a) => a.id),
      [12, 11], // urgent #12 (10:01) comes before newer action #11 (10:05)
    );
    assert.deepEqual(
      partAll.infoAlerts.map((a) => a.id),
      [10],
    );
    assert.equal(partAll.chatItems.length, 1);
    assert.equal(partAll.autoExpandInfo, false);

    const partInfo = partitionInbox(sampleChats, sampleAlerts, { priority: "info", kind: "all" });
    assert.equal(partInfo.attentionAlerts.length, 0);
    assert.equal(partInfo.chatItems.length, 0);
    assert.equal(partInfo.infoAlerts.length, 1);
    assert.equal(partInfo.autoExpandInfo, true);

    const partKind = partitionInbox(sampleChats, sampleAlerts, { priority: "all", kind: "deploy_done" });
    assert.equal(partKind.attentionAlerts.length, 0);
    assert.equal(partKind.chatItems.length, 0);
    assert.equal(partKind.infoAlerts.length, 1);
    assert.equal(partKind.autoExpandInfo, true);

    const renderWithClient = (node, seed) => {
      const client = createQueryClient();
      clients.push(client);
      seed?.(client);
      return renderToStaticMarkup(createElement(QueryClientProvider, { client }, node));
    };

    // 5. SSR render: Populated Inbox (urgent -> action, chat, collapsed info, split read-all)
    const populatedHtml = renderWithClient(createElement(Inbox, { onChanged: () => {} }), (qc) => {
      qc.setQueryData(queryKeys.inbox(), {
        items: sampleChats,
        notifications: sampleAlerts,
        notifications_summary: { total: 3, urgent: 1, action: 1, info: 1, actionable: 2 },
        notifications_push_min_priority: "action",
      });
    });
    assert.match(populatedHtml, /지금 봐야 함/);
    assert.match(populatedHtml, /채팅 답장/);
    assert.match(populatedHtml, /참고 알림/);
    assert.match(populatedHtml, /aria-expanded="false"/);
    assert.match(populatedHtml, /참고만 모두 읽음 \(1\)/);
    assert.match(populatedHtml, /모두 읽음/);
    assert.match(populatedHtml, /#settings\/notifications/);
    assert.match(populatedHtml, /긴급 1/);
    assert.match(populatedHtml, /조치 필요 1/);
    assert.match(populatedHtml, /리뷰 승인/);
    assert.match(populatedHtml, /https:\/\/github\.com\/example\/toothpaste\/pull\/4/);
    assert.match(populatedHtml, />티켓</);
    // Info alert body/title is hidden while collapsed by default
    assert.doesNotMatch(populatedHtml, /demo 프로덕션 배포 완료: TP-10/);
    // Urgent (#12, TP-12) appears before newer action (#11, TP-11) in the urgent -> action section
    assert.ok(populatedHtml.indexOf("TP-12") < populatedHtml.indexOf("TP-11 PR #4 AI 리뷰: 승인"));

    // 6. SSR render: Info-only Inbox shows calm notice + collapsed info section
    const infoOnlyHtml = renderWithClient(createElement(Inbox, { onChanged: () => {} }), (qc) => {
      qc.setQueryData(queryKeys.inbox(), {
        items: [],
        notifications: [sampleAlerts[0]],
        notifications_summary: { total: 1, urgent: 0, action: 0, info: 1, actionable: 0 },
        notifications_push_min_priority: "urgent",
      });
    });
    assert.match(infoOnlyHtml, /지금 바로 조치할 알림이나 새 채팅 답장이 없어요/);
    assert.match(infoOnlyHtml, /브라우저 알림: 긴급만/);
    assert.match(infoOnlyHtml, /참고만 모두 읽음 \(1\)/);
    assert.match(infoOnlyHtml, /aria-expanded="false"/);

    // 7. SSR render: Empty Inbox
    const emptyHtml = renderWithClient(createElement(Inbox, { onChanged: () => {} }), (qc) => {
      qc.setQueryData(queryKeys.inbox(), {
        items: [],
        notifications: [],
        notifications_summary: { total: 0, urgent: 0, action: 0, info: 0, actionable: 0 },
        notifications_push_min_priority: "action",
      });
    });
    assert.match(emptyHtml, /안 읽은 답이나 알림이 없어요/);

    // 8. SSR render: GlobalSettings notifications section
    const settingsHtml = renderWithClient(createElement(GlobalSettings, { sub: "notifications", onChanged: () => {} }), (qc) => {
      qc.setQueryData(queryKeys.config(), {
        config: {
          global: {
            max_active_runs: 2,
            agent: "codex",
            agents: {},
            agent_instructions: "",
            worktree_root: "/tmp/wt",
            clone_root: "/tmp/clones",
            branch_prefix: "tp/",
            agent_max_min: 60,
            agent_max_tool_calls: 300,
            agent_max_tokens: 40000000,
            agent_asana_write: true,
            asana_tag: "tp",
            owner_name: "demo",
            theme: "auto",
            review: { max_rework_rounds: 3, max_parallel: 2 },
            check: { timeout_min: 10, max_parallel: 2 },
            release: {
              weekdays: [1, 3, 5],
              at: "14:00",
              window_min: 60,
              timezone: "Asia/Seoul",
              staging_branch: "staging",
              main_branch: "main",
            },
            deploy: { deploy_timeout_min: 20 },
            update: { auto: false, check_min: 360 },
            garden: { enabled: false },
            notifications: { push_min_priority: "action" },
            github_issues: {},
            hidden_projects: {},
          },
          repo: {},
          project: {},
        },
        read_only: [],
        modes: ["direct"],
        merges: ["merge"],
        versions: ["patch"],
        agents: ["codex"],
        agent_efforts: { codex: ["low", "medium", "high"] },
        notification_priorities: ["urgent", "action", "info"],
        check_runs: {},
        projects: {},
        imported_at: null,
        backups: { dir: "/tmp/backups", count: 0 },
      });
    });
    assert.match(settingsHtml, /브라우저 알림 최소 중요도/);
    assert.match(settingsHtml, /notifications\.push_min_priority/);
    assert.match(settingsHtml, /긴급만/);
    assert.match(settingsHtml, /조치 필요 이상 \(기본\)/);
    assert.match(settingsHtml, /모든 알림 \(참고 포함\)/);
  } finally {
    for (const client of clients) client.clear();
    await vite.close();
  }
});
