import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import SubagentDetailHost from "./SubagentDetailHost";
import { useSubagents } from "../store/subagents";
import { useSubagentSelection } from "../store/subagentSelection";
import { useInteractive } from "../store/interactive";
import { usePermissions } from "../store/permissions";
import { useSessions } from "../store/sessions";
import * as statusIconModule from "./SubagentStatusIcon";
import { unmatchedAgentTooltip } from "../lib/subagentActivity";

// NO `vi.mock("../lib/tauri")` here on purpose. This file used to mock
// `respondInteractiveRequest` / `respondPermission`, which implied the sheet
// hosts prompt cards and could answer them — the inference the render-site
// partition removed when the transcript stopped rendering gates (see
// `SubagentTranscript`'s doc: a gate
// rendered there is a bug). Nothing this file renders reaches IPC, so the mock
// is gone rather than kept as a hint of a capability the component no longer
// has. If a gate ever DOES render inside the sheet, this file needs the mock
// back — and `App.test.tsx`'s sheet pin fails first, because that is a third
// render site.

const entry = {
  sessionId: "sub1",
  parentSessionId: "main1",
  agentName: "reviewer",
  task: "review the diff",
  status: "running" as const,
};

const otherEntry = {
  sessionId: "sub2",
  parentSessionId: "main1",
  agentName: "explorer",
  task: "explore the codebase",
  status: "running" as const,
};

/** Seed the selection and flush the re-render. */
function select(id: string | null): void {
  act(() => {
    useSubagentSelection.getState().select(id);
  });
}

/**
 * One `tool_call` frame as the router pushes it (`AcpSessionUpdate`,
 * `lib/tauri/types.ts`), already `status: "completed"`.
 *
 * The distinct `toolCallId` is load-bearing: the reducer keys a tool-call
 * message by `id`, so two frames sharing one would merge into a single
 * message and the row count below would hold for a reason that has nothing
 * to do with grouping.
 *
 * `title` is the bare `string` (not a closed union) because `AcpSessionUpdate`
 * types it that way; the fixtures below are what pick the titles, and the pick
 * is what chooses the collapsing branch.
 */
function toolFrame(
  toolCallId: string,
  title: string,
): {
  sessionUpdate: "tool_call";
  toolCallId: string;
  title: string;
  status: "completed";
} {
  return { sessionUpdate: "tool_call", toolCallId, title, status: "completed" };
}

/** Push `frames` into session `sub1`, in order, outside `act`. */
function pushToolCalls(frames: ReturnType<typeof toolFrame>[]): void {
  for (const frame of frames) {
    useSessions.getState().applySessionUpdate("sub1", frame);
  }
}

beforeEach(() => {
  useSubagentSelection.setState({ selectedSessionId: null });
  for (const id of Object.keys(useSubagents.getState().entries)) {
    useSubagents.getState().dismiss(id);
  }
  useInteractive.getState().dismissSession("sub1");
  useInteractive.getState().dismissSession("sub2");
  useInteractive.getState().dismissSession("main1");
  usePermissions.getState().dismissSessionPrompts("sub1");
  usePermissions.getState().dismissSessionPrompts("sub2");
  usePermissions.getState().dismissSessionPrompts("main1");
  useSessions.setState({ messages: {} });
});

