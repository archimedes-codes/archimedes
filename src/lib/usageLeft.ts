import type { ExternalHarnessUsageDto, ExternalUsageBucketDto } from "./tauri";

export interface UsageLeftSummary {
  groupName: string;
  remainingPercent: number;
  primaryBucket: ExternalUsageBucketDto;
  /** Every bucket in the group, ORDERED SHORTEST-WINDOW FIRST (see `windowRank`). */
  buckets: ExternalUsageBucketDto[];
}

export interface UsageLeftRamp {
  fill: string;
  label: string;
}

/**
 * The `window` field's ordering key — the SHORTER window is the more immediate
 * limit, and the two axes that decide which one a bar should show.
 *
 * WHY IT EXISTS. A quota group carries a five-hour bucket and a weekly one, and
 * the two answer different questions: "when am I blocked next?" and "how much
 * have I burned this month?". The bar can only draw one, and picking the wrong
 * one is not neutral — it reads as a claim about the other.
 *
 * WHY NOT THE OLD RULE. `pickUsageForModel` used to pick the LOWEST
 * `remainingFraction`, on the theory that the most-constrained bucket is the
 * useful one. That is right for "am I at risk?" and wrong for a bar labelled
 * with a reset countdown: with a healthy weekly (95%) and a nearly-spent 5h
 * (32%) it shows the 5h, but the moment the WEEKLY is the tired one the bar
 * silently becomes a weekly bar — and the user reading `81%` next to
 * "resets in 6 days" cannot tell which limit they are looking at without
 * opening the tooltip. That is the reported failure.
 *
 * The rank is the WINDOW LENGTH, not the remaining fraction, so the bar's
 * subject is stable: it is always the short-term limit, and the long-term one
 * is one row down in the tooltip. Ties (no parsable window, or two buckets with
 * the same window) fall back to declaration order, so the output is deterministic
 * rather than dependent on iteration order.
 *
 * The vocabulary is the harness's own (`"5h"`, `"weekly"` in
 * `ExternalUsageBucketDto.window`, parsed from `agy usage --json`). Matching is
 * on the UNIT SUFFIX, so `"5h"`, `"1h"`, `"300m"`, `"daily"`, `"weekly"` and
 * `"monthly"` all rank, and an unrecognised string ranks LAST and never wins:
 * an unknown window is not evidence of a short one, and a mis-parse must not
 * silently change the bar's subject.
 */
export function windowRank(window: string | undefined): number {
  const w = (window ?? "").toLowerCase().trim();
  if (!w) return 99;
  // Minutes first — the finest rung, so a harness reporting `"300m"` for a
  // five-hour window still outranks a weekly one.
  if (/\dm\b/.test(w) || w.includes("minute")) return 0;
  if (/\dh\b/.test(w) || w.includes("hour")) return 1;
  if (/\dd\b/.test(w) || w.includes("day") || w.includes("dail")) return 2;
  if (w.includes("week") || w.includes("wk")) return 3;
  if (/\dmo\b/.test(w) || w.includes("month")) return 4;
  return 99;
}

/** Shortest-window first, declaration order preserved within a rank. */
function byWindowLength(a: ExternalUsageBucketDto, b: ExternalUsageBucketDto): number {
  return windowRank(a.window) - windowRank(b.window);
}

/**
 * A bucket's ONE-LINE label for the tooltip's left column: the window it
 * measures, in the harness's own words — `"5h"` → `5 hours`, `"weekly"` →
 * `Weekly`.
 *
 * WHY THE NAME IS NOT PRINTED. `ExternalUsageBucketDto.name` is
 * `"Five Hour Limit Remaining"` / `"Weekly Limit Remaining"`, and every one of
 * those names carries the same three pieces of information the rest of the card
 * already carries by construction:
 *   - "Limit" — the whole card is a limit list, and the group header names it;
 *   - "Remaining" — the figure beside it is a PERCENTAGE REMAINING (`81%`), and
 *     the bar above draws the same quantity;
 *   - "Five Hour" / "Weekly" — the one piece that is NOT redundant, because
 *     nothing else on the row says which window the figure measures.
 * So the label keeps the third and drops the other two: `5 hours  96%` instead
 * of `Five Hour Limit Remaining: 96%`. That is the whole of the redundancy the
 * user pointed at, and it is derivable rather than hand-written — a harness that
 * spells the window `"1h"` or `"daily"` gets the matching label with no code
 * change here.
 *
 * The `window` field is load-bearing for a SECOND reason already: it orders the
 * buckets (`windowRank`). A bucket with an empty window is not an error, it is
 * simply unrankable — so the label falls back to the name verbatim rather than
 * printing an empty string, and the row still says something true.
 */
