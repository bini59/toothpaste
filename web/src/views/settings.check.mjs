// TP-172: every key in a settings menu list must have content in its own editor.
// Static, since the editors need the whole dashboard state to render. `npm run check` (plain JS: tsc has no node types)
import { readFileSync } from "node:fs";

for (const [file, name] of [
  ["GlobalSettings.tsx", "GLOBAL_SECTIONS"],
  ["ProjectSettings.tsx", "PROJECT_SECTIONS"],
  ["ProjectSettings.tsx", "DANGER_SECTIONS"],
  ["RepoSettings.tsx", "REPO_SECTIONS"],
]) {
  const src = readFileSync(new URL(`./settings/${file}`, import.meta.url), "utf8");
  const body = src.match(new RegExp(`const ${name}: SectionDef\\[\\] = \\[([\\s\\S]*?)\\n\\];`))?.[1] ?? "";
  const keys = [...body.matchAll(/^\s*\["(\w+)"/gm)].map((match) => match[1]);
  if (!keys.length) throw new Error(`settings check failed: ${name} not found in ${file}`);
  const missing = keys.filter((key) => !src.includes(`shown === "${key}"`));
  if (missing.length) throw new Error(`settings check failed: ${name} menu without content: ${missing.join(", ")}`);
  console.log(`settings check ok: ${name}`);
}

const globalSrc = readFileSync(new URL("./settings/GlobalSettings.tsx", import.meta.url), "utf8");
for (const key of ["review.max_parallel", "review.max_rework_rounds", "agent_fallback", "AgentFallbackSection", 'role("chat"', "allowPool"]) {
  if (!globalSrc.includes(key)) {
    throw new Error(`settings check failed: GlobalSettings.tsx missing ${key}`);
  }
}
const previewSrc = readFileSync(new URL("./settings/AgentPreview.tsx", import.meta.url), "utf8");
if (!previewSrc.includes('"chat"')) {
  throw new Error('settings check failed: AgentPreview.tsx missing "chat" role');
}
if (!previewSrc.includes("작업마다 균등 랜덤 선택")) {
  throw new Error("settings check failed: AgentPreview.tsx missing pool hint");
}
const fallbackSrc = readFileSync(new URL("./settings/AgentFallbackSection.tsx", import.meta.url), "utf8");
for (const key of ["agent_fallback.order", "agent_fallback.utilization_threshold", "agent_fallback.cooldown_minutes", "clearAgentFallbackCooldown"]) {
  if (!fallbackSrc.includes(key)) {
    throw new Error(`settings check failed: AgentFallbackSection.tsx missing ${key}`);
  }
}
console.log("settings check ok: review and agent fallback settings");
