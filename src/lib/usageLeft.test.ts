import { describe, expect, it } from "vitest";
import {
  bucketWindowLabel,
  formatBucketReset,
  pickUsageForModel,
  usageLeftRampFor,
  windowRank,
} from "./usageLeft";
import type { ExternalHarnessUsageDto } from "./tauri";

const SAMPLE_USAGE: ExternalHarnessUsageDto = {
  harnessId: "antigravity",
  groups: [
    {
      name: "Gemini Models",
      buckets: [
        {
          id: "gemini-weekly",
          name: "Weekly Limit Remaining",
          window: "weekly",
          remainingFraction: 0.951,
        },
        {
          id: "gemini-5h",
          name: "Five Hour Limit Remaining",
          window: "5h",
          remainingFraction: 0.805,
        },
      ],
    },
    {
      name: "Claude and GPT models",
      buckets: [
        {
          id: "3p-weekly",
          name: "Weekly Limit Remaining",
          window: "weekly",
          remainingFraction: 0.696,
        },
        {
          id: "3p-5h",
          name: "Five Hour Limit Remaining",
          window: "5h",
          remainingFraction: 1,
        },
      ],
    },
  ],
};

describe("usageLeft", () => {
  it("selects the matching model family group and its SHORTEST-WINDOW bucket", () => {
    const gemini = pickUsageForModel(SAMPLE_USAGE, "gemini-4-neon");
    expect(gemini?.groupName).toBe("Gemini Models");
    expect(gemini?.remainingPercent).toBe(81);
    expect(gemini?.primaryBucket.id).toBe("gemini-5h");

    const claude = pickUsageForModel(SAMPLE_USAGE, "claude-opus-5-5");
    expect(claude?.groupName).toBe("Claude and GPT models");
    // THE 5h BUCKET, NOT THE TIRER WEEKLY ONE. This is the user's report: the
    // weekly limit (69.6%) is more exhausted than the 5h one (100%), and the old
    // lowest-`remainingFraction` rule drew the weekly bar — so the number beside
    // "resets in days" was a weekly figure with no label saying so. The bar's
    // subject is now the immediate limit, whichever way the fractions fall.
    expect(claude?.remainingPercent).toBe(100);
    expect(claude?.primaryBucket.id).toBe("3p-5h");

    // Unmatched models must return null rather than displaying another family's quota.
    expect(pickUsageForModel(SAMPLE_USAGE, "unknown-model-x")).toBeNull();
  });

  it("orders the tooltip's buckets shortest-window first, whichever is emptier", () => {
    const claude = pickUsageForModel(SAMPLE_USAGE, "claude-opus-5-5");
    // The weekly bucket is FIRST IN THE FIXTURE and emptiest, and still ranks
    // second: the order is the window's, not the balance's.
    expect(claude?.buckets.map((b) => b.id)).toEqual(["3p-5h", "3p-weekly"]);
    const gemini = pickUsageForModel(SAMPLE_USAGE, "gemini-4-neon");
    expect(gemini?.buckets.map((b) => b.id)).toEqual([
      "gemini-5h",
      "gemini-weekly",
    ]);
  });

  it("ranks a window by its UNIT, and never lets an unknown string win", () => {
    // The rungs are UNITS, in order of length: minutes (0) < hours (1) < days
    // (2) < weeks (3) < months (4). `"5h"` is an HOUR window, so it is rung 1 —
    // `"300m"` (the same limit spelled in minutes) is rung 0, and both outrank a
    // weekly bucket. Written from the function's own ladder, not from the
    // fixture's vocabulary: an earlier draft of this test asserted `5h → 0` and
    // reddened, which is the ladder being read correctly and the guess being wrong.
    expect(windowRank("5h")).toBe(1);
    expect(windowRank("300m")).toBe(0);
    expect(windowRank("1h")).toBe(1);
    expect(windowRank("daily")).toBe(2);
    expect(windowRank("1h")).toBeLessThan(windowRank("weekly"));
    expect(windowRank("daily")).toBeLessThan(windowRank("weekly"));
    expect(windowRank("weekly")).toBeLessThan(windowRank("monthly"));
    expect(windowRank("1mo")).toBe(4);
    expect(windowRank("3mo")).toBe(4);
    // An unparsable window is NOT evidence of a short one — it ranks behind
    // every real window, so a mis-parse cannot silently become the bar's subject.
    expect(windowRank("")).toBe(99);
    expect(windowRank(undefined)).toBe(99);
    expect(windowRank("something else")).toBe(99);
    expect(windowRank("weekly")).toBeGreaterThan(windowRank("5h"));
  });

  it("uses an inverted color ramp as usage left drains toward 0%", () => {
    expect(usageLeftRampFor(80).fill).toBe("bg-success");
    expect(usageLeftRampFor(35).fill).toBe("bg-caution");
    expect(usageLeftRampFor(15).fill).toBe("bg-warning");
    expect(usageLeftRampFor(5).fill).toBe("bg-destructive");
  });
});

