// Static design-token, cn(), and registry check for web/ (TOOTHPASTE-238). `npm run check`
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const WEB_DIR = new URL("../..", import.meta.url).pathname;
const SRC_DIR = join(WEB_DIR, "src");

const TW_PALETTES =
  "slate|gray|zinc|neutral|stone|red|orange|amber|yellow|lime|green|emerald|teal|cyan|sky|blue|indigo|violet|purple|fuchsia|pink|rose";
const TW_PALETTE_RE = new RegExp(
  `(?<![a-zA-Z0-9-])(?:bg|text|border(?:-[trblxy])?|ring|outline|fill|stroke|from|via|to|divide|decoration|accent|caret|shadow|placeholder)-(?:${TW_PALETTES})-(?:50|100|200|300|400|500|600|700|800|900|950)(?![a-zA-Z0-9-])`,
  "g",
);

const RAW_HEX_RE = /(?<![a-zA-Z0-9_/-])#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})(?![0-9a-fA-F_-])/g;

const TOKEN_NAMES =
  "grey|primary|secondary|success|warning|danger|info|background|surface|text-main|text-muted|accent|border";
const TOKEN_OPACITY_RE = new RegExp(
  `(?<![a-zA-Z0-9-])(?:bg|text|border(?:-[trblxy])?|ring|outline|fill|stroke|from|via|to|divide|decoration|accent|caret|shadow)-(?:${TOKEN_NAMES})(?:-(?:50|100|200|300|400|500|600|700|800|900))?/(?:[0-9]+|\\[[^\\]]+\\])`,
  "g",
);

// Existing frosted sticky header uses bg-surface/80 with backdrop-blur-sm.
const OPACITY_ALLOWLIST = new Set(["ui/Header.tsx:bg-surface/80"]);
const RAW_HEX_ALLOWED_PREFIXES = ["theme/", "views/factory/", "views/metrics/"];
const ALLOWED_LOCK_HOSTS = new Set(["registry.npmjs.org", "codeload.github.com"]);

/** Strip // and /* * / comments while preserving string/template literals and line numbers. */
export function stripComments(code, isCss = false) {
  let out = "";
  let i = 0;
  while (i < code.length) {
    const ch = code[i];
    const next = code[i + 1];
    if (ch === '"' || ch === "'" || (!isCss && ch === "`")) {
      const q = ch;
      out += ch;
      i++;
      while (i < code.length) {
        const c = code[i];
        if (q !== "`" && c === "\n") {
          break;
        }
        out += c;
        if (c === "\\" && i + 1 < code.length) {
          out += code[++i];
        } else if (c === q) {
          i++;
          break;
        }
        i++;
      }
      continue;
    }
    if (ch === "/" && next === "*") {
      out += "  ";
      i += 2;
      while (i < code.length && !(code[i] === "*" && code[i + 1] === "/")) {
        out += code[i] === "\n" ? "\n" : " ";
        i++;
      }
      if (i < code.length) {
        out += "  ";
        i += 2;
      }
      continue;
    }
    if (!isCss && ch === "/" && next === "/") {
      out += "  ";
      i += 2;
      while (i < code.length && code[i] !== "\n") {
        out += " ";
        i++;
      }
      continue;
    }
    out += ch;
    i++;
  }
  return out;
}

export function checkTailwindDefaultPalettes(relPath, source) {
  const clean = stripComments(source, relPath.endsWith(".css"));
  const errors = [];
  clean.split("\n").forEach((line, idx) => {
    for (const m of line.matchAll(TW_PALETTE_RE)) {
      errors.push(`${relPath}:${idx + 1}: Tailwind default palette color '${m[0]}' is banned; use tokens.css`);
    }
  });
  return errors;
}

export function checkRawHexColors(relPath, source) {
  if (RAW_HEX_ALLOWED_PREFIXES.some((prefix) => relPath.startsWith(prefix))) {
    return [];
  }
  const clean = stripComments(source, relPath.endsWith(".css"));
  const errors = [];
  clean.split("\n").forEach((line, idx) => {
    for (const m of line.matchAll(RAW_HEX_RE)) {
      errors.push(`${relPath}:${idx + 1}: raw hex color '${m[0]}' outside theme/factory/metrics; use tokens.css`);
    }
  });
  return errors;
}

