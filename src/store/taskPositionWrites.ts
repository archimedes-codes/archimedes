import type { StageWithTasks } from "../lib/tauri";

/**
 * In-flight `set_stage_position` tracking extracted from `store/tasks.ts`.
 *
 * Uses a replaceable `Map` instance (`active`) so a target switch or test
 * `reset()` replaces the map wholesale while every in-flight write captures its
 * own `map` reference: a stale `finally` from before the reset decrements only
 * the discarded map and can never corrupt a post-reset write's count.
 */
let active = new Map<string, Map<string, number>>();

/** Replace the tracking map on target switch or test reset. */
export function resetPositionWrites(): void {
  active = new Map<string, Map<string, number>>();
}

/** Run `body` with `(spacePath, slug)` marked as having a position write outstanding. */
export async function withPositionWriteInFlight<T>(
  spacePath: string,
  slug: string,
  body: () => Promise<T>,
): Promise<T> {
  const map = active;
  const slugs = map.get(spacePath) ?? new Map<string, number>();
  map.set(spacePath, slugs);
  slugs.set(slug, (slugs.get(slug) ?? 0) + 1);
  try {
    return await body();
  } finally {
    const left = (slugs.get(slug) ?? 1) - 1;
    if (left > 0) {
      slugs.set(slug, left);
    } else {
      slugs.delete(slug);
      if (slugs.size === 0) map.delete(spacePath);
    }
  }
}

/** The slugs of this Space with a position write outstanding, or `null` for none. */
export function inFlightPositionsOf(
  spacePath: string,
): ReadonlySet<string> | null {
  const slugs = active.get(spacePath);
  return slugs === undefined || slugs.size === 0 ? null : new Set(slugs.keys());
}

/** Keep the in-flight position pair(s) of `fresh` from the slice `load` is about to replace. */
export function keepInFlightPositions(
  columns: StageWithTasks[],
  fresh: StageWithTasks[],
  slugs: ReadonlySet<string>,
): StageWithTasks[] {
  const bySlug = new Map(columns.map((c) => [c.stage.slug, c]));
  return fresh.map((row) => {
    if (!slugs.has(row.stage.slug)) return row;
    const held = bySlug.get(row.stage.slug);
    if (held === undefined) return row;
    return {
      ...row,
      stage: {
        ...row.stage,
        positionX: held.stage.positionX ?? null,
        positionY: held.stage.positionY ?? null,
      },
    };
  });
}
