import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { test } from "node:test";
import { createServer } from "vite";
import {
  ANNOTATION_PALETTE,
  annotatedFileName,
  clientToNaturalPoint,
  COMPOSER_MAX_FILE,
  COMPOSER_MAX_FILES,
  COMPOSER_MAX_TOTAL,
  computeAnnotationMetrics,
  computeArrowGeometry,
  exportAnnotatedPng,
  renderAnnotations,
  shouldIgnoreImeEnter,
  validateAddAttachments,
  validateReplaceAttachment,
} from "./imageAnnotation.ts";
import { viewerImagesFromDrafts } from "./imageViewerHelpers.ts";

test("clientToNaturalPoint maps zoomed/panned rect coordinates into clamped natural coordinates", () => {
  const natural = { width: 1200, height: 800 };

  // 0.5x zoomed-out rect (600x400) shifted to (100, 50)
  assert.deepEqual(
    clientToNaturalPoint(400, 250, { left: 100, top: 50, width: 600, height: 400 }, natural),
    { x: 600, y: 400 },
  );

  // 0.25x zoomed-out rect (300x200)
  assert.deepEqual(
    clientToNaturalPoint(150, 100, { left: 0, top: 0, width: 300, height: 200 }, natural),
    { x: 600, y: 400 },
  );

  // 1x rect
  assert.deepEqual(
    clientToNaturalPoint(321, 654, { left: 0, top: 0, width: 1200, height: 800 }, natural),
    { x: 321, y: 654 },
  );

  // 2x zoomed-in & panned rect (2400x1600 at left=-300, top=-200)
  assert.deepEqual(
    clientToNaturalPoint(900, 600, { left: -300, top: -200, width: 2400, height: 1600 }, natural),
    { x: 600, y: 400 },
  );

  // 4x zoomed-in rect (4800x3200)
  assert.deepEqual(
    clientToNaturalPoint(1200, 800, { left: 0, top: 0, width: 4800, height: 3200 }, natural),
    { x: 300, y: 200 },
  );

  // Out-of-bounds clamping and empty rect guard
  assert.deepEqual(
    clientToNaturalPoint(-50, 9999, { left: 0, top: 0, width: 600, height: 400 }, natural),
    { x: 0, y: 800 },
  );
  assert.deepEqual(
    clientToNaturalPoint(50, 50, { left: 0, top: 0, width: 0, height: 400 }, natural),
    { x: 0, y: 0 },
  );
});

test("annotatedFileName derives <basename>-annotated.png across edge cases", () => {
  assert.equal(annotatedFileName("screenshot.png"), "screenshot-annotated.png");
  assert.equal(annotatedFileName("PHOTO.JPG"), "PHOTO-annotated.png");
  assert.equal(annotatedFileName("archive.tar.webp"), "archive.tar-annotated.png");
  assert.equal(annotatedFileName("clipboard"), "clipboard-annotated.png");
  assert.equal(annotatedFileName("/tmp/path/shot.jpeg"), "shot-annotated.png");
  assert.equal(annotatedFileName("C:\\shots\\capture.png"), "capture-annotated.png");
  assert.equal(annotatedFileName("shot-annotated.png"), "shot-annotated.png");
  assert.equal(annotatedFileName(".png"), "image-annotated.png");
  assert.equal(annotatedFileName(""), "image-annotated.png");
});

test("computeAnnotationMetrics scales strokeWidth, fontSize, and arrowHeadLength with natural size", () => {
  const small = computeAnnotationMetrics("medium", { width: 400, height: 300 });
  const medium = computeAnnotationMetrics("medium", { width: 1000, height: 800 });
  const large = computeAnnotationMetrics("medium", { width: 4000, height: 3000 });

  assert.ok(small.strokeWidth < medium.strokeWidth);
  assert.ok(medium.strokeWidth < large.strokeWidth);
  assert.ok(small.fontSize < medium.fontSize);
  assert.ok(medium.fontSize < large.fontSize);

  const thin = computeAnnotationMetrics("thin", { width: 1000, height: 1000 });
  const thick = computeAnnotationMetrics("thick", { width: 1000, height: 1000 });
  assert.ok(thin.strokeWidth < medium.strokeWidth && medium.strokeWidth < thick.strokeWidth);
  assert.ok(thin.arrowHeadLength < medium.arrowHeadLength && medium.arrowHeadLength < thick.arrowHeadLength);
});