describe("SubagentDetailHost (the subagent transcript sheet)", () => {
  it("renders the modal HIDDEN (no header) when selectedSessionId is null", () => {
    useSubagents.getState().addSession(entry);
    render(<SubagentDetailHost />);
    // The sheet's outer `div` stays in the DOM even with nothing selected...
    const dialog = screen.getByRole("dialog", { name: /transcript/ });
    expect(dialog.className).toContain("hidden");
    // ...and the inner content (the header) is NOT mounted.
    expect(
      screen.queryByRole("button", { name: "Close subagent transcript" }),
    ).toBeNull();
  });

  it("OPENS the modal (the header renders) when select(sessionId) is called for an existing entry", () => {
    useSubagents.getState().addSession(entry);
    render(<SubagentDetailHost />);
    select("sub1");
    const dialog = screen.getByRole("dialog", { name: /transcript/ });
    expect(dialog.className).not.toContain("hidden");
    // The header: the status icon + the agent name + the status chip.
    expect(screen.getByText("reviewer")).toBeTruthy();
    expect(screen.getByText("running")).toBeTruthy();
  });

  it("paints the status chip in NEUTRAL ink — a running subagent is progress, not a hand-off", () => {
    useSubagents.getState().addSession(entry);
    render(<SubagentDetailHost />);
    select("sub1");
    // Whole class TOKENS: `text-foreground` is a PREFIX of `text-foreground-subtle` and
    // `-subtlest`, so a substring match would pass on either — and `-subtlest` is the ink
    // that fails 3:1 in everforest-light (2.56) and kanagawa-light (2.21).
    const tokens = (screen.getByText("running").getAttribute("class") ?? "").split(/\s+/);
    expect(tokens).toContain("text-ui-xs");
    expect(tokens).toContain("text-foreground");
    expect(tokens).not.toContain("text-warning");
    expect(tokens).not.toContain("text-foreground-subtle");
    expect(tokens).not.toContain("text-foreground-subtlest");
  });

  it("shows the selected subagent's transcript in the modal (rendered exactly once)", () => {
    useSubagents.getState().addSession(entry);
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: "hello from the subagent" },
    });
    render(<SubagentDetailHost />);
    select("sub1");
    const dialog = screen.getByRole("dialog", { name: /transcript/ });
    const msg = screen.getByText("hello from the subagent");
    // The transcript is inside the sheet...
    expect(dialog.contains(msg)).toBe(true);
    // ...rendered EXACTLY ONCE (the sheet is the transcript's only mount
    // point — a second copy would mean a second live instance of one stream).
    expect(screen.getAllByText("hello from the subagent")).toHaveLength(1);
  });

  it("CLOSES on the X button (selectedSessionId → null)", () => {
    useSubagents.getState().addSession(entry);
    render(<SubagentDetailHost />);
    select("sub1");
    fireEvent.click(
      screen.getByRole("button", { name: "Close subagent transcript" }),
    );
    expect(
      screen.queryByRole("button", { name: "Close subagent transcript" }),
    ).toBeNull();
    expect(useSubagentSelection.getState().selectedSessionId).toBeNull();
  });

  it("CLOSES on Escape (a React onKeyDown on the SHEET — fired on the sheet, NOT window)", () => {
    useSubagents.getState().addSession(entry);
    render(<SubagentDetailHost />);
    select("sub1");
    // The implementation is a React `onKeyDown` on the sheet, so the
    // event must be fired ON THE SHEET (an element inside the modal —
    // a window-targeted keydown would never reach a React handler and
    // would contradict the known-limitation text: Esc only closes the
    // modal when focus is INSIDE the sheet).
    fireEvent.keyDown(screen.getByRole("dialog", { name: /transcript/ }), {
      key: "Escape",
    });
    expect(
      screen.queryByRole("button", { name: "Close subagent transcript" }),
    ).toBeNull();
    expect(useSubagentSelection.getState().selectedSessionId).toBeNull();
  });

  it("a sheet-scoped Escape does NOT reach the window (ChatStream's turn-cancel listener does not fire)", () => {
    useSubagents.getState().addSession(entry);
    render(<SubagentDetailHost />);
    select("sub1");
    // `ChatStream`'s Esc handler is a WINDOW-level `keydown` listener
    // (active while `inTurn`) that cancels the turn. The sheet's
    // `onKeyDown` `stopPropagation()`s the NATIVE event (React forwards
    // it to `nativeEvent.stopPropagation()`) BEFORE it reaches
    // `window` — the spy models that window listener.
    const windowEsc = vi.fn();
    window.addEventListener("keydown", windowEsc);
    fireEvent.keyDown(screen.getByRole("dialog", { name: /transcript/ }), {
      key: "Escape",
    });
    window.removeEventListener("keydown", windowEsc);
    // The modal closed...
    expect(useSubagentSelection.getState().selectedSessionId).toBeNull();
    // ...but the native event was stopped AT THE SHEET (it never
    // reached `window` — the turn is NOT cancelled).
    expect(windowEsc).not.toHaveBeenCalled();
  });

  it("closing does NOT dismiss the entry (it stays in useSubagents) and the transcript is GONE from the DOM", () => {
    useSubagents.getState().addSession(entry);
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: "hello from the subagent" },
    });
    render(<SubagentDetailHost />);
    select("sub1");
    // Open: the transcript renders inside the sheet.
    const dialog = screen.getByRole("dialog", { name: /transcript/ });
    expect(dialog.contains(screen.getByText("hello from the subagent"))).toBe(
      true,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Close subagent transcript" }),
    );
    // The entry is NOT dismissed (closing is `select(null)` only — it
    // never calls `dismiss`): the row stays in the subagent list.
    expect(useSubagents.getState().entries["sub1"]).toBeDefined();
    // The sheet's inner content (the header) is unmounted.
    expect(
      screen.queryByRole("button", { name: "Close subagent transcript" }),
    ).toBeNull();
    // And the transcript is NOT rendered anywhere any more — the sheet is
    // its only mount point. A copy still in the DOM here would be the
    // retired second mount, whose only purpose was keeping the child's
    // prompt cards rendered so an unseen request could not hang; the
    // transcript renders no gate at all, so that reason is gone.
    expect(screen.queryByText("hello from the subagent")).toBeNull();
  });

  it("renders the transcript EXACTLY ONCE, for the SELECTED entry only (the others render nothing)", () => {
    useSubagents.getState().addSession(entry);
    useSubagents.getState().addSession(otherEntry);
    useSessions.getState().applySessionUpdate("sub1", {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: "hello from the subagent" },
    });
    useSessions.getState().applySessionUpdate("sub2", {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: "hello from the explorer" },
    });
    render(<SubagentDetailHost />);
    select("sub1");
    // The selected entry's transcript is in the sheet, EXACTLY ONCE.
    expect(screen.getAllByText("hello from the subagent")).toHaveLength(1);
    // A NON-selected entry renders NOTHING at all: nothing mounts a
    // transcript for an entry the sheet is not showing.
    expect(screen.queryByText("hello from the explorer")).toBeNull();
  });

  it("updating an entry other than selectedId does not re-render SubagentDetailHost", () => {
    useSubagents.getState().addSession(entry);
    useSubagents.getState().addSession(otherEntry);
    select("sub1");

    const statusIconSpy = vi.spyOn(statusIconModule, "StatusIcon");
    render(<SubagentDetailHost />);

    expect(statusIconSpy).toHaveBeenCalledTimes(1);

    // Update otherEntry (sub2), which is not the selected session
    act(() => {
      useSubagents.getState().markClosed("sub2", "completed");
    });

    // SubagentDetailHost should NOT have re-rendered
    expect(statusIconSpy).toHaveBeenCalledTimes(1);

    // Updating the selected entry (sub1) should re-render
    act(() => {
      useSubagents.getState().markClosed("sub1", "completed");
    });
    expect(statusIconSpy).toHaveBeenCalledTimes(2);

    statusIconSpy.mockRestore();
  });

  // NOTE: the former test `an Escape consumed by a nested
  // AskQuestionCard does NOT close the modal` was DELETED here, not deferred:
  // the transcript no longer renders ANY prompt card (every child gate renders
  // in `SubagentModals`), so no card can exist inside the sheet to consume an
  // Escape — the subject of that test no longer exists. The sheet-level Esc
  // tests above (`CLOSES on Escape`, and the window-listener one) are
  // untouched and still pin the sheet's own behaviour.
  //
  // The guarantee that test pinned — an Esc consumed by a child's card stays
  // with the card and reaches nothing else — now lives in `ChatStreamChildGates.test.tsx`
  // (`an Escape INSIDE the inline child card answers the CHILD and does NOT
  // cancel the parent`), which is where a child's `ask` card renders today: the
  // parent's transcript when the parent is active, the `SubagentModals` panel
  // otherwise (pinned there by `an `ask` card's OWN Escape still dismisses the
  // card (the wrapper's stop does not swallow it)`).
});

