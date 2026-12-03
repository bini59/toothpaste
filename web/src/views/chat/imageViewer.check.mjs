import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";
import {
  canPanImage,
  clampImageIndex,
  clampPanOffset,
  clampScale,
  computeFitScale,
  minScaleFor,
  stepImageIndex,
  stepZoom,
  VIEWER_MAX_SCALE,
  viewerImagesFromAttachments,
  viewerImagesFromDrafts,
  wheelZoom,
  zoomAroundPoint,
} from "./imageViewerHelpers.ts";

test("computeFitScale fits large images inside the stage and caps small images at 1:1", () => {
  assert.equal(computeFitScale({ width: 0, height: 600 }, { width: 1000, height: 500 }), 1);
  assert.equal(computeFitScale({ width: 800, height: 600 }, { width: 0, height: 500 }), 1);
  assert.equal(computeFitScale({ width: 800, height: 600 }, { width: 300, height: 200 }), 1);
  // (800 - 48) / 1504 = 0.5, (600 - 48) / 1104 = 0.5
  assert.equal(computeFitScale({ width: 800, height: 600 }, { width: 1504, height: 1104 }), 0.5);
  // Never drops below 0.05 floor even for huge images.
  assert.equal(computeFitScale({ width: 100, height: 100 }, { width: 100000, height: 100000 }), 0.05);
});

test("stepZoom, wheelZoom, and clampScale respect min/max bounds", () => {
  const fit = 0.25;
  assert.equal(minScaleFor(0.5), 0.1);
  assert.equal(minScaleFor(0.05), 0.05);
  assert.equal(clampScale(99, fit), VIEWER_MAX_SCALE);
  assert.equal(clampScale(0.01, fit), 0.1);

  assert.equal(stepZoom(1, 1, fit), 1.25);
  assert.equal(stepZoom(1.25, -1, fit), 1);
  assert.equal(stepZoom(VIEWER_MAX_SCALE, 1, fit), VIEWER_MAX_SCALE);

  assert.equal(wheelZoom(1, 0, fit), 1);
  assert.ok(wheelZoom(1, -100, fit) > 1);
  assert.ok(wheelZoom(1, 100, fit) < 1);
  // Large wheel delta is clamped symmetrically.
  assert.equal(wheelZoom(1, -1000, fit), wheelZoom(1, -120, fit));
  assert.equal(wheelZoom(1, 1000, fit), wheelZoom(1, 120, fit));
});

test("clampPanOffset, canPanImage, and zoomAroundPoint keep panning bounded and anchor zoom", () => {
  const stage = { width: 800, height: 600 };
  const natural = { width: 1000, height: 800 };

  assert.equal(canPanImage(stage, null, 2), false);
  assert.equal(canPanImage(stage, natural, 0.5), false);
  assert.equal(canPanImage(stage, natural, 1), true);

  // At scale 1: scaled is 1000x800, maxX = (1000 - 800)/2 = 100, maxY = (800 - 600)/2 = 100
  assert.deepEqual(clampPanOffset({ x: 250, y: -250 }, stage, natural, 1), { x: 100, y: -100 });
  // When smaller than stage, offset clamps to 0.
  assert.deepEqual(clampPanOffset({ x: 50, y: -50 }, stage, natural, 0.5), { x: 0, y: 0 });

  // Zooming around center keeps center offset at 0.
  assert.deepEqual(zoomAroundPoint({ x: 0, y: 0 }, 1, 2, { x: 0, y: 0 }, stage, natural), { x: 0, y: 0 });
  // Zooming from scale 1 to 2 with pointer at (+100, 0) shifts offset toward -100.
  const shifted = zoomAroundPoint({ x: 0, y: 0 }, 1, 2, { x: 100, y: 0 }, stage, natural);
  assert.equal(shifted.x, -100);
  assert.equal(shifted.y, 0);
  assert.deepEqual(zoomAroundPoint({ x: 10, y: 10 }, 0, 2, { x: 50, y: 50 }, stage, natural), { x: 0, y: 0 });
});

test("image index helpers and attachment/draft extraction filter non-images", () => {
  assert.equal(clampImageIndex(-2, 3), 0);
  assert.equal(clampImageIndex(5, 3), 2);
  assert.equal(clampImageIndex(2, 0), 0);
  assert.equal(stepImageIndex(0, -1, 3), 0);
  assert.equal(stepImageIndex(0, 1, 3), 1);
  assert.equal(stepImageIndex(2, 1, 3), 2);

  const att = viewerImagesFromAttachments([
    { image: false, url: "/api/chat/file?id=1&name=a.txt", name: "a.txt", size: 120 },
    { image: true, url: "/api/chat/file?id=1&name=1.png", name: "1.png", size: 512 },
    { image: true, url: "/api/chat/file?id=1&name=2.png", name: "2.png", size: 1024 },
  ]);
  assert.equal(att.images.length, 2);
  assert.equal(att.indexByAttachment.get(0), undefined);
  assert.equal(att.indexByAttachment.get(1), 0);
  assert.equal(att.indexByAttachment.get(2), 1);

  const drafts = viewerImagesFromDrafts([
    { url: "blob:1", file: { name: "one.png", size: 100 } },
    { url: null, file: { name: "notes.md", size: 50 } },
    { url: "blob:2", file: { name: "two.png", size: 200 } },
  ]);
  assert.equal(drafts.images.length, 2);
  assert.equal(drafts.indexByDraft.get(0), 0);
  assert.equal(drafts.indexByDraft.get(1), undefined);
  assert.equal(drafts.indexByDraft.get(2), 1);
});