/**
 * The RESET half of the usage tooltip. The harness has always shipped
 * `reset_time` per bucket (`ExternalUsageBucketDto`, parsed in
 * `src-tauri/src/agent/acp/usage.rs`) and nothing rendered it, so the bar
 * answered "how much is left" and never "when does it come back".
 *
 * `now` is injected rather than faked: the arithmetic is the only thing under
 * test, and a `vi.setSystemTime` here would also move the `toLocaleString` arm
 * (which is locale- and TZ-dependent) for no gain.
 */
describe("formatBucketReset (the quota reset countdown)", () => {
  // Local noon on Dec 13, 2026 — pinned in the host's OWN zone so same-day
  // (+2h), next-week (+7d) and next-year (+25d) arms are deterministic on every
  // CI runner regardless of TZ.
  const NOW = new Date(2026, 11, 13, 12, 0, 0).getTime();
  const iso = (msFromNow: number) => new Date(NOW + msFromNow).toISOString();
  const HOUR = 3_600_000;

  it("shows countdown + time only when the reset falls on the same local day", () => {
    const at = NOW + 2 * HOUR + 17 * 60_000;
    const line = formatBucketReset(iso(2 * HOUR + 17 * 60_000), NOW);
    const expectedTime = new Date(at).toLocaleTimeString("en-US", {
      timeStyle: "short",
    });
    expect(line).toBe(`resets in 2h 17m · ${expectedTime}`);
    // Same day drops both date and year so the tooltip row stays compact.
    expect(line).not.toContain("2026");
    expect(line).not.toContain("Dec");
  });

  it("shows countdown + month/day/time (no year) for another day in the same year", () => {
    const at = NOW + 7 * 24 * HOUR + 3 * HOUR;
    const line = formatBucketReset(iso(7 * 24 * HOUR + 3 * HOUR), NOW);
    const expectedDate = new Date(at).toLocaleDateString("en-US", {
      month: "short",
      day: "numeric",
    });
    const expectedTime = new Date(at).toLocaleTimeString("en-US", {
      timeStyle: "short",
    });
    expect(line).toBe(`resets in 7d 3h · ${expectedDate}, ${expectedTime}`);
    expect(line).not.toContain("2026");
  });

  it("includes the year when the reset crosses into a different calendar year", () => {
    const at = NOW + 25 * 24 * HOUR;
    const line = formatBucketReset(iso(25 * 24 * HOUR), NOW);
    const expectedDate = new Date(at).toLocaleDateString("en-US", {
      month: "short",
      day: "numeric",
      year: "numeric",
    });
    const expectedTime = new Date(at).toLocaleTimeString("en-US", {
      timeStyle: "short",
    });
    expect(line).toBe(`resets in 25d 0h · ${expectedDate}, ${expectedTime}`);
    expect(line).toContain("2027");
  });

  it("sub-minute stamps read as 0m rather than disappearing", () => {
    const at = NOW + 30_000;
    const expectedTime = new Date(at).toLocaleTimeString("en-US", {
      timeStyle: "short",
    });
    expect(formatBucketReset(iso(30_000), NOW)).toBe(
      `resets in 0m · ${expectedTime}`,
    );
  });

  it("a 5h and a weekly bucket take the hour and day countdown arms", () => {
    // The shapes `agy usage --json` actually returns: a five-hour window and a
    // weekly one.
    expect(formatBucketReset(iso(4 * HOUR + 55 * 60_000), NOW)).toMatch(
      /^resets in 4h 55m · /,
    );
    expect(formatBucketReset(iso(9 * 24 * HOUR + 3 * HOUR), NOW)).toMatch(
      /^resets in 9d 3h · /,
    );
  });

  it("a stamp already in the past clamps to 0m instead of going negative", () => {
    // The snapshot may be minutes old, so this is a state, not an error.
    const line = formatBucketReset(iso(-40 * 60_000), NOW);
    expect(line).toMatch(/^resets in 0m · /);
    expect(line).not.toContain("-");
  });

  it("is undefined for an absent, empty or unparseable stamp (the caller drops the line)", () => {
    expect(formatBucketReset(undefined, NOW)).toBeUndefined();
    expect(formatBucketReset("", NOW)).toBeUndefined();
    expect(formatBucketReset("not-a-date", NOW)).toBeUndefined();
  });
});

