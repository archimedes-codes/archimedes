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

  const group =
    usage.groups.find((g) => {
      const gname = g.name.toLowerCase();
      const gdesc = (g.description ?? "").toLowerCase();
      if (lower.includes("gemini") || lower.includes("orchestrator")) {
        return gname.includes("gemini") || gdesc.includes("gemini");
      }
      if (lower.includes("claude") || lower.includes("gpt") || lower.includes("opus") || lower.includes("sonnet")) {
        return gname.includes("claude") || gname.includes("gpt");
      }
      return gdesc.includes(lower);
    }) ?? usage.groups[0];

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
