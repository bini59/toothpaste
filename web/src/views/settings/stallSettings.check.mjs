import assert from "node:assert/strict";
import { test } from "node:test";
import { createServer } from "vite";

test("normalizeStallConf applies defaults only when unset and preserves null/zero/invalid draft values", async () => {
  const prevMatchMedia = globalThis.matchMedia;
  globalThis.matchMedia = () => ({ matches: false, addEventListener() {}, removeEventListener() {} });
  const vite = await createServer({ appType: "custom", server: { middlewareMode: true, ws: false, watch: null } });
  try {
    const { normalizeStallConf } = await vite.ssrLoadModule("/src/views/settings/GlobalSettings.tsx");
    const { num, text } = await vite.ssrLoadModule("/src/views/settings/values.ts");

    assert.deepEqual(normalizeStallConf(undefined), {
      enabled: true,
      idle_min: 10,
      tool_min: 8,
      repeat_count: 4,
    });

    assert.deepEqual(normalizeStallConf({ enabled: false }), {
      enabled: false,
      idle_min: 10,
      tool_min: 8,
      repeat_count: 4,
    });

    assert.deepEqual(normalizeStallConf({ enabled: true, idle_min: 0, tool_min: 0, repeat_count: 0 }), {
      enabled: true,
      idle_min: 0,
      tool_min: 0,
      repeat_count: 0,
    });

    const cleared = {
      enabled: true,
      idle_min: num(""),
      tool_min: num("   "),
      repeat_count: num("abc"),
    };
    assert.deepEqual(normalizeStallConf(cleared), {
      enabled: true,
      idle_min: null,
      tool_min: null,
      repeat_count: "abc",
    });
    assert.equal(text(normalizeStallConf(cleared).idle_min), "");
    assert.equal(text(normalizeStallConf(cleared).tool_min), "");
    assert.equal(text(normalizeStallConf(cleared).repeat_count), "abc");

    // Updating sibling fields must not overwrite cleared or invalid numeric draft values with defaults
    const afterToggle = { ...normalizeStallConf(cleared), enabled: false };
    assert.deepEqual(afterToggle, {
      enabled: false,
      idle_min: null,
      tool_min: null,
      repeat_count: "abc",
    });
    const afterSiblingEdit = { ...normalizeStallConf(afterToggle), tool_min: num("15") };
    assert.deepEqual(afterSiblingEdit, {
      enabled: false,
      idle_min: null,
      tool_min: 15,
      repeat_count: "abc",
    });
  } finally {
    await vite.close();
    if (prevMatchMedia === undefined) delete globalThis.matchMedia;
    else globalThis.matchMedia = prevMatchMedia;
  }
});
