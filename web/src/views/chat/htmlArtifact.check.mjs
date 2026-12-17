import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";
import {
  ArtifactTooLargeError,
  buildArtifactSrcDoc,
  clampArtifactHeight,
  fetchArtifactSource,
  formatArtifactSize,
  getHtmlArtifactKind,
  HTML_ARTIFACT_DEFAULT_HEIGHT,
  HTML_ARTIFACT_MAX_BYTES,
  HTML_ARTIFACT_MAX_HEIGHT,
  HTML_ARTIFACT_MIN_HEIGHT,
  HTML_ARTIFACT_SANDBOX,
  isArtifactTooLarge,
  isHtmlArtifactAttachment,
} from "./htmlArtifact.ts";

test("artifact classification, sandbox policy, size formatting, and height clamping", () => {
  assert.equal(HTML_ARTIFACT_SANDBOX, "allow-scripts");
  assert.doesNotMatch(
    HTML_ARTIFACT_SANDBOX,
    /allow-same-origin|allow-top-navigation|allow-forms|allow-popups/,
  );

  assert.equal(
    getHtmlArtifactKind({ name: "index.html", type: "application/octet-stream", image: false }),
    "html",
  );
  assert.equal(
    getHtmlArtifactKind({ name: "REPORT.HTM", type: "", image: false }),
    "html",
  );
  assert.equal(
    getHtmlArtifactKind({ name: "diagram.svg", type: "image/svg+xml", image: false }),
    "svg",
  );
  assert.equal(
    getHtmlArtifactKind({ name: "raw", type: "text/html; charset=utf-8", image: false }),
    "html",
  );
  assert.equal(
    getHtmlArtifactKind({ name: "shot.png", type: "image/png", image: true }),
    null,
  );
  assert.equal(
    getHtmlArtifactKind({ name: "notes.txt", type: "text/plain", image: false }),
    null,
  );
  assert.equal(
    isHtmlArtifactAttachment({ name: "index.html", type: "text/html", image: false }),
    true,
  );
  assert.equal(
    isHtmlArtifactAttachment({ name: "notes.txt", type: "text/plain", image: false }),
    false,
  );

  assert.equal(isArtifactTooLarge(HTML_ARTIFACT_MAX_BYTES), false);
  assert.equal(isArtifactTooLarge(HTML_ARTIFACT_MAX_BYTES + 1), true);

  assert.equal(formatArtifactSize(0), "0B");
  assert.equal(formatArtifactSize(512), "512B");
  assert.equal(formatArtifactSize(2048), "2KB");
  assert.equal(formatArtifactSize(2 * 1024 * 1024), "2.0MB");

  assert.equal(clampArtifactHeight(Number.NaN), HTML_ARTIFACT_DEFAULT_HEIGHT);
  assert.equal(clampArtifactHeight(10), HTML_ARTIFACT_MIN_HEIGHT);
  assert.equal(clampArtifactHeight(5000), HTML_ARTIFACT_MAX_HEIGHT);
  assert.equal(clampArtifactHeight(510.6), 511);

  assert.equal(buildArtifactSrcDoc("<h1>Hi</h1>", "html"), "<h1>Hi</h1>");
  const svgDoc = buildArtifactSrcDoc("<svg><text>Hi</text></svg>", "svg");
  assert.match(svgDoc, /<!DOCTYPE html>/);
  assert.match(svgDoc, /<svg><text>Hi<\/text><\/svg>/);
});

