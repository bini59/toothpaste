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
  } finally {
    await vite.close();
  }
});
