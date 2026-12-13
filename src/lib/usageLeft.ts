import type { ExternalHarnessUsageDto, ExternalUsageBucketDto } from "./tauri";

export interface UsageLeftSummary {
  groupName: string;
  remainingPercent: number;
  primaryBucket: ExternalUsageBucketDto;
  buckets: ExternalUsageBucketDto[];
}

export interface UsageLeftRamp {
  fill: string;
  label: string;
}

/**
 * Pick the quota group matching `modelId` (e.g. `gemini-4-neon` → `Gemini Models`,
 * `claude-opus-5-5` → `Claude and GPT models`) and return its most constraining
 * (lowest `remainingFraction`) bucket alongside all buckets for tooltip display.
 */
export function pickUsageForModel(
  usage: ExternalHarnessUsageDto | null | undefined,
  modelId: string,
): UsageLeftSummary | null {
  if (!usage || usage.groups.length === 0) return null;
  const lower = modelId.toLowerCase();

  const group = usage.groups.find((g) => {
    const gname = g.name.toLowerCase();
    const gdesc = (g.description ?? "").toLowerCase();
    if (lower.includes("gemini") || lower.includes("orchestrator")) {
      return gname.includes("gemini") || gdesc.includes("gemini");
    }
    if (
      lower.includes("claude") ||
      lower.includes("gpt") ||
      lower.includes("opus") ||
      lower.includes("sonnet")
    ) {
      return gname.includes("claude") || gname.includes("gpt");
    }
    return gdesc.includes(lower);
  });

  if (!group || group.buckets.length === 0) return null;

  let primary = group.buckets[0];
  for (const b of group.buckets) {
    if (b.remainingFraction < primary.remainingFraction) {
      primary = b;
    }
  }

  const remainingPercent = Math.max(
    0,
    Math.min(100, Math.round(primary.remainingFraction * 100)),
  );

  return {
    groupName: group.name,
    remainingPercent,
    primaryBucket: primary,
    buckets: group.buckets,
  };
}

/**
 * Inverted color ramp for "usage left": 100% left is green, draining down
 * toward 0% red (the mirror of `contextRampFor`).
 */
export function usageLeftRampFor(remainingPercent: number): UsageLeftRamp {
  if (remainingPercent >= 50) {
    return { fill: "bg-success", label: "text-success" };
  }
  if (remainingPercent >= 25) {
    return { fill: "bg-caution", label: "text-caution" };
  }
  if (remainingPercent >= 10) {
    return { fill: "bg-warning", label: "text-warning" };
  }
  return { fill: "bg-destructive", label: "text-destructive" };
}

/**
 * A quota bucket's RESET instant as one line of prose — the "when does this come
 * back" half of the usage tooltip.
 *
 * THE WIRE VALUE IS A RAW ISO8601 (`reset_time` in
 * `src-tauri/src/agent/acp/usage.rs`'s `ExternalUsageBucketDto`, e.g.
 * `2026-12-13T15:26:22Z`). Printing that verbatim asks the reader to convert a
 * UTC timestamp into their own local time in their head, which is not what a
 * glance at a draining bar is for — so the countdown leads and the exact instant
 * follows in the reader's own zone.
 *
 * `undefined` for an absent / empty / unparseable stamp, so the caller drops the
 * line rather than printing "resets undefined". A stamp that is ALREADY past is
 * not treated as an error either: the harness's own snapshot may be minutes old,
 * so the countdown is clamped at zero and the absolute instant still says what
 * happened.
 *
 * WHY THE FUTURE ARM IS NOT `sessionTime.ts`'s. `relativeTimeFromInstant`
 * (`src/lib/sessionTime.ts`) is the app's one owner of relative buckets and it
 * is deliberately PAST-only — a future instant falls into its `<60s` arm and
 * prints `now`, which is right for "last activity" and exactly wrong for a reset.
 * A reset is a countdown, so this function owns the future side instead of
 * bending a shared rule that four other surfaces read; the two never meet on the
 * same value.
 */
export function formatBucketReset(
  resetTime: string | undefined,
  now: number = Date.now(),
): string | undefined {
  if (!resetTime) return undefined;
  const at = Date.parse(resetTime);
  if (Number.isNaN(at)) return undefined;
  const diff = at - now;
  const instant = `on ${new Date(at).toLocaleString("en-US", {
    dateStyle: "medium",
    timeStyle: "short",
  })}`;
  // Clamped, NOT signed: a negative diff means the stamp is behind us (see above).
  const remaining = Math.max(0, diff);
  const mins = Math.floor(remaining / 60_000);
  if (mins < 60) {
    return `resets in ${Math.max(0, mins)}m ${instant}`;
  }
  const hours = Math.floor(mins / 60);
  if (hours < 48) {
    return `resets in ${hours}h ${mins % 60}m ${instant}`;
  }
  const days = Math.floor(hours / 24);
  return `resets in ${days}d ${hours % 24}h ${instant}`;
}