export function checkTokenOpacityModifiers(relPath, source) {
  const clean = stripComments(source, relPath.endsWith(".css"));
  const errors = [];
  clean.split("\n").forEach((line, idx) => {
    for (const m of line.matchAll(TOKEN_OPACITY_RE)) {
      if (OPACITY_ALLOWLIST.has(`${relPath}:${m[0]}`)) continue;
      errors.push(`${relPath}:${idx + 1}: token opacity modifier '${m[0]}' is banned; pick a fixed 50-900 step`);
    }
  });
  return errors;
}

function findCnCalls(text) {
  const clean = stripComments(text, false);
  const calls = [];
  const re = /\bcn\s*\(/g;
  let m;
  while ((m = re.exec(clean))) {
    let i = m.index + m[0].length;
    let depth = 1;
    const args = [];
    let cur = "";
    let quote = null;
    while (i < clean.length && depth > 0) {
      const ch = clean[i];
      if (quote) {
        cur += ch;
        if (ch === "\\" && i + 1 < clean.length) {
          cur += clean[++i];
        } else if (ch === quote) {
          quote = null;
        }
      } else if (ch === '"' || ch === "'" || ch === "`") {
        quote = ch;
        cur += ch;
      } else if (ch === "(" || ch === "[" || ch === "{") {
        depth++;
        cur += ch;
      } else if (ch === ")" || ch === "]" || ch === "}") {
        depth--;
        if (depth === 0) {
          if (cur.trim()) args.push(cur.trim());
          break;
        }
        cur += ch;
      } else if (ch === "," && depth === 1) {
        if (cur.trim()) args.push(cur.trim());
        cur = "";
      } else {
        cur += ch;
      }
      i++;
    }
    calls.push({ line: clean.slice(0, m.index).split("\n").length, args });
  }
  return calls;
}

function cssPropertyGroup(cls) {
  const parts = cls.split(":");
  const variant = parts.slice(0, -1).join(":");
  const base = parts[parts.length - 1];
  let prop = null;
  if (/^-?px-/.test(base)) prop = "px";
  else if (/^-?py-/.test(base)) prop = "py";
  else if (/^-?pt-/.test(base)) prop = "pt";
  else if (/^-?pr-/.test(base)) prop = "pr";
  else if (/^-?pb-/.test(base)) prop = "pb";
  else if (/^-?pl-/.test(base)) prop = "pl";
  else if (/^-?p-/.test(base)) prop = "p";
  else if (/^-?mx-/.test(base)) prop = "mx";
  else if (/^-?my-/.test(base)) prop = "my";
  else if (/^-?mt-/.test(base)) prop = "mt";
  else if (/^-?mr-/.test(base)) prop = "mr";
  else if (/^-?mb-/.test(base)) prop = "mb";
  else if (/^-?ml-/.test(base)) prop = "ml";
  else if (/^-?m-/.test(base)) prop = "m";
  else if (/^w-/.test(base)) prop = "w";
  else if (/^h-/.test(base)) prop = "h";
  else if (/^min-w-/.test(base)) prop = "min-w";
  else if (/^max-w-/.test(base)) prop = "max-w";
  else if (/^min-h-/.test(base)) prop = "min-h";
  else if (/^max-h-/.test(base)) prop = "max-h";
  else if (/^gap-x-/.test(base)) prop = "gap-x";
  else if (/^gap-y-/.test(base)) prop = "gap-y";
  else if (/^gap-/.test(base)) prop = "gap";
  else if (/^bg-/.test(base) && !/^bg-(?:clip|origin|repeat|no-repeat|cover|contain|auto|center|top|bottom|left|right|fixed|local|scroll|gradient|linear|radial|conic|none)/.test(base)) {
    prop = "bg-color";
  } else if (/^text-(?:xs|sm|base|lg|xl|[2-9]xl|\[[0-9])/.test(base)) prop = "font-size";
  else if (/^text-(?:left|center|right|justify|start|end)$/.test(base)) prop = "text-align";
  else if (/^text-(?:wrap|nowrap|balance|pretty)$/.test(base)) prop = "text-wrap";
  else if (/^text-/.test(base) && !/^text-(?:ellipsis|clip|underline)/.test(base)) prop = "text-color";
  else if (/^border(?:-(?:0|2|4|8|\[))?$/.test(base)) prop = "border-width";
  else if (/^border-([trblxy])(?:-(?:0|2|4|8|\[.*\]))?$/.test(base)) prop = `border-${base[7]}-width`;
  else if (/^border-([trblxy])-.+$/.test(base)) prop = `border-${base[7]}-color`;
  else if (/^border-(?:solid|dashed|dotted|double|hidden|none)$/.test(base)) prop = "border-style";
  else if (/^border-/.test(base)) prop = "border-color";
  else if (/^font-(?:thin|extralight|light|normal|medium|semibold|bold|extrabold|black)$/.test(base)) prop = "font-weight";
  else if (/^font-(?:sans|serif|mono)$/.test(base)) prop = "font-family";
  else if (/^rounded(?:$|-(?:none|xs|sm|md|lg|xl|2xl|3xl|full|\[))/.test(base)) prop = "rounded";
  else if (/^(?:block|inline-block|inline|flex|inline-flex|grid|inline-grid|hidden|contents|table)$/.test(base)) prop = "display";
  else if (/^(?:static|fixed|absolute|relative|sticky)$/.test(base)) prop = "position";
  else if (/^items-/.test(base)) prop = "align-items";
  else if (/^justify-/.test(base)) prop = "justify-content";
  else if (/^flex-(?:row|col|row-reverse|col-reverse)$/.test(base)) prop = "flex-dir";
  else if (/^flex-(?:wrap|nowrap|wrap-reverse)$/.test(base)) prop = "flex-wrap";
  else if (/^z-/.test(base)) prop = "z";
  else if (/^opacity-/.test(base)) prop = "opacity";
  else if (/^overflow-(?:auto|hidden|clip|visible|scroll)$/.test(base)) prop = "overflow";
  else if (/^cursor-/.test(base)) prop = "cursor";
  if (!prop) return null;
  return variant ? `${variant}:${prop}` : prop;
}

export function checkCnDuplicateProperties(relPath, source) {
  if (!/\.(?:ts|tsx)$/.test(relPath)) return [];
  const errors = [];
  for (const call of findCnCalls(source)) {
    const seen = new Map();
    for (const arg of call.args) {
      let literal = null;
      const strMatch = arg.match(/^(["'])([\s\S]*)\1$/);
      if (strMatch) {
        literal = strMatch[2];
      } else {
        const tplMatch = arg.match(/^`([\s\S]*)`$/);
        if (tplMatch && !tplMatch[1].includes("${")) {
          literal = tplMatch[1];
        }
      }
      if (literal === null) continue;
      for (const cls of literal.trim().split(/\s+/).filter(Boolean)) {
        const group = cssPropertyGroup(cls);
        if (!group) continue;
        if (seen.has(group)) {
          errors.push(`${relPath}:${call.line}: duplicate '${group}' in unconditional cn() args ('${seen.get(group)}' vs '${cls}')`);
        } else {
          seen.set(group, cls);
        }
      }
    }
  }
  return errors;
}

export function checkLockfileRegistries(lockText) {
  const lock = JSON.parse(lockText);
  const errors = [];
  const checkResolved = (pkg, resolved) => {
    if (!resolved) return;
    let u;
    try {
      u = new URL(resolved);
    } catch {
      errors.push(`web/package-lock.json: invalid resolved URL for '${pkg}': ${resolved}`);
      return;
    }
    if (u.protocol !== "https:" || !ALLOWED_LOCK_HOSTS.has(u.hostname)) {
      errors.push(`web/package-lock.json: disallowed registry host '${u.hostname}' for '${pkg}': ${resolved}`);
    }
  };
  for (const [pkg, info] of Object.entries(lock.packages || {})) {
    checkResolved(pkg, info?.resolved);
  }
  const walkDeps = (deps) => {
    for (const [pkg, info] of Object.entries(deps || {})) {
      checkResolved(pkg, info?.resolved);
      if (info?.dependencies) walkDeps(info.dependencies);
    }
  };
  walkDeps(lock.dependencies);
  return errors;
}

function runNegativeSelfTests() {
  // 1. Tailwind default palette
  assert.equal(checkTailwindDefaultPalettes("views/Demo.tsx", 'const c = "bg-gray-500 text-blue-600 border-t-gray-200";').length, 3);
  assert.equal(checkTailwindDefaultPalettes("views/Demo.tsx", 'const c = "bg-grey-500 text-primary-600 border-t-grey-200";').length, 0);

  // 2. Raw hex outside theme/, views/factory/, views/metrics/
  assert.equal(checkRawHexColors("views/Demo.tsx", 'const c = "#ff00aa";').length, 1);
  assert.equal(checkRawHexColors("views/factory/pixel.ts", 'const c = "#ff00aa";').length, 0);
  assert.equal(checkRawHexColors("components/Card.tsx", '// note: #ee1c24\nconst u = "https://example.com";').length, 0);

  // 3. Token opacity modifiers
  assert.equal(checkTokenOpacityModifiers("views/Demo.tsx", 'className="bg-primary/10 border-danger-500/50 border-t-primary/50"').length, 3);
  assert.equal(checkTokenOpacityModifiers("views/Demo.tsx", 'className="bg-primary-100 border-danger-500"').length, 0);

  // 4. cn() duplicate properties in unconditional args
  assert.equal(checkCnDuplicateProperties("views/Demo.tsx", 'cn("px-4 text-sm", "px-2")').length, 1);
  assert.equal(checkCnDuplicateProperties("views/Demo.tsx", 'cn("bg-surface bg-grey-100")').length, 1);
  assert.equal(checkCnDuplicateProperties("views/Demo.tsx", 'cn("px-4 sm:px-6 gap-x-4 gap-y-1 border-t border-t-border", active && "px-2")').length, 0);

  // 5. Private npm registry in package-lock.json
  const badLock = JSON.stringify({
    packages: {
      "node_modules/pkg": { resolved: "https://npm.example.invalid/pkg/-/pkg-1.0.0.tgz" },
    },
  });
  assert.equal(checkLockfileRegistries(badLock).length, 1);
  const goodLock = JSON.stringify({
    packages: {
      "node_modules/react": { resolved: "https://registry.npmjs.org/react/-/react-19.2.0.tgz" },
      "node_modules/uplot": { resolved: "https://codeload.github.com/leeoniya/uPlot/tar.gz/8eafc95" },
    },
  });
  assert.equal(checkLockfileRegistries(goodLock).length, 0);
}

function walkFiles(dir) {
  const out = [];
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) out.push(...walkFiles(full));
    else out.push(full);
  }
  return out;
}

runNegativeSelfTests();

const allErrors = [];
for (const full of walkFiles(SRC_DIR)) {
  const rel = relative(SRC_DIR, full).replace(/\\/g, "/");
  if (!/\.(?:ts|tsx|css)$/.test(rel) || /\.check\.(?:m?js|ts)$/.test(rel)) continue;
  const text = readFileSync(full, "utf8");
  allErrors.push(
    ...checkTailwindDefaultPalettes(rel, text),
    ...checkRawHexColors(rel, text),
    ...checkTokenOpacityModifiers(rel, text),
    ...checkCnDuplicateProperties(rel, text),
  );
}

const lockText = readFileSync(join(WEB_DIR, "package-lock.json"), "utf8");
allErrors.push(...checkLockfileRegistries(lockText));

if (allErrors.length) {
  throw new Error("design check failed:\n  " + allErrors.join("\n  "));
}
console.log("design check ok");
