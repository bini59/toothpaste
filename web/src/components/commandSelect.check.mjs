import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

globalThis.matchMedia ??= () => ({ matches: false, addEventListener() {} });

const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
try {
  const {
    CommandSelect,
    computePopoverPosition,
    filterCommandOptions,
    initialActiveIndex,
    isImeComposing,
    nextEnabledIndex,
  } = await vite.ssrLoadModule("/src/components/CommandSelect.tsx");

  const sampleOptions = [
    {
      value: 1,
      label: "v0.3.2 배포",
      triggerLabel: "v0.3.2 배포 · 12월 5일",
      badge: "버전",
      badgeStatus: "info",
      hint: "2026년 12월 5일 01:00 UTC",
      keywords: ["2026-12-05", "version"],
    },
    {
      value: 2,
      label: "프롬프트 개선",
      triggerLabel: "프롬프트 개선 · 12월 3일",
      badge: "수동",
      badgeStatus: "draft",
      hint: "2026년 12월 3일 09:30 UTC",
      keywords: ["2026-12-03", "manual"],
    },
    {
      value: 3,
      label: "비활성 시점",
      badge: "수동",
      disabled: true,
    },
    {
      value: 4,
      label: "티켓당 토큰 (캐시 제외)",
      hint: "토큰 사용량",
      keywords: ["tokens_per_ticket"],
    },
  ];

  // 1. filterCommandOptions
  assert.deepEqual(filterCommandOptions(sampleOptions, "").map((o) => o.value), [1, 2, 3, 4]);
  assert.deepEqual(filterCommandOptions(sampleOptions, "v0.3").map((o) => o.value), [1]);
  assert.deepEqual(filterCommandOptions(sampleOptions, "2026-12-03").map((o) => o.value), [2]);
  assert.deepEqual(filterCommandOptions(sampleOptions, "버전 배포").map((o) => o.value), [1]);
  assert.deepEqual(filterCommandOptions(sampleOptions, "토큰").map((o) => o.value), [4]);
  assert.deepEqual(filterCommandOptions(sampleOptions, "없는검색어"), []);

  // Ranking: startsWith < includes < keyword/hint match
  const rankOptions = [
    { value: "k", label: "기타", keywords: ["토큰"] },
    { value: "i", label: "티켓당 토큰" },
    { value: "s", label: "토큰 사용률" },
  ];
  assert.deepEqual(filterCommandOptions(rankOptions, "토큰").map((o) => o.value), ["s", "i", "k"]);

  // 2. nextEnabledIndex (wrapping + skipping disabled)
  assert.equal(nextEnabledIndex(sampleOptions, 0, 1), 1);
  assert.equal(nextEnabledIndex(sampleOptions, 1, 1), 3); // skips disabled index 2
  assert.equal(nextEnabledIndex(sampleOptions, 3, 1), 0); // wraps to start
  assert.equal(nextEnabledIndex(sampleOptions, 0, -1), 3); // wraps backward
  assert.equal(nextEnabledIndex(sampleOptions, 3, -1), 1); // skips disabled index 2 backward
  assert.equal(nextEnabledIndex([{ value: "x", label: "x", disabled: true }], 0, 1), -1);
  assert.equal(nextEnabledIndex([], 0, 1), -1);

  // 3. initialActiveIndex
  assert.equal(initialActiveIndex(sampleOptions, 2), 1);
  assert.equal(initialActiveIndex(sampleOptions, 3), 0); // disabled selected -> first enabled
  assert.equal(initialActiveIndex(sampleOptions, null), 0);
  assert.equal(initialActiveIndex([{ value: 1, label: "x", disabled: true }], null), -1);

  // 4. isImeComposing
  assert.equal(isImeComposing({ nativeEvent: { isComposing: true } }), true);
  assert.equal(isImeComposing({ isComposing: true }), true);
  assert.equal(isImeComposing({ keyCode: 229 }), true);
  assert.equal(isImeComposing({ nativeEvent: { isComposing: false }, keyCode: 13 }), false);

  // 5. computePopoverPosition
  const bottomPos = computePopoverPosition(
    { top: 100, bottom: 132, left: 20, right: 220, width: 200 },
    { width: 1280, height: 800 },
  );
  assert.equal(bottomPos.placement, "bottom");
  assert.equal(bottomPos.top, 136);
  assert.equal(bottomPos.left, 20);
  assert.equal(bottomPos.width, 280);

  const flipTopPos = computePopoverPosition(
    { top: 700, bottom: 732, left: 20, right: 220, width: 200 },
    { width: 1280, height: 800 },
  );
  assert.equal(flipTopPos.placement, "top");
  assert.equal(flipTopPos.bottom, 104);

  const clampRightPos = computePopoverPosition(
    { top: 100, bottom: 132, left: 1180, right: 1260, width: 80 },
    { width: 1280, height: 800 },
  );
  assert.equal(clampRightPos.left, 980);

  const mobilePos = computePopoverPosition(
    { top: 120, bottom: 152, left: 16, right: 374, width: 358 },
    { width: 390, height: 844 },
  );
  assert.equal(mobilePos.width, 358);
  assert.equal(mobilePos.left, 16);

  // 6. SSR markup rendering
  const placeholderHtml = renderToStaticMarkup(
    createElement(CommandSelect, {
      "aria-label": "버전 또는 수동 시점",
      size: "sm",
      options: sampleOptions,
      value: null,
      clearable: true,
      clearLabel: "시점 선택 해제",
      placeholder: "비교할 시점 선택",
      onChange: () => {},
    }),
  );
  assert.match(placeholderHtml, /aria-haspopup="listbox"/);
  assert.match(placeholderHtml, /aria-expanded="false"/);
  assert.match(placeholderHtml, /ui-select-sm/);
  assert.match(placeholderHtml, /비교할 시점 선택/);
  assert.doesNotMatch(placeholderHtml, /aria-label="시점 선택 해제"/);

  const selectedClearableHtml = renderToStaticMarkup(
    createElement(CommandSelect, {
      id: "metrics-marker",
      size: "md",
      options: sampleOptions,
      value: 1,
      clearable: true,
      clearLabel: "시점 선택 해제",
      onChange: () => {},
    }),
  );
  assert.match(selectedClearableHtml, /id="metrics-marker"/);
  assert.match(selectedClearableHtml, /ui-select-md/);
  assert.match(selectedClearableHtml, /ui-badge-info[^>]*>버전<\/span>/);
  assert.match(selectedClearableHtml, /v0\.3\.2 배포 · 12월 5일/);
  assert.match(selectedClearableHtml, /aria-label="시점 선택 해제"/);

  const nonClearableHtml = renderToStaticMarkup(
    createElement(CommandSelect, {
      "aria-label": "추이 지표",
      size: "sm",
      options: sampleOptions,
      value: 4,
      onChange: () => {},
    }),
  );
  assert.match(nonClearableHtml, /티켓당 토큰 \(캐시 제외\)/);
  assert.doesNotMatch(nonClearableHtml, /선택 해제/);

  const disabledHtml = renderToStaticMarkup(
    createElement(CommandSelect, {
      "aria-label": "버전 또는 수동 시점",
      options: [],
      value: null,
      clearable: true,
      disabled: true,
      placeholder: "기록된 시점 없음",
      onChange: () => {},
    }),
  );
  assert.match(disabledHtml, /disabled=""/);
  assert.match(disabledHtml, /기록된 시점 없음/);

  // 7. Source contract checks
  const componentSrc = readFileSync(new URL("./CommandSelect.tsx", import.meta.url), "utf8");
  assert.match(componentSrc, /role="combobox"/);
  assert.match(componentSrc, /role="listbox"/);
  assert.match(componentSrc, /role="option"/);
  assert.match(componentSrc, /isComposing/);
  assert.match(componentSrc, /229/);

  const metricsSrc = readFileSync(new URL("../views/Metrics.tsx", import.meta.url), "utf8");
  assert.match(metricsSrc, /CommandSelect/);
  assert.doesNotMatch(metricsSrc, /components\/Select/);

  console.log("commandSelect check ok");
} finally {
  await vite.close();
}
