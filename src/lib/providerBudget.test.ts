import { describe, expect, it } from "vitest";
import {
  budgetRemainingPercent,
  budgetRowLabel,
  summarizeProviderBudget,
} from "./providerBudget";
import type { ProviderBudgetRowDto } from "./tauri";

function makeRow(
  overrides: Partial<ProviderBudgetRowDto> = {},
): ProviderBudgetRowDto {
  return {
    level: "key",
    entitled: true,
    label: null,
    spend: 3.86,
    maxBudget: 9.96,
    remaining: 6.1,
    budgetResetAt: null,
    ...overrides,
  };
}

describe("summarizeProviderBudget", () => {
  it("returns null when rows are absent or carry no figures", () => {
    expect(summarizeProviderBudget(undefined)).toBeNull();
    expect(summarizeProviderBudget([])).toBeNull();
    expect(
      summarizeProviderBudget([
        makeRow({ spend: null, maxBudget: null, remaining: null }),
      ]),
    ).toBeNull();
  });

  it("computes remaining percentage and orders key before user and team", () => {
    const team = makeRow({
      level: "team",
      label: "platform",
      spend: 20,
      maxBudget: 100,
      remaining: 80,
    });
    const key = makeRow({
      level: "key",
      spend: 3.86,
      maxBudget: 9.96,
      remaining: 6.1,
    });
    const summary = summarizeProviderBudget([team, key]);
    expect(summary).not.toBeNull();
    expect(summary?.primaryRow.level).toBe("key");
    expect(summary?.remainingPercent).toBe(61);
    expect(summary?.rows.map((r) => r.level)).toEqual(["key", "team"]);
  });

  it("clamps remaining percentage to [0, 100] and returns null when unlimited", () => {
    expect(
      budgetRemainingPercent(
        makeRow({ spend: 12, maxBudget: 10, remaining: -2 }),
      ),
    ).toBe(0);
    expect(
      budgetRemainingPercent(
        makeRow({ spend: 0, maxBudget: 10, remaining: 12 }),
      ),
    ).toBe(100);
    expect(
      budgetRemainingPercent(
        makeRow({ spend: 3.86, maxBudget: null, remaining: null }),
      ),
    ).toBeNull();
  });

  it("formats row labels cleanly with or without a label", () => {
    expect(budgetRowLabel(makeRow({ level: "key", label: null }))).toBe("Key");
    expect(budgetRowLabel(makeRow({ level: "team", label: "eng" }))).toBe(
      "Team · eng",
    );
    expect(budgetRowLabel(makeRow({ level: "user", label: "  " }))).toBe(
      "User",
    );
  });
});
