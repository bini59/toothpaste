import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";

test("releaseHelpers compute SemVer previews and Release view renders bump badges", async () => {
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const { BUMP_OPTIONS, previewNextVersion, releaseBump, supportsVersionBump } = await vite.ssrLoadModule("/src/views/releaseHelpers.ts");
    const { Release } = await vite.ssrLoadModule("/src/views/Release.tsx");

    assert.deepEqual(
      BUMP_OPTIONS.map((o) => o.value),
      ["patch", "minor", "major"],
    );
    assert.equal(supportsVersionBump({ prod: { branch: "main", release: true }, staging: null, via: null, target: "main", merge: "merge", modes: ["all"], train: false }), true);
    assert.equal(supportsVersionBump({ prod: { branch: "main" }, staging: null, via: null, target: "main", merge: "merge", modes: ["direct"], train: false, version: "npm-patch" }), true);
    assert.equal(supportsVersionBump({ prod: { branch: "main", workflow: "deploy.yml" }, staging: null, via: null, target: "main", merge: "merge", modes: ["direct"], train: false }), false);

    assert.equal(previewNextVersion("v0.5.49", "patch"), "v0.5.50");
    assert.equal(previewNextVersion("v0.5.49", "minor"), "v0.6.0");
    assert.equal(previewNextVersion("v0.5.49", "major"), "v1.0.0");
    assert.equal(previewNextVersion("1.2.3", "minor"), "1.3.0");
    assert.equal(previewNextVersion("not-a-tag", "patch"), null);
    assert.equal(previewNextVersion(null, "patch"), null);

    assert.equal(releaseBump({ bump: "minor", state_json: null }), "minor");
    assert.equal(releaseBump({ bump: null, state_json: '{"bump":"major"}' }), "major");
    assert.equal(releaseBump({ bump: null, state_json: "{bad" }), null);

    const state = {
      meta: {
        last_sync: null,
        last_scan: null,
        settings: { asana_tag: "tp", release: { at: "10:00" } },
        release_hold: false,
        next_release_at: "2026-12-16T10:00:00+09:00",
        rules: {
          tp: {
            staging: { branch: "staging" },
            prod: { branch: "main", release: true },
            via: null,
            target: "main",
            merge: "merge",
            modes: ["staging", "all"],
            train: false,
          },
        },
        modes: {
          staging: "티켓 → staging",
          direct: "티켓 → prod (staging 건너뜀)",
          promote: "staging의 PR → prod",
          all: "staging 전체 → prod",
          preview: "티켓 → 프리뷰",
        },
        last_diff_scan: null,
        repo_versions: { tp: "v0.5.49" },
        version: { current: "v0.5.49", update: null },
      },
      staging_diffs: [
        {
          repo: "tp",
          github: "bini59/toothpaste",
          prod_branch: "main",
          staging_branch: "staging",
          staging_head: "abc1234",
          ahead: 2,
          hotfixes: 0,
          via_ahead: null,
          pipeline: null,
          verdict: "ready",
          oldest_at: null,
          items_json: "[]",
          error: null,
          checked_at: null,
          note_md: null,
          note_level: null,
          note_head: null,
          note_at: null,
        },
      ],
      tickets: [],
      runs: [],
      prs: [],
      staged_pr_urls: {},
      repos: [],
      project_map: [],
      releases: [
        {
          id: 10,
          day: "2026-12-15",
          repo: "tp",
          github: "bini59/toothpaste",
          status: "running",
          mode: "all",
          ticket_gid: null,
          step: "staging → main 머지",
          version: null,
          bump: "minor",
          state_json: '{"bump":"minor"}',
          requested_at: "2026-12-15T05:00:00Z",
          reason: null,
          prs_json: "[]",
          release_pr_url: "https://github.com/bini59/toothpaste/pull/999",
          merge_sha: null,
          started_at: "2026-12-15T05:00:00Z",
          merged_at: null,
          finished_at: null,
        },
        {
          id: 9,
          day: "2026-12-14",
          repo: "tp",
          github: "bini59/toothpaste",
          status: "done",
          mode: "all",
          ticket_gid: null,
          step: "완료",
          version: null,
          bump: "major",
          state_json: '{"bump":"major"}',
          requested_at: "2026-12-14T05:00:00Z",
          reason: null,
          prs_json: "[]",
          release_pr_url: "https://github.com/bini59/toothpaste/pull/998",
          merge_sha: "deadbeef",
          started_at: "2026-12-14T05:00:00Z",
          merged_at: "2026-12-14T05:10:00Z",
          finished_at: "2026-12-14T05:20:00Z",
        },
      ],
      dev_servers: [],
    };

    const html = renderToStaticMarkup(
      createElement(Release, {
        s: state,
        onHold: () => {},
        onDeploy: () => {},
        onCancelDeploy: () => {},
      }),
    );
    assert.match(html, /GitHub Release/);
    assert.match(html, />minor</);
    assert.match(html, />major</);

    const diffState = {
      ...state,
      staging_diffs: [
        {
          repo: "tp",
          github: "bini59/toothpaste",
          prod_branch: "main",
          staging_branch: "staging",
          staging_head: "abc1234",
          ahead: 3,
          hotfixes: 1,
          via_ahead: null,
          pipeline: "green",
          verdict: "ready",
          oldest_at: "2026-12-15T05:00:00Z",
          items_json: JSON.stringify([
            { sha: "1111111", kind: "ticket", key: "TP-1", title: "첫 번째 항목", url: "https://example.com/1", number: 101, live: false },
          ]),
          error: null,
          checked_at: "2026-12-16T00:00:00Z",
          note_md: "SECRET_HOLD_MEMO_BODY",
          note_level: "hold",
          note_head: "abc1234",
          note_at: "2026-12-16T00:00:00Z",
        },
        {
          repo: "api",
          github: "example/api",
          prod_branch: "main",
          staging_branch: "staging",
          staging_head: "def5678",
          ahead: 1,
          hotfixes: 0,
          via_ahead: null,
          pipeline: null,
          verdict: "ready",
          oldest_at: null,
          items_json: "[]",
          error: null,
          checked_at: "2026-12-16T00:00:00Z",
          note_md: "STALE_CHECK_MEMO_BODY",
          note_level: "check",
          note_head: "old9999",
          note_at: "2026-12-15T23:00:00Z",
        },
      ],
    };

    const diffHtml = renderToStaticMarkup(
      createElement(Release, {
        s: diffState,
        onHold: () => {},
        onDeploy: () => {},
        onCancelDeploy: () => {},
      }),
    );
    assert.match(diffHtml, /<th[^>]*>레포<\/th>/);
    assert.match(diffHtml, /<th[^>]*>변경 요약<\/th>/);
    assert.match(diffHtml, /요청 → 5분 내 실행/);
    assert.match(diffHtml, /자동 롤백 없음/);
    assert.doesNotMatch(diffHtml, /레포별 규칙대로 티켓이나 staging을 프로덕션으로 내보내요/);
    assert.match(diffHtml, /AI: 보류/);
    assert.match(diffHtml, /AI 메모는 이전 staging 기준/);
    assert.match(diffHtml, /main\.\.\.staging/);
    assert.match(diffHtml, /커밋 3/);
    assert.match(diffHtml, /티켓 1/);
    assert.match(diffHtml, /PR 0/);
    assert.match(diffHtml, /main 전용 \+1/);
    assert.match(diffHtml, /staging 전체 → prod/);
    assert.match(diffHtml, /aria-expanded="false"/);
    assert.match(diffHtml, /role="switch"/);
    const noTrainSection = diffHtml.slice(diffHtml.indexOf("평일 자동 배포"), diffHtml.indexOf("배포 이력"));
    assert.match(noTrainSection, /대상 레포 없음/);
    assert.doesNotMatch(noTrainSection, /staging → main/);
    assert.doesNotMatch(diffHtml, /staging에 승인 머지된 PR을 평일/);
    assert.doesNotMatch(diffHtml, /SECRET_HOLD_MEMO_BODY/);
    assert.doesNotMatch(diffHtml, /STALE_CHECK_MEMO_BODY/);
    assert.doesNotMatch(diffHtml, /첫 번째 항목/);

    const trainState = {
      ...diffState,
      meta: {
        ...diffState.meta,
        rules: {
          tp: { ...diffState.meta.rules.tp, train: true },
        },
      },
    };
    const trainHtml = renderToStaticMarkup(
      createElement(Release, {
        s: trainState,
        onHold: () => {},
        onDeploy: () => {},
        onCancelDeploy: () => {},
      }),
    );
    const trainSection = trainHtml.slice(trainHtml.indexOf("평일 자동 배포"), trainHtml.indexOf("배포 이력"));
    assert.match(trainSection, /staging → main/);
    assert.match(trainSection, /평일 10:00/);
    assert.match(trainSection, /미승인 커밋 시 중단/);
  } finally {
    await vite.close();
  }
});
