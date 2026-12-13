import { describe, expect, it } from "vitest";
import {
  formatBucketReset,
  pickUsageForModel,
  usageLeftRampFor,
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
  it("selects the matching model family group and most constraining bucket", () => {
    const gemini = pickUsageForModel(SAMPLE_USAGE, "gemini-4-neon");
    expect(gemini?.groupName).toBe("Gemini Models");
    expect(gemini?.remainingPercent).toBe(81);
    expect(gemini?.primaryBucket.id).toBe("gemini-5h");

    const claude = pickUsageForModel(SAMPLE_USAGE, "claude-opus-5-5");
    expect(claude?.groupName).toBe("Claude and GPT models");
    expect(claude?.remainingPercent).toBe(70);
    expect(claude?.primaryBucket.id).toBe("3p-weekly");

    // Unmatched models must return null rather than displaying another family's quota.
    expect(pickUsageForModel(SAMPLE_USAGE, "unknown-model-x")).toBeNull();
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
  // A fixed instant every case is measured against, so the buckets are exact.
  const NOW = Date.parse("2026-12-11T12:00:00Z");
  const iso = (msFromNow: number) => new Date(NOW + msFromNow).toISOString();
  const HOUR = 3_600_000;

  it("counts down in minutes under an hour, and names the instant in the reader's zone", () => {
    const line = formatBucketReset(iso(2 * HOUR + 17 * 60_000), NOW);
    expect(line).toMatch(/^resets in 2h 17m on /);
    // The exact instant is the arm a countdown cannot replace, and it is
    // rendered in the LOCAL zone (the wire value is UTC).
    expect(line).toContain(
      new Date(NOW + 2 * HOUR + 17 * 60_000).toLocaleString("en-US", {
        dateStyle: "medium",
        timeStyle: "short",
      }),
    );
  });

  it("sub-minute stamps read as 0m rather than disappearing", () => {
    expect(formatBucketReset(iso(30_000), NOW)).toMatch(/^resets in 0m on /);
  });

  it("a 5h and a weekly bucket take different arms (the two the harness ships)", () => {
    // The shapes `agy usage --json` actually returns: a five-hour window and a
    // weekly one, ~9 days apart.
    expect(formatBucketReset(iso(4 * HOUR + 55 * 60_000), NOW)).toMatch(
      /^resets in 4h 55m on /,
    );
    expect(formatBucketReset(iso(9 * 24 * HOUR + 3 * HOUR), NOW)).toMatch(
      /^resets in 9d 3h on /,
    );
  });

  it("a stamp already in the past clamps to 0m instead of going negative", () => {
    // The snapshot may be minutes old, so this is a state, not an error.
    const line = formatBucketReset(iso(-40 * 60_000), NOW);
    expect(line).toMatch(/^resets in 0m on /);
    expect(line).not.toContain("-");
  });

  it("is undefined for an absent, empty or unparseable stamp (the caller drops the line)", () => {
    expect(formatBucketReset(undefined, NOW)).toBeUndefined();
    expect(formatBucketReset("", NOW)).toBeUndefined();
    expect(formatBucketReset("not-a-date", NOW)).toBeUndefined();
  });
});