export function bucketWindowLabel(bucket: {
  window?: string;
  name?: string;
}): string {
  const w = (bucket.window ?? "").toLowerCase().trim();
  // Minutes / hours / days carry a count, so they are pluralised by value; the
  // week-and-longer rungs are adverbs in this harness's vocabulary and are
  // already readable as-is.
  const minutes = /^(\d+)\s*m(?:in(?:ute)?s?)?$/.exec(w);
  if (minutes) return pluralise(Number(minutes[1]), "minute");
  const hours = /^(\d+)\s*h(?:ou?rs?|r)?$/.exec(w);
  if (hours) return pluralise(Number(hours[1]), "hour");
  const days = /^(\d+)\s*d(?:ay?s?)?$/.exec(w);
  if (days) return pluralise(Number(days[1]), "day");
  if (!w) return bucket.name ?? "";
  // A spaced count the strict arms above miss: `"5 hour"` → `5 hours`. A word
  // with NO count in front of it (`weekly`, `monthly`, `daily`) is title-cased
  // so it reads cleanly alongside the header and counted rows (never
  // pluralised into `monthlys`, and never raw lowercase `weekly`).
  const spaced = /^(\d+)\s*(\w+)$/.exec(w);
  if (spaced) {
    return `${spaced[1]} ${spaced[2]}${spaced[2]!.endsWith("s") ? "" : "s"}`;
  }
  if (/^\w+$/.test(w)) return `${w[0]!.toUpperCase()}${w.slice(1)}`;
  // Unrecognised: the name is the only honest fallback, and an empty one still
  // must not print `undefined` beside the figure.
  return bucket.name ?? "";
}

function pluralise(count: number, unit: string): string {
  return `${count} ${unit}${count === 1 ? "" : "s"}`;
}

/**
 * Pick the quota group matching `modelId` (e.g. `gemini-4-neon` → `Gemini Models`,
 * `claude-opus-5-5` → `Claude and GPT models`) and return its MOST IMMEDIATE
 * bucket (the shortest quota window) alongside every bucket in the group,
 * shortest window first.
 *
 * The subject is the WINDOW LENGTH, not the emptiest bucket — see
 * `windowRank` for the failure the previous lowest-fraction rule produced.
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
    if (gname === "codex") return true;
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

  // ORDERED, not mutated in place: `buckets` is a stored field of the DTO and a
  // sort would reorder the harness's own array.
  const ordered = [...group.buckets].sort(byWindowLength);
  // The bar's subject is the SHORTEST window, not the emptiest bucket — see
  // `windowRank` for why the old lowest-fraction rule made the bar's subject
  // change under the user.
  const primary = ordered[0]!;

  const remainingPercent = Math.max(
    0,
    Math.min(100, Math.round(primary.remainingFraction * 100)),
  );

  return {
    groupName: group.name,
    remainingPercent,
    primaryBucket: primary,
    buckets: ordered,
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
 * A quota bucket's RESET instant as one compact line — the "when does this come
 * back" half of the usage tooltip.
 *
 * THE WIRE VALUE IS A RAW ISO8601 (`reset_time` in
 * `src-tauri/src/agent/acp/usage.rs`'s `ExternalUsageBucketDto`, e.g.
 * `2026-12-13T15:26:22Z`). Printing that verbatim asks the reader to convert a
 * UTC timestamp into their own local time in their head, so the countdown leads
 * and a compact local instant follows after `·`:
 *   - same local day: `resets in 3h 54m · 9:26 PM` (drops redundant date/year)
 *   - another day in the same year: `resets in 6d 16h · Dec 20, 9:44 AM`
 *   - another calendar year: `resets in 6d 16h · Jan 5, 2027, 9:44 AM`
 *
 * `undefined` for an absent / empty / unparseable stamp, so the caller drops
 * the cell rather than printing "resets undefined". A stamp that is ALREADY
 * past clamps to `0m` rather than going negative (the harness snapshot may be
 * minutes old).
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
  const instant = formatResetInstant(at, now);
  // Clamped, NOT signed: a negative diff means the stamp is behind us (see above).
  const remaining = Math.max(0, diff);
  const mins = Math.floor(remaining / 60_000);
  if (mins < 60) {
    return `resets in ${Math.max(0, mins)}m · ${instant}`;
  }
  const hours = Math.floor(mins / 60);
  if (hours < 48) {
    return `resets in ${hours}h ${mins % 60}m · ${instant}`;
  }
  const days = Math.floor(hours / 24);
  return `resets in ${days}d ${hours % 24}h · ${instant}`;
}

function formatResetInstant(at: number, now: number): string {
  const atDate = new Date(at);
  const nowDate = new Date(now);
  const time = atDate.toLocaleTimeString("en-US", { timeStyle: "short" });
  const sameYear = atDate.getFullYear() === nowDate.getFullYear();
  const sameDay =
    sameYear &&
    atDate.getMonth() === nowDate.getMonth() &&
    atDate.getDate() === nowDate.getDate();
  if (sameDay) return time;
  const date = atDate.toLocaleDateString(
    "en-US",
    sameYear
      ? { month: "short", day: "numeric" }
      : { month: "short", day: "numeric", year: "numeric" },
  );
  return `${date}, ${time}`;
}