test("computeArrowGeometry shortens shaft and clamps arrowhead for short drags", () => {
  const longArrow = computeArrowGeometry({ x: 0, y: 0 }, { x: 100, y: 0 }, 22);
  assert.equal(longArrow.length, 100);
  assert.ok(longArrow.shaftEnd.x < 100 && longArrow.shaftEnd.x > 70);
  assert.equal(Math.round(longArrow.shaftEnd.y), 0);
  assert.ok(longArrow.leftWing.x < 100 && longArrow.rightWing.x < 100);
  assert.ok(longArrow.leftWing.y > 0);
  assert.ok(longArrow.rightWing.y < 0);
  assert.ok(Math.abs(longArrow.leftWing.y + longArrow.rightWing.y) < 0.001);

  const shortArrow = computeArrowGeometry({ x: 0, y: 0 }, { x: 20, y: 0 }, 22);
  assert.equal(shortArrow.length, 20);
  // Head length clamped to 0.45 * length = 9, shaftEnd = 20 - 9 * 0.75 = 13.25
  assert.ok(Math.abs(shortArrow.shaftEnd.x - 13.25) < 0.001);

  const zeroArrow = computeArrowGeometry({ x: 10, y: 20 }, { x: 10, y: 20 }, 22);
  assert.equal(zeroArrow.length, 0);
});

test("shouldIgnoreImeEnter blocks Enter during Korean IME composition", () => {
  assert.equal(shouldIgnoreImeEnter(true, 13, false), true);
  assert.equal(shouldIgnoreImeEnter(false, 229, false), true);
  assert.equal(shouldIgnoreImeEnter(false, 13, true), true);
  assert.equal(shouldIgnoreImeEnter(false, 13, false), false);
});

function createMockCanvasContext() {
  const ops = [];
  return {
    ops,
    fillStyle: "",
    strokeStyle: "",
    lineWidth: 1,
    lineCap: "butt",
    lineJoin: "miter",
    font: "",
    textBaseline: "alphabetic",
    textAlign: "start",
    save() { ops.push(["save"]); },
    restore() { ops.push(["restore"]); },
    beginPath() { ops.push(["beginPath"]); },
    closePath() { ops.push(["closePath"]); },
    moveTo(x, y) { ops.push(["moveTo", x, y]); },
    lineTo(x, y) { ops.push(["lineTo", x, y]); },
    quadraticCurveTo(cpx, cpy, x, y) { ops.push(["quadraticCurveTo", cpx, cpy, x, y]); },
    arc(x, y, r, s, e) { ops.push(["arc", x, y, r, s, e]); },
    stroke() { ops.push(["stroke", this.strokeStyle, this.lineWidth]); },
    fill() { ops.push(["fill", this.fillStyle]); },
    strokeText(t, x, y) { ops.push(["strokeText", t, x, y, this.strokeStyle]); },
    fillText(t, x, y) { ops.push(["fillText", t, x, y, this.fillStyle]); },
  };
}

