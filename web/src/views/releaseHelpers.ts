import type { SegmentedOption } from "../ui";
import type { Release, Rule, VersionBump } from "../types";

export const BUMP_OPTIONS: readonly SegmentedOption<VersionBump>[] = [
  { value: "patch", label: "patch" },
  { value: "minor", label: "minor" },
  { value: "major", label: "major" },
];

const SEMVER_RE = /^(v?)(\d+)\.(\d+)\.(\d+)$/;

export function supportsVersionBump(rule?: Rule | null): boolean {
  return Boolean(rule && (rule.prod.release || rule.version));
}

export function previewNextVersion(current: string | null | undefined, bump: VersionBump): string | null {
  if (!current) return null;
  const m = SEMVER_RE.exec(current.trim());
  if (!m) return null;
  const prefix = m[1];
  const major = Number(m[2]);
  const minor = Number(m[3]);
  const patch = Number(m[4]);
  if (bump === "major") return `${prefix}${major + 1}.0.0`;
  if (bump === "minor") return `${prefix}${major}.${minor + 1}.0`;
  return `${prefix}${major}.${minor}.${patch + 1}`;
}

export function releaseBump(rel: Pick<Release, "bump" | "state_json">): VersionBump | null {
  if (rel.bump === "patch" || rel.bump === "minor" || rel.bump === "major") {
    return rel.bump;
  }
  if (!rel.state_json) return null;
  try {
    const parsed = JSON.parse(rel.state_json) as { bump?: unknown };
    if (parsed.bump === "patch" || parsed.bump === "minor" || parsed.bump === "major") {
      return parsed.bump;
    }
  } catch {
    return null;
  }
  return null;
}