test("ImageViewer.tsx follows design token and native dialog rules", () => {
  const src = readFileSync(new URL("./ImageViewer.tsx", import.meta.url), "utf8");
  assert.doesNotMatch(src, /#[0-9a-fA-F]{3,8}\b/, "must not contain raw hex colors");
  assert.doesNotMatch(src, /\b(?:bg|text|border|backdrop)-(?:black|white|gray|slate|zinc|neutral|stone|primary|grey)-\d+\/\d+|\b(?:bg|text|border|backdrop)-(?:black|primary|surface)\/\d+/, "must not use Tailwind opacity shades");
  const dialogTag = src.match(/<dialog\b[\s\S]*?\n\s*>/)?.[0] ?? "";
  assert.ok(dialogTag, "must render native <dialog>");
  const dialogClass = dialogTag.match(/\bclassName="([^"]+)"/)?.[1] ?? "";
  assert.ok(dialogClass, "must set className on <dialog>");
  assert.doesNotMatch(dialogClass, /\bflex\b/, "must not put flex directly on <dialog>");
});

test("ImageViewer and Messages render expected lightbox and attachment markup", async () => {
  const root = new URL("../../..", import.meta.url).pathname;
  const vite = await createServer({
    root,
    appType: "custom",
    server: { middlewareMode: true, ws: false, watch: null },
  });
  try {
    const { ImageViewer } = await vite.ssrLoadModule("/src/views/chat/ImageViewer.tsx");
    const { Messages } = await vite.ssrLoadModule("/src/views/chat/Messages.tsx");

    const viewerHtml = renderToStaticMarkup(
      createElement(ImageViewer, {
        open: true,
        images: [
          { url: "/api/chat/file?id=c1&name=first.png", name: "first.png" },
          { url: "/api/chat/file?id=c1&name=second.png", name: "second.png" },
        ],
        index: 0,
        onIndexChange: () => {},
        onClose: () => {},
        toolbarSlot: createElement("button", { type: "button", "data-custom-tool": "draw" }, "그리기"),
        stageOverlay: createElement("div", { "data-custom-overlay": "canvas" }),
        footerSlot: createElement("div", { "data-custom-footer": "memo" }, "메모"),
      }),
    );

    assert.match(viewerHtml, /<dialog\b/);
    assert.match(viewerHtml, /data-viewer-toolbar/);
    assert.match(viewerHtml, /data-viewer-stage/);
    assert.match(viewerHtml, /data-viewer-footer/);
    assert.match(viewerHtml, /first\.png/);
    assert.match(viewerHtml, /1 \/ 2/);
    assert.match(viewerHtml, /aria-label="축소"/);
    assert.match(viewerHtml, /aria-label="확대"/);
    assert.match(viewerHtml, /aria-label="1:1 실제 크기"/);
    assert.match(viewerHtml, /target="_blank"/);
    assert.match(viewerHtml, /download="first\.png"/);
    assert.match(viewerHtml, /aria-label="이전 이미지"/);
    assert.match(viewerHtml, /aria-label="다음 이미지"/);
    assert.match(viewerHtml, /data-custom-tool="draw"/);
    assert.match(viewerHtml, /data-custom-overlay="canvas"/);
    assert.match(viewerHtml, /data-custom-footer="memo"/);

    const closedHtml = renderToStaticMarkup(
      createElement(ImageViewer, {
        open: false,
        images: [{ url: "/api/chat/file?id=c1&name=first.png", name: "first.png" }],
        index: 0,
        onIndexChange: () => {},
        onClose: () => {},
      }),
    );
    assert.match(closedHtml, /^<dialog\b[^>]*><\/dialog>$/);

    const project = {
      id: "demo",
      name: "Demo",
      agent: "codex",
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
        tool: "codex",
        created_at: "2026-12-03T00:00:00Z",
        updated_at: "2026-12-03T00:00:00Z",
      },
      messages: [
        {
          id: 1,
          role: "assistant",
          text: "확인해 주세요.",
          ts: "2026-12-03T00:00:00Z",
          failed: false,
          finished_at: "2026-12-03T00:00:05Z",
          agent: "codex",
          attachments: [
            { name: "shot.png", size: 2048, type: "image/png", image: true, url: "/api/chat/file?id=c1&name=shot.png" },
            { name: "shot2.png", size: 4096, type: "image/png", image: true, url: "/api/chat/file?id=c1&name=shot2.png" },
            { name: "log.txt", size: 1024, type: "text/plain", image: false, url: "/api/chat/file?id=c1&name=log.txt" },
          ],
        },
      ],
      busy: null,
    };

    const messagesHtml = renderToStaticMarkup(
      createElement(Messages, { project, thread, sending: null }),
    );
    assert.match(messagesHtml, /<button[^>]+aria-label="shot\.png 크게 보기"/);
    assert.match(messagesHtml, /<button[^>]+aria-label="shot2\.png 크게 보기"/);
    assert.doesNotMatch(messagesHtml, /<a[^>]+href="\/api\/chat\/file\?id=c1&amp;name=shot\.png"/);
    assert.doesNotMatch(messagesHtml, /<a[^>]+href="\/api\/chat\/file\?id=c1&amp;name=shot2\.png"/);
    assert.match(messagesHtml, /<a[^>]+href="\/api\/chat\/file\?id=c1&amp;name=log\.txt"[^>]+target="_blank"/);
  } finally {
    await vite.close();
  }
});