/**
 * The same guarantee as `SubagentTranscript.test.tsx`'s three flat tests, but
 * proved at the render site the USER actually opens: a row in
 * `SubagentDelegatingCard` selects a session and the sheet renders
 * `<SubagentTranscript sessionId={…} />` inside
 * `data-testid="subagent-transcript-scroll"`. The component-level tests cannot
 * see that wrapper, so they cannot notice if the rows stopped being reachable
 * from it.
 *
 * This file pushed ZERO `tool_call` frames before this block, so no group unit
 * was ever produced here and no assertion above depends on grouping — this is
 * new coverage, not a change to an existing pin.
 */
describe("SubagentDetailHost (the sheet renders one row per tool-call step)", () => {
  it("a mixed run is three steps inside the scroll container, not one collapsed group", () => {
    useSubagents.getState().addSession(entry);
    // THREE consecutive calls, and the third title is deliberate: `edit` is a
    // `CHANGE_TOOLS` member but `bash` / `read` are not, so `allChanges` is
    // false and this run folds into a `tool-group` (`WorkingGroupCard`, whose
    // settled verb is `Worked`) when the grouper is left at its default. The
    // next test covers the other branch.
    pushToolCalls([
      toolFrame("tc1", "bash"),
      toolFrame("tc2", "read"),
      toolFrame("tc3", "edit"),
    ]);
    render(<SubagentDetailHost />);
    select("sub1");

    // The real scroll container — the one `SubagentTranscript`'s doc names (its
    // former `max-h-48` claim described the DELETED `SubagentPanel` modal and
    // there is no height cap on this path).
    const scroll = screen.getByTestId("subagent-transcript-scroll");
    // Neither collapsing header, in either of its two `WorkingGroupCard`
    // states (`anyPending ? "Working" : "Worked"`).
    expect(screen.queryByText("Worked")).toBeNull();
    expect(screen.queryByText("Working")).toBeNull();
    // One toggle per step, and they are the scroll container's OWN — a group
    // row carries no `tool-call-toggle` at all (both group cards render a raw
    // `<button>` with no testid), so the count cannot be satisfied by the
    // collapsed row. Read out of `render`'s `container` rather than with
    // `within`: this file does not import `within`, and an import left unused
    // is `TS6133` under `noUnusedLocals`.
    const toggles = scroll.querySelectorAll('[data-testid="tool-call-toggle"]');
    expect(toggles).toHaveLength(3);
    // Every step's completed verb is on screen (`VERBS`, `lib/toolOutput.ts`).
    expect(screen.getByText("Ran")).toBeTruthy();
    expect(screen.getByText("Read")).toBeTruthy();
    expect(screen.getByText("Edited")).toBeTruthy();
  });

  it("a pure write/edit run is two steps inside the scroll container, not one Changes group", () => {
    // The SECOND collapsing branch: gating only the `changes-group` push would
    // let this run fall through to `tool-group` — still one collapsed row, so
    // the sheet would still be hiding a step. For a file-editing subagent this
    // is the COMMON shape, which is why one fixture cannot cover both.
    useSubagents.getState().addSession(entry);
    pushToolCalls([toolFrame("tc1", "write"), toolFrame("tc2", "edit")]);
    render(<SubagentDetailHost />);
    select("sub1");

    const scroll = screen.getByTestId("subagent-transcript-scroll");
    // `Changes` is `ChangesGroupCard`'s header verb; `Worked` is the
    // `tool-group` header it would fall through to.
    expect(screen.queryByText("Changes")).toBeNull();
    expect(screen.queryByText("Worked")).toBeNull();
    const toggles = scroll.querySelectorAll('[data-testid="tool-call-toggle"]');
    expect(toggles).toHaveLength(2);
    expect(screen.getByText("Wrote")).toBeTruthy();
    expect(screen.getByText("Edited")).toBeTruthy();
  });
});

