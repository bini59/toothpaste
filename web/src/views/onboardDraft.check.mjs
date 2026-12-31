import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { QueryClientProvider } from "@tanstack/react-query";
import { createServer } from "vite";

test("onboardDraft validation, repo partitioning, AI draft protection, and Onboard SSR", async () => {
  const vite = await createServer({
    appType: "custom",
    optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, ws: false, watch: null },
  });
  let qc1;
  let qc2;
  try {
    const {
      buildCreateRepoPayload,
      canonicalDraftKey,
      createRepoSpecKey,
      createRepoSpecToForm,
      diffProjectDrafts,
      emptyCreateRepoForm,
      extractOwnerSuggestions,
      joinClonePath,
      mergeNotionFilters,
      normalizeRole,
      partitionAiDraftFields,
      partitionDraftRepos,
      reconcileDraftAddedRepos,
      resolveClonePreviewBadge,
      resolveDraftCreateRepoSpec,
      resolveDraftDefaultRepo,
      validateCreateRepoDescription,
      validateCreateRepoName,
      validateCreateRepoOwner,
    } = await vite.ssrLoadModule("/src/views/onboardDraft.ts");

    // 1. Create repo defaults (private: true, initReadme: false)
    assert.deepEqual(emptyCreateRepoForm(), {
      owner: "",
      name: "",
      description: "",
      isPrivate: true,
      initReadme: false,
    });
    assert.deepEqual(createRepoSpecToForm({ name: "my-app", owner: " example ", description: " demo " }), {
      owner: "example",
      name: "my-app",
      description: "demo",
      isPrivate: true,
      initReadme: false,
    });
    assert.equal(createRepoSpecToForm({ name: "pub", private: false, init_readme: true }).isPrivate, false);
    assert.equal(createRepoSpecToForm({ name: "pub", private: false, init_readme: true }).initReadme, true);

    // 2. Validation mirrors ticket_pilot/onboard.py
    assert.equal(validateCreateRepoName("my-repo_1.0", ["other"]), "");
    assert.ok(validateCreateRepoName("", []));
    assert.ok(validateCreateRepoName("-bad", []));
    assert.ok(validateCreateRepoName("..", []));
    assert.ok(validateCreateRepoName("foo.git", []));
    assert.ok(validateCreateRepoName("a".repeat(101), []));
    assert.ok(validateCreateRepoName("taken", ["taken"]));

    assert.equal(validateCreateRepoOwner(""), "");
    assert.equal(validateCreateRepoOwner("example"), "");
    assert.equal(validateCreateRepoOwner("my-org-1"), "");
    assert.ok(validateCreateRepoOwner("-bad"));
    assert.ok(validateCreateRepoOwner("bad-"));
    assert.ok(validateCreateRepoOwner("bad/owner"));

    assert.equal(validateCreateRepoDescription(""), "");
    assert.equal(validateCreateRepoDescription("간단한 설명"), "");
    assert.ok(validateCreateRepoDescription("a".repeat(351)));
    assert.ok(validateCreateRepoDescription("line1\nline2"));

    // 3. Payload builder
    const ok = buildCreateRepoPayload(
      { owner: " example ", name: " new-app ", description: " hello ", isPrivate: true, initReadme: false },
      ["existing"],
    );
    assert.deepEqual(ok, {
      ok: true,
      payload: {
        owner: "example",
        name: "new-app",
        description: "hello",
        private: true,
        init_readme: false,
      },
    });
    const personal = buildCreateRepoPayload(
      { owner: "   ", name: "solo-app", description: "", isPrivate: false, initReadme: true },
      [],
    );
    assert.deepEqual(personal, {
      ok: true,
      payload: {
        name: "solo-app",
        private: false,
        init_readme: true,
      },
    });
    assert.equal(buildCreateRepoPayload({ owner: "", name: "existing", description: "", isPrivate: true, initReadme: false }, ["existing"]).ok, false);

    assert.equal(joinClonePath("/tmp/repos/", "my-app"), "/tmp/repos/my-app");
    assert.equal(joinClonePath("~/tp-work/repos", ""), "~/tp-work/repos/<레포 이름>");
    assert.equal(joinClonePath("", "demo"), "~/tp-work/repos/demo");

    assert.equal(
      resolveClonePreviewBadge({
        mode: "existing",
        previewPath: "/r/a",
        canCheck: false,
        previewChecking: false,
        previewCheck: null,
      }),
      null,
    );
    assert.deepEqual(
      resolveClonePreviewBadge({
        mode: "existing",
        previewPath: "/r/a",
        canCheck: true,
        previewChecking: false,
        previewCheck: { path: "/r/a", exists: true },
      }),
      { label: "기존 폴더 재사용", status: "info" },
    );
    assert.deepEqual(
      resolveClonePreviewBadge({
        mode: "existing",
        previewPath: "/r/a",
        canCheck: true,
        previewChecking: false,
        previewCheck: { path: "/r/a", exists: false },
      }),
      { label: "신규 클론", status: "success" },
    );
    assert.deepEqual(
      resolveClonePreviewBadge({
        mode: "create",
        previewPath: "/r/a",
        canCheck: true,
        previewChecking: false,
        previewCheck: { path: "/r/a", exists: true },
      }),
      { label: "기존 폴더 있음", status: "warning" },
    );
    assert.deepEqual(
      resolveClonePreviewBadge({
        mode: "existing",
        previewPath: "/r/a",
        canCheck: false,
        previewChecking: false,
        previewCheck: { path: "/r/a", exists: true },
        jobStatus: "done",
      }),
      { label: "신규 클론", status: "success" },
    );
    assert.equal(
      resolveClonePreviewBadge({
        mode: "existing",
        previewPath: "/r/a",
        canCheck: false,
        previewChecking: false,
        previewCheck: { path: "/r/a", exists: true },
        jobStatus: "error",
      }),
      null,
    );

    // 4. Owner suggestions extraction
    assert.deepEqual(
      extractOwnerSuggestions([
        { full_name: "acme/web", description: null, default_branch: "main" },
        { full_name: "example/app", description: null, default_branch: "main" },
        { full_name: "Acme/api", description: null, default_branch: "main" },
      ]),
      ["acme", "example"],
    );

    // 5. Role normalization & Notion merge
    assert.equal(normalizeRole("BE"), "be");
    assert.equal(normalizeRole("backend"), "be");
    assert.equal(normalizeRole("frontend"), "fe");
    assert.equal(normalizeRole("unknown"), "app");
    assert.deepEqual(
      mergeNotionFilters(
        { connection_id: "c1", data_source_id: "d1", assignee: "me", stage_statuses: { done: "Done" } },
        { people_property: "Assignee", stage_statuses: { in_progress: "Doing" } },
      ),
      {
        connection_id: "c1",
        data_source_id: "d1",
        assignee: "me",
        people_property: "Assignee",
        stage_statuses: { done: "Done", in_progress: "Doing" },
      },
    );

    // 6. Partition draft repos into registered, suggested existing, and nested create_repo (TOOTHPASTE-544 schema)
    const configured = {
      "toothpaste": { path: "/repos/toothpaste", github: "bini59/toothpaste", description: "tp" },
      "web-app": { path: "/repos/web", github: "acme/web", description: null },
    };
    const partitioned = partitionDraftRepos(
      [
        { repo: "toothpaste", role: "backend", default: true },
        { github: "ACME/WEB", role: "frontend" },
        { github: "example/new-service", role: "admin", description: "svc" },
        { github: "example/new-service", role: "app" }, // deduped
        {
          repo: "new-api",
          role: "backend",
          default: false,
          description: "New API",
          create_repo: { owner: "example", name: "new-api", private: true },
        },
        {
          repo: "new-api-dup",
          role: "app",
          create_repo: { owner: "EXAMPLE", name: "new-api", private: true },
        }, // deduped
      ],
      configured,
    );
    assert.equal(partitioned.registered.length, 2);
    assert.equal(partitioned.registered[0].name, "toothpaste");
    assert.equal(partitioned.registered[0].role, "be");
    assert.equal(partitioned.registered[0].isDefault, true);
    assert.equal(partitioned.registered[1].name, "web-app");
    assert.equal(partitioned.registered[1].role, "fe");
    assert.equal(partitioned.suggested.length, 1);
    assert.equal(partitioned.suggested[0].github, "example/new-service");
    assert.equal(partitioned.suggested[0].role, "admin");
    assert.equal(partitioned.createRepos.length, 1);
    assert.equal(partitioned.createRepos[0].github, "example/new-api");
    assert.equal(partitioned.createRepos[0].role, "be");
    assert.equal(partitioned.createRepos[0].spec.description, "New API");
    assert.equal(partitioned.createRepos[0].spec.private, true);

    // 7. Canonical key & diffing & dirty-field conflict protection
    const d1 = { name: "Alpha", id: "alpha", source: "github" };
    const d1Copy = { source: "github", id: "alpha", name: "Alpha" };
    assert.equal(canonicalDraftKey(d1), canonicalDraftKey(d1Copy));
    assert.deepEqual(diffProjectDrafts(d1, d1Copy), []);
    assert.deepEqual(diffProjectDrafts(null, { name: "Alpha", source: "github", asana_gid: "" }), ["name", "source"]);

    const d2 = {
      name: "Alpha v2",
      id: "alpha",
      source: "asana",
      asana_gid: "12345",
      create_repo: { name: "alpha-repo", private: true },
    };
    const changed = diffProjectDrafts(d1, d2);
    assert.deepEqual(changed, ["name", "source", "asanaGid", "createRepo"]);

    const dirty = new Set(["name", "createRepo"]);
    assert.deepEqual(partitionAiDraftFields(changed, dirty), {
      safe: ["source", "asanaGid"],
      conflicts: ["name", "createRepo"],
    });

    // 7b. Resync helpers for AI updates to nested repos[].create_repo & registered repos
    const nestedDraftV1 = {
      name: "Demo",
      repos: [
        { repo: "toothpaste", role: "fe", default: true },
        { repo: "api", role: "be", create_repo: { owner: "example", name: "api-v1", private: true } },
      ],
    };
    const nestedDraftV2 = {
      name: "Demo",
      repos: [
        { repo: "web-app", role: "be", default: true },
        { repo: "toothpaste", role: "admin" },
        { repo: "api", role: "be", create_repo: { owner: "example", name: "api-v2", private: false } },
      ],
    };
    const nestedDraftRemoved = {
      name: "Demo",
      repos: [{ repo: "web-app", role: "fe", default: true }],
    };

    const specV1 = resolveDraftCreateRepoSpec(nestedDraftV1, configured);
    const specV2 = resolveDraftCreateRepoSpec(nestedDraftV2, configured);
    assert.equal(specV1?.name, "api-v1");
    assert.equal(specV1?.private, true);
    assert.equal(specV2?.name, "api-v2");
    assert.equal(specV2?.private, false);
    assert.notEqual(createRepoSpecKey(specV1), createRepoSpecKey(specV2));
    assert.equal(resolveDraftCreateRepoSpec(nestedDraftRemoved, configured), null);
    assert.equal(createRepoSpecKey(null), "null");
    assert.equal(
      resolveDraftCreateRepoSpec({ name: "Top", create_repo: { name: "top-repo" }, repos: nestedDraftV1.repos }, configured)?.name,
      "top-repo",
    );

    const p1 = partitionDraftRepos(nestedDraftV1.repos, configured);
    const p2 = partitionDraftRepos(nestedDraftV2.repos, configured);
    const pRemoved = partitionDraftRepos(nestedDraftRemoved.repos, configured);
    const pEmpty = partitionDraftRepos([], configured);

    const addedV1 = reconcileDraftAddedRepos([], p1.registered, new Set(), false);
    assert.deepEqual(addedV1.map((r) => [r.name, r.role, Boolean(r.registered)]), [["toothpaste", "fe", true]]);
    assert.equal(resolveDraftDefaultRepo("", addedV1, p1.registered, null, false), "toothpaste");

    // Replacing registered repos drops removed ones, updates roles, adds new ones, and keeps non-registered local repos
    const withLocal = [
      ...addedV1,
      { name: "local-created", github: "example/local-created", description: "", path: "/tmp/local", role: "app" },
    ];
    const addedV2 = reconcileDraftAddedRepos(withLocal, p2.registered, new Set(), true);
    assert.deepEqual(
      addedV2.map((r) => [r.name, r.role, Boolean(r.registered)]),
      [
        ["local-created", "app", false],
        ["web-app", "be", true],
        ["toothpaste", "admin", true],
      ],
    );
    assert.equal(resolveDraftDefaultRepo("toothpaste", addedV2, p2.registered, null, true), "web-app");

    // Replacing with an existing project skips repos already in the project and keeps old default if not overridden
    const addedExisting = reconcileDraftAddedRepos(addedV1, p2.registered, new Set(["toothpaste"]), true);
    assert.deepEqual(addedExisting.map((r) => r.name), ["web-app"]);
    assert.equal(
      resolveDraftDefaultRepo("old-main", addedExisting, [{ ...p2.registered[0], isDefault: false }], { repos: [{ repo: "old-main" }], oldDflt: "old-main" }, true),
      "old-main",
    );

    // Clearing repos removes AI-registered repos and clears dangling default
    const addedCleared = reconcileDraftAddedRepos(addedV1, pEmpty.registered, new Set(), true);
    assert.deepEqual(addedCleared, []);
    assert.equal(resolveDraftDefaultRepo("toothpaste", addedCleared, pEmpty.registered, null, true), "");
    assert.equal(
      resolveDraftDefaultRepo("toothpaste", reconcileDraftAddedRepos(addedV1, pRemoved.registered, new Set(), true), pRemoved.registered, null, true),
      "web-app",
    );

    // 8. SSR rendering of Onboard (page wizard + panel draft with create_repo mode)
    const { Onboard } = await vite.ssrLoadModule("/src/views/Onboard.tsx");
    const { createQueryClient, queryKeys } = await vite.ssrLoadModule("/src/app/query.ts");

    const seedConfig = {
      config: {
        global: { asana_tag: "tp", clone_root: "/tmp/repos" },
        repo: {
          "existing-repo": { path: "/tmp/repos/existing-repo", github: "example/existing-repo", description: "Existing" },
        },
        project: {
          toothpaste: { name: "Toothpaste", source: "github", asana_gid: null, repos: [{ repo: "existing-repo", role: "app", default: true }] },
        },
      },
      read_only: [],
      modes: [],
      merges: [],
      versions: [],
      agents: [],
      agent_efforts: {},
      check_runs: {},
      projects: {},
      imported_at: null,
      backups: { dir: "/tmp", count: 0 },
    };

    qc1 = createQueryClient();
    qc1.setQueryData(queryKeys.config(), seedConfig);
    const pageHtml = renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client: qc1 },
        createElement(Onboard, { onCancel: () => {}, onSaved: () => {} }),
      ),
    );
    assert.ok(pageHtml.includes("<h1"));
    assert.ok(pageHtml.includes("새 프로젝트"));
    assert.ok(pageHtml.includes("취소"));
    assert.ok(pageHtml.includes("새 GitHub 레포 만들기"));
    assert.ok(pageHtml.includes("기존 레포 선택"));
    assert.ok(!pageHtml.includes("AI 초안"));

    qc2 = createQueryClient();
    qc2.setQueryData(queryKeys.config(), seedConfig);
    const panelHtml = renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client: qc2 },
        createElement(Onboard, {
          layout: "panel",
          initialDraft: {
            name: "Demo App",
            id: "demo-app",
            source: "github",
            repos: [{ github: "example/new-ui", role: "fe" }],
            create_repo: {
              owner: "example",
              name: "demo-app-api",
              description: "Backend API",
              private: true,
              role: "be",
              default: true,
            },
          },
          onCancel: () => {},
          onSaved: () => {},
        }),
      ),
    );
    assert.ok(panelHtml.includes("<h2"));
    assert.ok(panelHtml.includes("AI 초안"));
    assert.ok(panelHtml.includes("AI 변경"));
    assert.ok(panelHtml.includes("대화에서 가져온 초안을 채웠어요"));
    assert.ok(panelHtml.includes("닫기"));
    assert.ok(panelHtml.includes('value="Demo App"'));
    assert.ok(panelHtml.includes('value="demo-app"'));
    assert.ok(panelHtml.includes('value="example"'));
    assert.ok(panelHtml.includes('value="demo-app-api"'));
    assert.ok(panelHtml.includes('value="Backend API"'));
    assert.ok(panelHtml.includes("비공개 (private)"));
    assert.ok(panelHtml.includes("새 레포 생성 및 클론 확정"));
    assert.ok(panelHtml.includes("/tmp/repos/demo-app-api"));
    assert.ok(panelHtml.includes("라벨: tp"));
    assert.ok(panelHtml.includes("보드 동기화"));
    assert.ok(panelHtml.includes("배포 시 자동 닫기"));

    // 9. SSR rendering of Onboard with TOOTHPASTE-544 schema (nested repos[].create_repo only, no top-level create_repo)
    const qc3 = createQueryClient();
    qc3.setQueryData(queryKeys.config(), seedConfig);
    try {
      const nestedHtml = renderToStaticMarkup(
        createElement(
          QueryClientProvider,
          { client: qc3 },
          createElement(Onboard, {
            layout: "panel",
            initialDraft: {
              name: "Nested App",
              id: "nested-app",
              source: "github",
              repos: [
                {
                  repo: "nested-api",
                  role: "backend",
                  default: true,
                  create_repo: {
                    owner: "example",
                    name: "nested-api",
                    description: "Nested API",
                    private: false,
                  },
                },
              ],
            },
            onCancel: () => {},
            onSaved: () => {},
          }),
        ),
      );
      assert.ok(nestedHtml.includes('value="nested-api"'));
      assert.ok(nestedHtml.includes('value="Nested API"'));
      assert.ok(nestedHtml.includes("공개(public) 레포로 생성돼요"));
    } finally {
      qc3.clear();
    }
  } finally {
    qc1?.clear();
    qc2?.clear();
    await vite.close();
  }
});
