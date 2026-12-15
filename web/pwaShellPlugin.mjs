import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";

export function resolveAppVersion() {
  const envVersion = process.env.TP_RELEASE_VERSION?.trim();
  if (envVersion) return envVersion;
  try {
    return execFileSync("git", ["describe", "--tags", "--match", "v*", "--always"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
  } catch {
    return "";
  }
}

function collectDistFiles(dir, out = []) {
  if (!existsSync(dir)) return out;
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) collectDistFiles(full, out);
    else out.push(full);
  }
  return out;
}

export function pwaShellPlugin() {
  let outDir = "dist";
  return {
    name: "tp-pwa-shell",
    apply: "build",
    configResolved(config) {
      outDir = config.build.outDir;
    },
    closeBundle() {
      const distDir = resolve(outDir);
      const swPath = join(distDir, "sw.js");
      if (!existsSync(swPath)) return;

      const files = collectDistFiles(distDir).sort();
      const precache = new Set(["/"]);
      const hash = createHash("sha256");

      for (const file of files) {
        const rel = relative(distDir, file).replace(/\\/g, "/");
        if (rel === "sw.js" || rel.endsWith(".map")) continue;
        if (
          rel === "index.html" ||
          rel === "manifest.webmanifest" ||
          rel === "icon.svg" ||
          rel === "icon-192.png" ||
          rel === "icon-512.png" ||
          rel === "apple-touch-icon.png" ||
          rel.startsWith("assets/")
        ) {
          precache.add(`/${rel}`);
          hash.update(rel);
          hash.update(readFileSync(file));
        }
      }

      const version = hash.digest("hex").slice(0, 12) || "v1";
      const swSource = readFileSync(swPath, "utf8")
        .replace('"__TP_SW_VERSION__"', JSON.stringify(version))
        .replace("self.__TP_PRECACHE__", JSON.stringify([...precache].sort()));
      writeFileSync(swPath, swSource, "utf8");
    },
  };
}
