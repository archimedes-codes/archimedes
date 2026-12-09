import { describe, expect, it } from "vitest";
import type { Message } from "./sessionTypes";
import {
  computeActiveAgentDurationMs,
  formatCompactTokens,
  formatDurationMs,
} from "./sessionDuration";

describe("computeActiveAgentDurationMs", () => {
  it("returns 0 for empty or user-only messages when idle", () => {
    expect(computeActiveAgentDurationMs([], false, 10_000)).toBe(0);
    const msgs: Message[] = [{ kind: "user", text: "hi", at: 1000 }];
    expect(computeActiveAgentDurationMs(msgs, false, 10_000)).toBe(0);
  });

  it("sums only active agent turns and excludes idle gaps between turns", () => {
    const msgs: Message[] = [
      // Turn 1: 1000 -> 6000 = 5s
      { kind: "user", text: "first", at: 1_000 },
      { kind: "agent-text", messageId: "m1", text: "reply 1", at: 6_000 },
      // 10 minutes idle gap (excluded!)
      // Turn 2: 606_000 -> 621_000 = 15s
      { kind: "user", text: "second", at: 606_000 },
      { kind: "agent-text", messageId: "m2", text: "reply 2", at: 621_000 },
    ];
    expect(computeActiveAgentDurationMs(msgs, false, 900_000)).toBe(20_000);
  });

  it("includes live elapsed time for an in-progress turn", () => {
    const msgs: Message[] = [
      { kind: "user", text: "first", at: 1_000 },
      { kind: "agent-text", messageId: "m1", text: "reply 1", at: 6_000 },
      { kind: "user", text: "second", at: 20_000 },
    ];
    expect(computeActiveAgentDurationMs(msgs, true, 32_000)).toBe(17_000);
  });
});

describe("formatDurationMs", () => {
  it("formats sub-second, seconds, minutes, and hours cleanly", () => {
    expect(formatDurationMs(0)).toBeNull();
    expect(formatDurationMs(400)).toBe("<1s");
    expect(formatDurationMs(12_000)).toBe("12s");
    expect(formatDurationMs(125_000)).toBe("2m 05s");
    expect(formatDurationMs(3_900_000)).toBe("1h 05m");
  });
});

describe("formatCompactTokens", () => {
  it("formats token counts compactly", () => {
    expect(formatCompactTokens(420)).toBe("420");
    expect(formatCompactTokens(1_450)).toBe("1.4k");
    expect(formatCompactTokens(24_300)).toBe("24k");
    expect(formatCompactTokens(1_250_000)).toBe("1.3M");
  });
});
