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
  it("shows green working, then blue finished, on an INACTIVE tab only; selecting clears it", () => {
    useSessions.setState({
      spaces: [space("/w/alpha"), space("/w/beta")],
      activeSpacePath: "/w/alpha",
      sessions: [info("s-alpha", "/w/alpha"), info("s-beta", "/w/beta")],
      inTurn: { "s-alpha": true, "s-beta": true },
    });
    render(<SpaceTabs />);

    // The active tab never carries a dot, even while working.
    expect(markOf("alpha")).toBeNull();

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
    expect(done?.getAttribute("data-indicator")).toBe("notification");
    expect(done?.className).toContain("bg-icon-blue");
    expect(screen.getByRole("tab", { name: "beta" }).getAttribute("title")).toContain("finished");

    fireEvent.click(screen.getByRole("tab", { name: "beta" }));
    expect(markOf("beta")).toBeNull();
  });

  it("the dot stands in for the ✕ and yields to it on hover", () => {
    useSessions.setState({
      spaces: [space("/w/alpha"), space("/w/beta")],
      activeSpacePath: "/w/alpha",
      sessions: [info("s-beta", "/w/beta")],
      inTurn: { "s-beta": true },
    });
    render(<SpaceTabs />);
    const dot = markOf("beta")!;
    const betaClose = screen.getByRole("button", { name: "Close beta" });
    const alphaClose = screen.getByRole("button", { name: "Close alpha" });
    // Inactive tab with a dot: the ✕ is hidden until the pill is hovered/focused,
    // and the dot is hidden by that same hover.
    expect(betaClose.className).toContain("invisible");
    expect(betaClose.className).toContain("group-hover:visible");
    expect(dot.className).toContain("group-hover:hidden");
    // The active tab keeps a plain, always-visible ✕.
    expect(alphaClose.className).not.toContain("invisible");
  });

  it("shows the orange action dot instead of green when an inactive Space's session is waiting", () => {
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
    expect(dot?.getAttribute("data-indicator")).toBe("action");
    expect(dot?.className).toContain("bg-warning");
    expect(screen.getByRole("tab", { name: "beta" }).getAttribute("title")).toContain(
      "waiting for you",
    );
  });

  it("an active Space waiting on the user shows no dot", () => {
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
    expect(markOf("alpha")).toBeNull();
  });
});
