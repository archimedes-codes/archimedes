import { taskBadgeOf } from "./taskNumber";
import type { TaskBadge } from "./tauri";

/** One board column's identity + display label for ordering sidebar stage groups. */
export interface StageOrderEntry {
  slug: string;
  label: string;
}

/** One visual group of sessions under a stage horizontal separator. */
export interface SessionStageGroup {
  /** Stage slug (`task_sessions.stage_slug`), or `null` for unlinked sessions. */
  slug: string | null;
  /** Separator label, or `null` when no session in the list has a stage. */
  label: string | null;
  /** Session IDs belonging to this group, preserving their relative Manual order. */
  sessionIds: string[];
}

/**
 * Fallback left-to-right stage ordering used before a Space's board columns are
 * loaded (or for slugs deleted from the current board). Covers both the seeded
 * default stages (`backlog`, `research`, `approved`, `doing`, `done`) and common
 * workflow stages (`specify`, `plan`, `implement`, `review`).
 */
const DEFAULT_STAGE_ORDER = [
  "backlog",
  "research",
  "specify",
  "plan",
  "approved",
  "doing",
  "implement",
  "review",
  "done",
] as const;

/** Human-readable fallback label for a stage slug when the board has not loaded. */
export function formatStageSlug(slug: string): string {
  return slug
    .split(/[-_\s]+/)
    .filter((part) => part.length > 0)
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(" ");
}

/**
 * Partition `sessionIds` by each session's frozen launch stage (`badge.stageSlug`),
 * ordered left-to-right by the Space's board columns with unlinked sessions in a
 * trailing `General` group.
 *
 * When NO session in `sessionIds` has a stage slug, returns a single unheaded
 * group (`label: null`) so Spaces that do not use the task board render no
 * redundant separator.
 */
export function groupSessionsByStage(
  sessionIds: readonly string[],
  badgeMap: Record<string, TaskBadge>,
  boardStages?: readonly StageOrderEntry[],
): SessionStageGroup[] {
  if (sessionIds.length === 0) return [];

  const byStage = new Map<string | null, string[]>();
  let hasAnyStage = false;

  for (const id of sessionIds) {
    const slug = taskBadgeOf(badgeMap, id)?.stageSlug ?? null;
    if (slug !== null) hasAnyStage = true;
    const bucket = byStage.get(slug);
    if (bucket) {
      bucket.push(id);
    } else {
      byStage.set(slug, [id]);
    }
  }

  if (!hasAnyStage) {
    return [{ slug: null, label: null, sessionIds: [...sessionIds] }];
  }

  const groups: SessionStageGroup[] = [];
  const seen = new Set<string>();

  if (boardStages) {
    for (const stage of boardStages) {
      const bucket = byStage.get(stage.slug);
      if (bucket && !seen.has(stage.slug)) {
        seen.add(stage.slug);
        groups.push({ slug: stage.slug, label: stage.label, sessionIds: bucket });
      }
    }
  }

  for (const slug of DEFAULT_STAGE_ORDER) {
    const bucket = byStage.get(slug);
    if (bucket && !seen.has(slug)) {
      seen.add(slug);
      groups.push({ slug, label: formatStageSlug(slug), sessionIds: bucket });
    }
  }

  for (const [slug, bucket] of byStage) {
    if (slug !== null && !seen.has(slug)) {
      seen.add(slug);
      groups.push({ slug, label: formatStageSlug(slug), sessionIds: bucket });
    }
  }

  const unlinked = byStage.get(null);
  if (unlinked) {
    groups.push({ slug: null, label: "General", sessionIds: unlinked });
  }

  return groups;
}
