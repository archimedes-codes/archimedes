import { beforeEach, describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { useInteractive } from "../store/interactive";
import { useSessions } from "../store/sessions";
import { resetStores } from "../test/resetStores";
import { SessionStatsCard } from "./SessionStatsCard";

describe("SessionStatsCard", () => {
  beforeEach(() => {
    resetStores();
  });

  it("renders nothing when there is neither cost nor active duration", () => {
    const { container } = render(
      <SessionStatsCard sessionId="s1" messages={[]} />,
    );
    expect(container.firstChild).toBeNull();
  });

  it("renders labelled Cost with token breakdown and Active time", () => {
    useInteractive.getState().applyCost("s1", {
      costUsd: 0.15,
      inputTokens: 12_400,
      outputTokens: 1_500,
      cacheReadTokens: 8_200,
    });
    const messages = [
      { kind: "user" as const, text: "do work", at: 1_000 },
      { kind: "agent-text" as const, messageId: "m1", text: "done", at: 66_000 },
    ];

    render(<SessionStatsCard sessionId="s1" messages={messages} />);

    expect(screen.getByText("Cost")).toBeTruthy();
    expect(screen.getByTestId("session-cost").textContent).toBe("$0.15");
    const tokens = screen.getByTestId("session-tokens");
    expect(tokens.textContent).toContain("12k in");
    expect(tokens.textContent).toContain("1.5k out");
    expect(tokens.textContent).toContain("8.2k cached");

    expect(screen.getByText("Active time")).toBeTruthy();
    expect(screen.getByTestId("session-duration").textContent).toBe("1m 05s");
  });

  it("renders Active time alone when cost is unknown", () => {
    const messages = [
      { kind: "user" as const, text: "do work", at: 1_000 },
      { kind: "agent-text" as const, messageId: "m2", text: "done", at: 16_000 },
    ];
    useSessions.setState({ activeSessionId: "s1" });

    render(<SessionStatsCard sessionId="s1" messages={messages} />);

    expect(screen.queryByTestId("session-cost")).toBeNull();
    expect(screen.getByTestId("session-duration").textContent).toBe("15s");
  });
});