test("renderAnnotations draws pen (1pt, 2pt, 3+pt), arrow, and multi-line text with theme palette", () => {
  const ctx = createMockCanvasContext();
  const palette = {
    darkMode: false,
    fontFamily: "Plus Jakarta Sans, sans-serif",
    colors: {
      red: "rgb(209, 76, 89)",
      blue: "rgb(0, 139, 197)",
      yellow: "rgb(214, 145, 53)",
      green: "rgb(18, 152, 88)",
      black: "rgb(25, 27, 29)",
      white: "rgb(255, 255, 255)",
    },
  };

  renderAnnotations(
    ctx,
    [
      { kind: "pen", colorId: "red", size: "thin", points: [{ x: 10, y: 20 }] },
      { kind: "pen", colorId: "blue", size: "medium", points: [{ x: 30, y: 40 }, { x: 50, y: 60 }] },
      {
        kind: "pen",
        colorId: "green",
        size: "thick",
        points: [{ x: 10, y: 10 }, { x: 40, y: 20 }, { x: 80, y: 60 }],
      },
      { kind: "arrow", colorId: "yellow", size: "medium", from: { x: 100, y: 100 }, to: { x: 300, y: 100 } },
      { kind: "text", colorId: "black", size: "medium", x: 50, y: 200, text: "첫째 줄\n둘째 줄" },
    ],
    { width: 1000, height: 800 },
    palette,
  );

  assert.equal(ctx.ops[0][0], "save");
  assert.equal(ctx.ops.at(-1)[0], "restore");
  assert.ok(ctx.ops.some((op) => op[0] === "arc" && op[1] === 10 && op[2] === 20));
  assert.ok(ctx.ops.some((op) => op[0] === "lineTo" && op[1] === 50 && op[2] === 60));
  assert.ok(ctx.ops.some((op) => op[0] === "quadraticCurveTo"));
  assert.ok(ctx.ops.some((op) => op[0] === "closePath") && ctx.ops.some((op) => op[0] === "fill" && op[1] === palette.colors.yellow));
  assert.ok(ctx.ops.some((op) => op[0] === "strokeText" && op[1] === "첫째 줄" && op[4] === palette.colors.white));
  assert.ok(ctx.ops.some((op) => op[0] === "fillText" && op[1] === "둘째 줄" && op[4] === palette.colors.black));
  assert.equal(ANNOTATION_PALETTE.length, 6);
});

test("exportAnnotatedPng composites at natural resolution independent of display scale and handles errors", async () => {
  const prevDocument = globalThis.document;
  try {
    const palette = {
      darkMode: false,
      fontFamily: "Plus Jakarta Sans, sans-serif",
      colors: {
        red: "rgb(209, 76, 89)",
        blue: "rgb(0, 139, 197)",
        yellow: "rgb(214, 145, 53)",
        green: "rgb(18, 152, 88)",
        black: "rgb(25, 27, 29)",
        white: "rgb(255, 255, 255)",
      },
    };
    const img = {
      complete: true,
      naturalWidth: 1600,
      naturalHeight: 1200,
      width: 400,
      height: 300,
    };

    const ctx = createMockCanvasContext();
    ctx.drawImage = (source, x, y, w, h) => {
      ctx.ops.push(["drawImage", source === img, x, y, w, h]);
    };

    let createdCanvas = null;
    let blobMode = "ok";
    globalThis.document = {
      createElement(tag) {
        assert.equal(tag, "canvas");
        createdCanvas = {
          width: 0,
          height: 0,
          getContext(type) {
            assert.equal(type, "2d");
            return ctx;
          },
          toBlob(cb, mime) {
            assert.equal(mime, "image/png");
            if (blobMode === "null") cb(null);
            else if (blobMode === "throw") throw new DOMException("tainted", "SecurityError");
            else cb(new Blob(["png-bytes"], { type: "image/png" }));
          },
        };
        return createdCanvas;
      },
    };

    const file = await exportAnnotatedPng(
      img,
      [{ kind: "pen", colorId: "red", size: "medium", points: [{ x: 100, y: 200 }, { x: 300, y: 400 }] }],
      "shot.jpg",
      palette,
    );

    assert.equal(createdCanvas.width, 1600);
    assert.equal(createdCanvas.height, 1200);
    assert.deepEqual(ctx.ops[0], ["drawImage", true, 0, 0, 1600, 1200]);
    assert.equal(ctx.ops[1][0], "save");
    assert.equal(file.name, "shot-annotated.png");
    assert.equal(file.type, "image/png");

    await assert.rejects(
      () => exportAnnotatedPng({ ...img, complete: false }, [], "shot.png", palette),
      /이미지가 아직 로드되지 않았어요/,
    );

    blobMode = "null";
    await assert.rejects(
      () => exportAnnotatedPng(img, [], "shot.png", palette),
      /이미지를 PNG로 저장하지 못했어요/,
    );

    blobMode = "throw";
    await assert.rejects(
      () => exportAnnotatedPng(img, [], "shot.png", palette),
      /이미지를 PNG로 저장하지 못했어요/,
    );
  } finally {
    if (prevDocument === undefined) delete globalThis.document;
    else globalThis.document = prevDocument;
  }
});