test("fetchArtifactSource decodes UTF-8 and enforces HTTP and 5MB size limits", async () => {
  const utf8 = await fetchArtifactSource("/api/chat/file?id=c1&name=index.html", {
    fetchImpl: async (url, init) => {
      assert.equal(url, "/api/chat/file?id=c1&name=index.html");
      assert.equal(init?.credentials, "same-origin");
      return new Response("<h1>한글 리포트</h1>", { status: 200 });
    },
  });
  assert.equal(utf8, "<h1>한글 리포트</h1>");

  await assert.rejects(
    () =>
      fetchArtifactSource("/api/chat/file?id=c1&name=missing.html", {
        fetchImpl: async () => new Response("not found", { status: 404 }),
      }),
    /HTTP 404/,
  );

  await assert.rejects(
    () =>
      fetchArtifactSource("/api/chat/file?id=c1&name=big-header.html", {
        maxBytes: 100,
        fetchImpl: async () =>
          new Response("tiny", { status: 200, headers: { "Content-Length": "101" } }),
      }),
    ArtifactTooLargeError,
  );

  await assert.rejects(
    () =>
      fetchArtifactSource("/api/chat/file?id=c1&name=big-body.html", {
        maxBytes: 4,
        fetchImpl: async () => new Response("12345", { status: 200 }),
      }),
    ArtifactTooLargeError,
  );
});

