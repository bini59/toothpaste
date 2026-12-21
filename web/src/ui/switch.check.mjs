import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
try {
  const { Switch } = await vite.ssrLoadModule("/src/ui/index.ts");

  const onHtml = renderToStaticMarkup(
    createElement(Switch, {
      checked: true,
      label: "켜짐",
      "aria-label": "lint 켜짐 여부",
      onChange: () => {},
    }),
  );
  assert.match(onHtml, /<button[^>]+type="button"[^>]+role="switch"[^>]+aria-checked="true"[^>]+aria-label="lint 켜짐 여부"[^>]+class="ui-switch"/);
  assert.match(onHtml, /ui-switch-track-on/);
  assert.match(onHtml, /ui-switch-thumb-on/);
  assert.match(onHtml, /ui-switch-label-on[^>]*>켜짐<\/span>/);

  const offHtml = renderToStaticMarkup(
    createElement(Switch, {
      checked: false,
      label: "꺼짐",
      disabled: true,
      className: "ml-1",
      onChange: () => {},
    }),
  );
  assert.match(offHtml, /role="switch"[^>]+aria-checked="false"[^>]+disabled=""[^>]+class="ui-switch ml-1"/);
  assert.match(offHtml, /ui-switch-track-off/);
  assert.match(offHtml, /ui-switch-thumb-off/);
  assert.match(offHtml, /ui-switch-label-off[^>]*>꺼짐<\/span>/);

  const bareHtml = renderToStaticMarkup(
    createElement(Switch, {
      checked: false,
      "aria-label": "토글",
      onChange: () => {},
    }),
  );
  assert.doesNotMatch(bareHtml, /ui-switch-label/);

  console.log("switch check ok");
} finally {
  await vite.close();
}
