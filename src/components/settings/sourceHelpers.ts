import type { SkillRemoteDto } from "@/lib/tauri";
import { relativeTimeFromInstant } from "@/lib/sessionTime";

export const OFFICIAL_KIT_URL = "https://github.com/archimedes-codes/workflows.git";
export const OFFICIAL_KIT_NAME = "archimedes-codes/workflows";

/**
 * Normalized GitHub repository identity: `host/owner/repo`, lowercased, with
 * optional `.git` suffix and trailing slash removed. Accepts HTTPS URLs and
 * SCP-style `git@github.com:owner/repo` forms, case-insensitively. Mirrors the
 * backend's `github_repo_identity` helper.
 */
export function githubRepoIdentity(url: string): string | null {
  const trimmed = url.trim();
  if (trimmed === "" || /\s/.test(trimmed)) return null;
  let host: string;
  let path: string;
  if (/^https:\/\//i.test(trimmed)) {
    const rest = trimmed.replace(/^https:\/\//i, "");
    const slash = rest.indexOf("/");
    if (slash < 0) return null;
    host = rest.slice(0, slash);
    path = rest.slice(slash + 1);
  } else {
    const colon = trimmed.indexOf(":");
    if (colon < 0) return null;
    const userHost = trimmed.slice(0, colon);
    path = trimmed.slice(colon + 1);
    if (
      userHost.includes("://") ||
      path.includes("://") ||
      userHost.includes("/")
    ) {
      return null;
    }
    host = userHost.split("@").pop() ?? "";
    if (host === "") return null;
  }
  if (host.toLowerCase() !== "github.com") return null;
  path = path.replace(/\/+$/, "").replace(/\.git$/i, "");
  const segments = path.split("/").filter((s) => s !== "");
  if (segments.length !== 2) return null;
  const [owner, repo] = segments;
  const valid = (s: string) => s !== "" && /^[A-Za-z0-9._-]+$/.test(s);
  if (!valid(owner) || !valid(repo)) return null;
  return `github.com/${owner.toLowerCase()}/${repo.toLowerCase()}`;
}

const OFFICIAL_CANONICAL_IDENTITY = githubRepoIdentity(OFFICIAL_KIT_URL)!;
const OFFICIAL_LEGACY_IDENTITY = "github.com/archimedes-codes/skills";

export function officialKitIdentity(
  url: string,
): "canonical" | "legacy" | null {
  const identity = githubRepoIdentity(url);
  if (identity === OFFICIAL_CANONICAL_IDENTITY) return "canonical";
  if (identity === OFFICIAL_LEGACY_IDENTITY) return "legacy";
  return null;
}

export function formatRemoteSummary(remote: SkillRemoteDto): string {
  const parts: string[] = [];
  if (remote.installedSkills.length > 0) {
    parts.push(
      `${remote.installedSkills.length} ${remote.installedSkills.length === 1 ? "skill" : "skills"}`,
    );
  }
  if (remote.installedAgents.length > 0) {
    parts.push(
      `${remote.installedAgents.length} ${remote.installedAgents.length === 1 ? "agent" : "agents"}`,
    );
  }
  if (remote.installedWorkflows.length > 0) {
    parts.push(
      `${remote.installedWorkflows.length} ${remote.installedWorkflows.length === 1 ? "workflow" : "workflows"}`,
    );
  }
  return parts.length > 0 ? parts.join(" · ") : "0 items";
}

export function shortSourceName(remoteName: string): string {
  const parts = remoteName.split("/").filter(Boolean);
  return parts[parts.length - 1] ?? remoteName;
}

export function isHttpUrl(url: string): boolean {
  return /^https?:\/\//i.test(url);
}

export function formatRemoteUpdated(timestampMs: number): string {
  if (!Number.isFinite(timestampMs) || timestampMs <= 0) return "";
  return `Updated ${relativeTimeFromInstant(timestampMs, Date.now())}`;
}

export function agentDisplayName(fileName: string): string {
  return fileName.replace(/\.md$/i, "");
}