test("artifact components follow design token, sandbox isolation, and native dialog rules", () => {
  for (const file of ["./htmlArtifact.ts", "./HtmlArtifactCard.tsx", "./HtmlArtifactViewer.tsx"]) {
    const src = readFileSync(new URL(file, import.meta.url), "utf8");
    assert.doesNotMatch(src, /#[0-9a-fA-F]{3,8}\b/, `${file} must not contain raw hex colors`);
    assert.doesNotMatch(
      src,
      /\b(?:bg|text|border|backdrop)-(?:black|white|gray|slate|zinc|neutral|stone|primary|grey)-\d+\/\d+|\b(?:bg|text|border|backdrop)-(?:black|primary|surface)\/\d+/,
      `${file} must not use Tailwind opacity shades`,
    );
    assert.doesNotMatch(src, /allow-same-origin/, `${file} must never include allow-same-origin`);
  }

  const viewerSrc = readFileSync(new URL("./HtmlArtifactViewer.tsx", import.meta.url), "utf8");
  const dialogTag = viewerSrc.match(/<dialog\b[\s\S]*?\n\s*>/)?.[0] ?? "";
  assert.ok(dialogTag, "HtmlArtifactViewer must render native <dialog>");
  const dialogClass = dialogTag.match(/\bclassName="([^"]+)"/)?.[1] ?? "";
  assert.ok(dialogClass, "must set className on <dialog>");
  assert.doesNotMatch(dialogClass, /\bflex\b/, "must not put flex directly on <dialog>");

  for (const file of ["./ArchiveDrawer.tsx", "./HtmlArtifactViewer.tsx", "./ImageViewer.tsx", "./MemoryModal.tsx"]) {
    const src = readFileSync(new URL(file, import.meta.url), "utf8");
    assert.match(
      src,
      /onCancel=\{\(e\) => \{\s*if \(e\.target !== e\.currentTarget\) return;\s*e\.preventDefault\(\);\s*e\.stopPropagation\(\);/,
      `${file} must guard and stopPropagation on dialog onCancel so nested dialogs do not close parent dialogs`,
    );
    assert.match(
      src,
      /onClose=\{\(e\) => \{\s*if \(e\.target !== e\.currentTarget\) return;\s*e\.stopPropagation\(\);/,
      `${file} must guard and stopPropagation on dialog onClose`,
    );
  }
});

test("Messages, HtmlArtifactCard, and HtmlArtifactViewer render expected markup", async () => {
  const root = new URL("../../..", import.meta.url).pathname;
  const vite = await createServer({
    root,
    appType: "custom",
    server: { middlewareMode: true, ws: false, watch: null },
  });
  try {
    const { Messages } = await vite.ssrLoadModule("/src/views/chat/Messages.tsx");
    const { HtmlArtifactCard } = await vite.ssrLoadModule("/src/views/chat/HtmlArtifactCard.tsx");
    const { HtmlArtifactViewer } = await vite.ssrLoadModule("/src/views/chat/HtmlArtifactViewer.tsx");

    const project = {
      id: "demo",
      name: "Demo",
      agent: "claude",
      repo: "demo-repo",
      repos: [{ name: "demo-repo", path_ok: true }],
      path_ok: true,
      unsorted: false,
    };
    const thread = {
      conversation: {
        id: "c1",
        repo: "demo-repo",
        project_id: "demo",
        title: "테스트",
        tool: "claude",
        created_at: "2026-12-03T00:00:00Z",
        updated_at: "2026-12-03T00:00:00Z",
      },
      messages: [
        {
          id: 1,
          role: "assistant",
          text: "인포그래픽입니다.",
          ts: "2026-12-03T00:00:00Z",
          failed: false,
          finished_at: "2026-12-03T00:00:05Z",
          agent: "claude",
          attachments: [
            { name: "shot.png", size: 2048, type: "image/png", image: true, url: "/api/chat/file?id=c1&name=shot.png" },
            { name: "index.html", size: 4096, type: "text/html", image: false, url: "/api/chat/file?id=c1&name=index.html" },
            { name: "diagram.svg", size: 1024, type: "image/svg+xml", image: false, url: "/api/chat/file?id=c1&name=diagram.svg" },
            { name: "log.txt", size: 512, type: "text/plain", image: false, url: "/api/chat/file?id=c1&name=log.txt" },
          ],
        },
      ],
      busy: null,
    };

    const messagesHtml = renderToStaticMarkup(createElement(Messages, { project, thread, sending: null }));
    assert.match(messagesHtml, /<button[^>]+aria-label="shot\.png 크게 보기"/);
    assert.match(messagesHtml, /data-html-artifact-card/);
    assert.match(messagesHtml, /index\.html/);
    assert.match(messagesHtml, /diagram\.svg/);
    assert.doesNotMatch(messagesHtml, /<a[^>]+href="\/api\/chat\/file\?id=c1&amp;name=index\.html"[^>]+target="_blank"/);
    assert.doesNotMatch(messagesHtml, /<a[^>]+href="\/api\/chat\/file\?id=c1&amp;name=diagram\.svg"[^>]+target="_blank"/);
    assert.match(messagesHtml, /<a[^>]+href="\/api\/chat\/file\?id=c1&amp;name=log\.txt"[^>]+target="_blank"/);

    const oversizedHtml = renderToStaticMarkup(
      createElement(HtmlArtifactCard, {
        attachment: {
          name: "huge.html",
          size: 6 * 1024 * 1024,
          type: "text/html",
          image: false,
          url: "/api/chat/file?id=c1&name=huge.html",
        },
      }),
    );
    assert.match(oversizedHtml, /data-artifact-oversized/);
    assert.match(oversizedHtml, /download="huge\.html"/);
    assert.doesNotMatch(oversizedHtml, /<iframe\b/);

    const viewerHtml = renderToStaticMarkup(
      createElement(HtmlArtifactViewer, {
        open: true,
        artifact: {
          name: "index.html",
          size: 120,
          type: "text/html",
          image: false,
          url: "/api/chat/file?id=c1&name=index.html",
        },
        initialSource: "<h1>Report</h1>",
        initialMode: "preview",
        onClose: () => {},
      }),
    );
    assert.match(viewerHtml, /<dialog\b/);
    assert.match(viewerHtml, /data-artifact-viewer-toolbar/);
    assert.match(viewerHtml, /data-artifact-viewer-stage/);
    assert.match(viewerHtml, /<iframe\b[^>]*sandbox="allow-scripts"/);
    assert.match(viewerHtml, /<iframe\b[^>]*referrerpolicy="no-referrer"/i);
    assert.doesNotMatch(viewerHtml, /allow-same-origin/);

    const closedHtml = renderToStaticMarkup(
      createElement(HtmlArtifactViewer, {
        open: false,
        artifact: null,
        onClose: () => {},
      }),
    );
    assert.match(closedHtml, /^<dialog\b[^>]*><\/dialog>$/);
  } finally {
    await vite.close();
  }
});