/**
 * THE CARD'S LEFT COLUMN. The harness's bucket names are
 * `"Five Hour Limit Remaining"` / `"Weekly Limit Remaining"`, and printing one
 * verbatim next to a percentage and a countdown repeats three facts to say one:
 * "Limit" (the whole card is limits), "Remaining" (the figure is a percentage
 * REMAINING, and the bar draws it), and the window (the only part nothing else
 * carries). `bucketWindowLabel` keeps the window and drops the rest.
 */
describe("bucketWindowLabel (the window, in the harness's own words)", () => {
  it("pluralises a counted window and title-cases single-word windows", () => {
    expect(bucketWindowLabel({ window: "5h" })).toBe("5 hours");
    expect(bucketWindowLabel({ window: "1h" })).toBe("1 hour");
    expect(bucketWindowLabel({ window: "30m" })).toBe("30 minutes");
    expect(bucketWindowLabel({ window: "2 days" })).toBe("2 days");
    // No count in front, so there is nothing to pluralise: title-cased so it
    // reads cleanly alongside the group header and counted windows (not raw
    // lowercase `weekly` and never a synthesised `weeklys`).
    expect(bucketWindowLabel({ window: "weekly" })).toBe("Weekly");
    expect(bucketWindowLabel({ window: "monthly" })).toBe("Monthly");
    expect(bucketWindowLabel({ window: "daily" })).toBe("Daily");
    // The spaced arm pluralises a count the strict arms would miss.
    expect(bucketWindowLabel({ window: "5 hour" })).toBe("5 hours");
  });

  it("falls back to the NAME when the window is empty or unrecognisable", () => {
    // An empty or unknown window is unrankable, not an error — the row must
    // still say something true rather than printing nothing beside the figure.
    expect(
      bucketWindowLabel({
        window: "",
        name: "Five Hour Limit Remaining",
      }),
    ).toBe("Five Hour Limit Remaining");
    expect(
      bucketWindowLabel({
        window: undefined,
        name: "Five Hour Limit Remaining",
      }),
    ).toBe("Five Hour Limit Remaining");
    expect(
      bucketWindowLabel({
        window: "per-request",
        name: "Five Hour Limit Remaining",
      }),
    ).toBe("Five Hour Limit Remaining");
    // And a nameless one still returns a STRING — `undefined` reaching the card
    // is what a partial-literal test argument crashed on first.
    expect(bucketWindowLabel({ window: "per-request" })).toBe("");
    expect(bucketWindowLabel({})).toBe("");
  });

  it("reads the SAME vocabulary `windowRank` orders by", () => {
    // The two functions must agree on what a window string means: one orders the
    // rows, the other labels them. A window that ranks but does not label (or
    // the reverse) would put the right row in the wrong words.
    for (const w of ["30m", "5h", "1h", "2 days", "weekly", "monthly"]) {
      expect(windowRank(w), `${w} must rank`).toBeLessThan(99);
      // It must also LABEL — i.e. not fall through to the name. A window that
      // ranks but does not label would put the right row in the wrong words.
      const label = bucketWindowLabel({ window: w, name: "NAME" });
      expect(label, `${w} must label`).not.toBe("NAME");
      expect(label, `${w} must be non-empty`).toBeTruthy();
    }
  });
});
