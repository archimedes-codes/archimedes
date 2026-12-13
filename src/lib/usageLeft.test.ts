import { describe, expect, it } from "vitest";
import { pickUsageForModel, usageLeftRampFor } from "./usageLeft";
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
