import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

globalThis.matchMedia ??= () => ({ matches: false, addEventListener() {} });

const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
try {
  const { SegmentedControl } = await vite.ssrLoadModule("/src/ui/index.ts");
  const { Metrics } = await vite.ssrLoadModule("/src/views/Metrics.tsx");

  const options = [
    { value: "a", label: "항목 A" },
    { value: "b", label: "항목 B" },
    { value: "c", label: "항목 C", disabled: true },
  ];

  const smHtml = renderToStaticMarkup(
    createElement(SegmentedControl, {
      "aria-label": "테스트 세그먼트",
      options,
      value: "b",
      onChange: () => {},
    }),
  );
  assert.match(smHtml, /<div[^>]+role="group"[^>]+aria-label="테스트 세그먼트"[^>]+class="[^"]*ui-segmented[^"]*"/);
  assert.match(smHtml, /<button[^>]+type="button"[^>]+aria-pressed="false"[^>]+ui-segmented-item-sm[^>]+ui-segmented-item-inactive[^>]*>항목 A<\/button>/);
  assert.match(smHtml, /<button[^>]+type="button"[^>]+aria-pressed="true"[^>]+ui-segmented-item-sm[^>]+ui-segmented-item-active[^>]*>항목 B<\/button>/);
  assert.match(smHtml, /<button[^>]+type="button"[^>]+aria-pressed="false"[^>]+disabled=""[^>]*>항목 C<\/button>/);

  const xsHtml = renderToStaticMarkup(
    createElement(SegmentedControl, {
      "aria-label": "작은 세그먼트",
      size: "xs",
      className: "shrink-0",
      options: [
        { value: 7, label: "7일" },
        { value: 30, label: "30일" },
      ],
      value: 30,
      onChange: () => {},
    }),
  );
  assert.match(xsHtml, /class="ui-segmented shrink-0"/);
  assert.match(xsHtml, /ui-segmented-item-xs/);
  assert.match(xsHtml, /aria-pressed="true"[^>]+ui-segmented-item-xs[^>]+ui-segmented-item-active[^>]*>30일<\/button>/);

  const overviewHtml = renderToStaticMarkup(createElement(Metrics, { sub: "" }));
  const navStart = overviewHtml.indexOf('<nav aria-label="지표 탭"');
  const navEnd = overviewHtml.indexOf("</nav>");
  assert(navStart > 0 && navEnd > navStart);
  const headerPart = overviewHtml.slice(0, navStart);
  const bodyPart = overviewHtml.slice(navEnd);

  assert.match(headerPart, /<h1[^>]*>지표<\/h1>/);
  assert.match(headerPart, />계산 방법</);
  assert.match(headerPart, />새로고침</);
  assert.match(headerPart, />시점 기록</);
  assert.doesNotMatch(headerPart, /ui-segmented/);

  assert.match(bodyPart, /role="group" aria-label="에이전트 도구" class="ui-segmented"/);
  assert.match(bodyPart, /role="group" aria-label="조회 기간" class="ui-segmented"/);

  const comparisonHtml = renderToStaticMarkup(createElement(Metrics, { sub: "comparison" }));
  assert.match(comparisonHtml, /role="group" aria-label="에이전트 도구" class="ui-segmented"/);
  assert.doesNotMatch(comparisonHtml, /aria-label="조회 기간"/);

  const compactionsHtml = renderToStaticMarkup(createElement(Metrics, { sub: "chat-compactions" }));
  const compactionsHeader = compactionsHtml.slice(0, compactionsHtml.indexOf('<nav aria-label="지표 탭"'));
  assert.doesNotMatch(compactionsHeader, /계산 방법|새로고침|시점 기록/);

  console.log("segmentedControl check ok");
} finally {
  await vite.close();
}