/**
 * (issue #47) The transcript sheet is the second surface that prints a child's
 * name as a claim about its identity, so it carries the same one quiet caption
 * as the directory row — and, like the row, ONLY for `unmatched`.
 *
 * The dialog is looked up as `{ name: /transcript/ }` on purpose: the sheet's
 * `aria-label` (`"<agentName> — transcript"`) is byte-identical before and after
 * the marker, because the marker is additive and the label is explicit.
 */
describe("SubagentDetailHost (the resolve-miss marker, issue #47)", () => {
  it("shows the resolve-miss marker in the sheet header for an unmatched name, and nothing for a matched one", () => {
    useSubagents.getState().addSession({ ...entry, nameResolution: "unmatched" });
    render(<SubagentDetailHost />);
    select("sub1");
    const dialog = screen.getByRole("dialog", { name: /transcript/ });
    const marker = screen.getByText("no matching Agent");
    // INSIDE the dialog (a stray caption outside the sheet would be a second
    // host, which this file's whole partition argument forbids).
    expect(dialog.contains(marker)).toBe(true);
    // The tooltip is the SHARED sentence from `unmatchedAgentTooltip`
    // (`lib/subagentActivity.ts`) — asserted through the helper, because the
    // single-ownership of this copy IS the claim (issue #47 review). The
    // directory row (`SubagentDelegatingCard.test.tsx`) pins the same call, so
    // the two surfaces cannot reword independently; the sentence's own wording
    // is pinned verbatim in `subagentActivity.test.ts`.
    expect(marker.getAttribute("title")).toBe(unmatchedAgentTooltip("reviewer"));
    // The header is otherwise UNCHANGED: the name and the status chip survive.
    expect(screen.getByText("reviewer")).toBeTruthy();
    expect(screen.getByText("running")).toBeTruthy();

    // A matched name renders nothing extra — the child loaded a real persona.
    act(() => {
      useSubagents.getState().addSession({ ...entry, nameResolution: "matched" });
    });
    expect(screen.queryByText("no matching Agent")).toBeNull();
    expect(screen.getByText("reviewer")).toBeTruthy();
  });
});
