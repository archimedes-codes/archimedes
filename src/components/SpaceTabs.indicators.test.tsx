import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useSessions } from "../store/sessions";
import { usePermissions } from "../store/permissions";
import { makeSessionRow, makeSpaceRow } from "../test/fixtures";
import { resetModuleFlags, resetStores } from "../test/resetStores";
import SpaceTabs from "./SpaceTabs";

const space = (path: string) => makeSpaceRow({ path });
const info = (sessionId: string, cwd: string) =>
  makeSessionRow({ sessionId, cwd });

/** The dot lives in the pill (the tab's parent), beside the ✕. */
const markOf = (name: string) =>
  screen
    .getByRole("tab", { name })
    .parentElement!.querySelector('[data-testid="space-tab-mark"]');

beforeEach(() => {
  resetStores();
  resetModuleFlags();
});

afterEach(() => {
  cleanup();
  resetStores();
});

describe("SpaceTabs — traffic-light status dots", () => {
  it("shows green working on active and inactive tabs, blue finished on inactive, and settles to idle on select", () => {
    useSessions.setState({
      spaces: [space("/w/alpha"), space("/w/beta")],
      activeSpacePath: "/w/alpha",
      sessions: [info("s-alpha", "/w/alpha"), info("s-beta", "/w/beta")],
      inTurn: { "s-alpha": true, "s-beta": true },
    });
    render(<SpaceTabs />);

    // The active tab ALSO displays its live traffic-light dot when not hovered.
    const alphaWorking = markOf("alpha");
    expect(alphaWorking?.getAttribute("data-indicator")).toBe("working");
    expect(alphaWorking?.className).toContain("bg-success");

    const working = markOf("beta");
    expect(working?.getAttribute("data-indicator")).toBe("working");
    expect(working?.className).toContain("bg-success");
    expect(screen.getByRole("tab", { name: "beta" }).querySelector('[role="status"]')).toBeNull();

    act(() => {
      // A REAL finish: `turnCompleted` writes `inTurn` and `stopReasons` in ONE
      // store write, and the dot rule is the `end_turn` whitelist (issue #193).
      useSessions.setState({
        inTurn: { "s-alpha": true, "s-beta": false },
        stopReasons: { "s-beta": "end_turn" },
      });
    });
    const done = markOf("beta");
    expect(done?.getAttribute("data-indicator")).toBe("attention");
    expect(done?.className).toContain("bg-attention");
    expect(screen.getByRole("tab", { name: "beta" }).getAttribute("title")).toContain("finished");

    // Selecting beta clears its unseen-finished notification and returns it to idle.
    fireEvent.click(screen.getByRole("tab", { name: "beta" }));
    const settled = markOf("beta");
    expect(settled?.getAttribute("data-indicator")).toBe("idle");
    expect(settled?.className).toContain("bg-current/30");
  });

  it("every tab (active, inactive, idle, or busy) shows its traffic light at rest and yields to ✕ on hover", () => {
    useSessions.setState({
      spaces: [space("/w/alpha"), space("/w/beta")],
      activeSpacePath: "/w/alpha",
      sessions: [info("s-beta", "/w/beta")],
      inTurn: { "s-beta": true },
    });
    render(<SpaceTabs />);
    const alphaDot = markOf("alpha")!;
    const betaDot = markOf("beta")!;
    const alphaClose = screen.getByRole("button", { name: "Close alpha" });
    const betaClose = screen.getByRole("button", { name: "Close beta" });
    // At rest both tabs hide the ✕ and show the dot. Pointer hover or keyboard
    // focus reveals the ✕ and hides the dot; a mouse click's focus alone does not.
    for (const close of [alphaClose, betaClose]) {
      expect(close.className).toContain("invisible");
      expect(close.className).toContain("group-hover:visible");
      expect(close.className).toContain("group-has-[:focus-visible]:visible");
      expect(close.className).not.toContain("group-focus-within:visible");
    }
    for (const dot of [alphaDot, betaDot]) {
      expect(dot.className).toContain("group-hover:hidden");
      expect(dot.className).toContain("group-has-[:focus-visible]:hidden");
      expect(dot.className).not.toContain("group-focus-within:hidden");
    }
    expect(alphaDot.getAttribute("data-indicator")).toBe("idle");
    expect(betaDot.getAttribute("data-indicator")).toBe("working");
  });

  it("shows the attention dot instead of green when an inactive Space's session is waiting", () => {
    useSessions.setState({
      spaces: [space("/w/alpha"), space("/w/beta")],
      activeSpacePath: "/w/alpha",
      sessions: [info("s-beta", "/w/beta")],
      inTurn: { "s-beta": true },
    });
    usePermissions.setState({
      prompts: {
        "s-beta": [{ requestId: "p1", toolTitle: "bash", options: [] }],
      },
    });
    render(<SpaceTabs />);
    const dot = markOf("beta");
    expect(dot?.getAttribute("data-indicator")).toBe("attention");
    expect(dot?.className).toContain("bg-attention");
    // The dot no longer carries this (one colour for both), so the TITLE does:
    // "waiting for you" vs "finished" is information the merge would otherwise
    // destroy, and it is the accessible half of the state.
    expect(screen.getByRole("tab", { name: "beta" }).getAttribute("title")).toContain(
      "waiting for you",
    );
  });

  /**
   * TWO STATES, TWO HUES — the whole point of the change. The waiting dot and
   * the finished dot are now the SAME colour, and the title is what still tells
   * them apart. If a future change lets the tooltip collapse to one string, this
   * test is the one that says so.
   */
  it("merges the two attention reasons into one hue while the title keeps them distinct", () => {
    useSessions.setState({
      spaces: [space("/w/alpha"), space("/w/beta")],
      activeSpacePath: "/w/alpha",
      sessions: [info("s-beta", "/w/beta")],
      inTurn: { "s-beta": true },
    });
    render(<SpaceTabs />);

    // A REAL finish, so the `prev → inTurn` transition and the `end_turn`
    // whitelist both hold (issue #193's rule) — writing `inTurn: false` in the
    // INITIAL state produces no transition and the dot never lights, which is a
    // fixture bug and not a product one.
    act(() => {
      useSessions.setState({
        inTurn: { "s-beta": false },
        stopReasons: { "s-beta": "end_turn" },
      });
    });
    const finished = markOf("beta")!;
    const finishedTitle = screen.getByRole("tab", { name: "beta" }).getAttribute("title")!;
    expect(finished.getAttribute("data-indicator")).toBe("attention");
    expect(finishedTitle).toContain("finished");

    // Now a person is needed instead. Clear the unseen-finished mark by
    // selecting away and back is unnecessary: the PROMPT alone raises the
    // reason to "waiting" because `actionNeeded` outranks `hasFinished`.
    act(() => {
      usePermissions.setState({
        prompts: { "s-beta": [{ requestId: "p1", toolTitle: "bash", options: [] }] },
      });
    });
    const waiting = markOf("beta")!;
    const waitingTitle = screen.getByRole("tab", { name: "beta" }).getAttribute("title")!;
    expect(waiting.getAttribute("data-indicator")).toBe("attention");
    expect(waitingTitle).toContain("waiting for you");

    // Same HUE for both reasons...
    expect(finished.className).toBe(waiting.className);
    expect(finished.className).toContain("bg-attention");
    // ...and still two DIFFERENT titles — the information the colour merge
    // gives up is the information the title keeps.
    expect(waitingTitle).not.toBe(finishedTitle);
  });

  it("an active Space waiting on the user shows the attention dot too", () => {
    useSessions.setState({
      spaces: [space("/w/alpha")],
      activeSpacePath: "/w/alpha",
      sessions: [info("s-alpha", "/w/alpha")],
      inTurn: { "s-alpha": true },
    });
    usePermissions.setState({
      prompts: {
        "s-alpha": [{ requestId: "p1", toolTitle: "bash", options: [] }],
      },
    });
    render(<SpaceTabs />);
    const dot = markOf("alpha");
    expect(dot?.getAttribute("data-indicator")).toBe("attention");
    expect(dot?.className).toContain("bg-attention");
    expect(screen.getByRole("tab", { name: "alpha" }).getAttribute("title")).toContain(
      "waiting for you",
    );
  });
});