test("validateAddAttachments and validateReplaceAttachment enforce Composer limits", () => {
  assert.equal(validateAddAttachments([], [{ name: "too-big.png", size: COMPOSER_MAX_FILE + 1 }]),
    "too-big.png: 파일이 너무 커요 (파일당 20MB까지)");

  const ten = Array.from({ length: COMPOSER_MAX_FILES }, () => 1024);
  assert.equal(validateAddAttachments(ten, [{ name: "11th.png", size: 1024 }]),
    `첨부는 한 번에 ${COMPOSER_MAX_FILES}개까지예요`);

  assert.equal(
    validateAddAttachments([20 * 1024 * 1024, 20 * 1024 * 1024], [{ name: "a.png", size: 6 * 1024 * 1024 }]),
    "첨부가 너무 커요 (한 메시지에 45MB까지)",
  );
  assert.equal(validateAddAttachments([1024], [{ name: "ok.png", size: 2048 }]), null);

  // Replacement subtracts the existing file size at index before checking COMPOSER_MAX_TOTAL
  assert.equal(
    validateReplaceAttachment([15 * 1024 * 1024, 15 * 1024 * 1024, 14 * 1024 * 1024], 2, {
      name: "new.png",
      size: 15 * 1024 * 1024,
    }),
    null,
  );
  assert.equal(
    validateReplaceAttachment([20 * 1024 * 1024, 20 * 1024 * 1024, 1 * 1024 * 1024], 2, {
      name: "over.png",
      size: 6 * 1024 * 1024,
    }),
    "첨부가 너무 커요 (한 메시지에 45MB까지)",
  );
  assert.equal(validateReplaceAttachment([1024], 5, { name: "x.png", size: 10 }), "대상 첨부를 찾을 수 없어요");
  assert.ok(COMPOSER_MAX_TOTAL > COMPOSER_MAX_FILE);
});

test("viewerImagesFromDrafts returns draftIndices mapping mixed non-image drafts cleanly", () => {
  const drafts = viewerImagesFromDrafts([
    { url: null, file: { name: "readme.md", size: 50 } },
    { url: "blob:1", file: { name: "one.png", size: 100 } },
    { url: null, file: { name: "log.txt", size: 75 } },
    { url: "blob:2", file: { name: "two.png", size: 200 } },
  ]);
  assert.deepEqual(drafts.draftIndices, [1, 3]);
  assert.equal(drafts.indexByDraft.get(1), 0);
  assert.equal(drafts.indexByDraft.get(3), 1);
  assert.equal(drafts.images.length, 2);
});

test("chat viewer and annotation files follow design token rules", () => {
  const files = [
    "./AnnotatedImageViewer.tsx",
    "./imageAnnotation.ts",
    "./Composer.tsx",
    "./Messages.tsx",
    "./ChatThread.tsx",
  ];
  for (const rel of files) {
    const src = readFileSync(new URL(rel, import.meta.url), "utf8");
    assert.doesNotMatch(src, /#[0-9a-fA-F]{3,8}\b/, `${rel} must not contain raw hex colors`);
    assert.doesNotMatch(
      src,
      /\b(?:bg|text|border|backdrop|ring)-(?:black|white|gray|slate|zinc|neutral|stone|primary|grey|danger|info|warning|success)-\d+\/\d+|\b(?:bg|text|border|backdrop|ring)-(?:black|white|primary|surface)\/\d+/,
      `${rel} must not use Tailwind opacity shades`,
    );
    assert.doesNotMatch(
      src,
      /\b(?:bg|text|border|ring)-(?:gray|slate|zinc|neutral|stone)-\d+\b/,
      `${rel} must not use Tailwind default greys`,
    );
  }
});

test("AnnotatedImageViewer, Messages, and Composer render annotation controls and disabled states", async () => {
  const root = new URL("../../..", import.meta.url).pathname;
  const vite = await createServer({
    root,
    appType: "custom",
    server: { middlewareMode: true, ws: false, watch: null },
  });
  try {
    const { AnnotatedImageViewer } = await vite.ssrLoadModule("/src/views/chat/AnnotatedImageViewer.tsx");
    const { Messages } = await vite.ssrLoadModule("/src/views/chat/Messages.tsx");
    const { Composer } = await vite.ssrLoadModule("/src/views/chat/Composer.tsx");

    const viewerHtml = renderToStaticMarkup(
      createElement(AnnotatedImageViewer, {
        open: true,
        images: [{ url: "/api/chat/file?id=c1&name=shot.png", name: "shot.png" }],
        index: 0,
        onIndexChange: () => {},
        onClose: () => {},
        applyLabel: "채팅에 첨부",
        applyDisabled: true,
        applyDisabledReason: "에이전트가 응답하는 중에는 첨부할 수 없어요",
        onApply: () => ({ ok: true }),
      }),
    );

    assert.match(viewerHtml, /aria-label="주석 도구"/);
    assert.match(viewerHtml, />이동</);
    assert.match(viewerHtml, />펜</);
    assert.match(viewerHtml, />화살표</);
    assert.match(viewerHtml, />텍스트</);
    assert.match(viewerHtml, /aria-label="색상"/);
    assert.match(viewerHtml, /aria-label="빨강"/);
    assert.match(viewerHtml, /aria-label="흰색"/);
    assert.match(viewerHtml, /aria-label="굵기 및 크기"/);
    assert.match(viewerHtml, />얇게</);
    assert.match(viewerHtml, />보통</);
    assert.match(viewerHtml, />굵게</);
    assert.match(viewerHtml, /aria-label="실행 취소"/);
    assert.match(viewerHtml, /aria-label="초기화"/);
    assert.match(viewerHtml, />채팅에 첨부</);
    assert.match(viewerHtml, /에이전트가 응답하는 중에는 첨부할 수 없어요/);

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
          text: "스크린샷입니다.",
          ts: "2026-12-03T00:00:00Z",
          failed: false,
          finished_at: "2026-12-03T00:00:05Z",
          agent: "codex",
          attachments: [
            { name: "shot.png", size: 2048, type: "image/png", image: true, url: "/api/chat/file?id=c1&name=shot.png" },
          ],
        },
      ],
      busy: null,
    };

    const messagesHtml = renderToStaticMarkup(
      createElement(Messages, {
        project,
        thread,
        sending: null,
        onAttachImage: () => ({ ok: true }),
        attachDisabled: false,
      }),
    );
    assert.match(messagesHtml, /<button[^>]+aria-label="shot\.png 크게 보기"/);

    const composerHtml = renderToStaticMarkup(
      createElement(Composer, {
        disabled: false,
        busy: false,
        onSend: async () => true,
        placeholder: "메시지",
      }),
    );
    assert.match(composerHtml, /aria-label="파일 첨부"/);
    assert.match(composerHtml, />보내기</);
  } finally {
    await vite.close();
  }
});
