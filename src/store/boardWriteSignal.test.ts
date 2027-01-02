import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  BOARD_WRITE_TOOLS,
  boardWriteTick,
  noteBoardWriteFrame,
  raiseBoardWrite,
  resetBoardWriteSignal,
  subscribeBoardWrite,
} from "./boardWriteSignal";
import { useSessions } from "./sessions";
import { useTaskAssistant } from "./taskAssistant";
import { resetStores } from "../test/resetStores";
import type { AcpSessionUpdate, SessionInfo } from "../lib/tauri";

// Node's `fs` through a COMPUTED specifier — this app ships no `@types/node`, so a
// bare `import "node:fs"` does not typecheck. The idiom `tasks.test.ts`,
// `boardReadyMarks.test.ts` and `tauriBoundary.test.ts` use, borrowed here for the
// ONE case that can only be made against the module's SOURCE.
const NODE_FS = "node:" + "fs";
const { readFileSync } = (await import(NODE_FS)) as {
  readFileSync: (path: string, encoding: string) => string;
};

/** Strip JS comments before scanning — the helper `boardReadyMarks.test.ts`'s
 *  `stripJsComments` uses (cited by symbol, per `docs/agents/test-counts-and-splits.md`:
 *  a `file:line` citation decays as the file moves). A word that appears only in a
 *  doc-comment is PROSE about a read, not a read: this module's header is REQUIRED to
 *  name `details` and `rawOutput` (it has to explain why it refuses them), so a bare
 *  grep over the raw file is non-empty BY DESIGN and proves nothing. */
const stripJsComments = (source: string): string =>
  source
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .filter((line) => !/^\s*\/\//.test(line))
    .join("\n");

/**
 * `src/store/boardWriteSignal.ts` — the carrier and the recogniser for
 * "a board verb just RAN in this Space", so a board can repaint MID-TURN instead of
 * only when the turn settles.
 *
 * ## Why this file mocks NOTHING (and must not start)
 *
 * The module reads store STATE (`useSessions.getState()` and `useTaskAssistant.getState()`
 * for the park's Space) and calls no IPC wrapper, so there is no seam to fake — the reading
 * `advanceAdvice.test.ts` gives for its own file. A `vi.mock("../lib/tauri")` here
 * would be theatre (`../lib/tauri` is reached with `import type`, which
 * `verbatimModuleSyntax` compiles to nothing) AND it would move the
 * `src/lib/tauriBarrel.test.ts` mocker census in wave 1, where nothing is scheduled
 * to update that count.
 *
 * ## The two-state machine this file pins
 *
 * The tool NAME and the write's OUTCOME arrive on DIFFERENT frames (measured in the
 * pinned crate, `fulcrum-harness` `normalize.rs`, the `tool_execution_*` arms):
 * `tool_execution_start` writes `{sessionUpdate, toolCallId, title, status:
 * "in_progress", rawInput}` and `tool_execution_end` writes `{sessionUpdate,
 * toolCallId, status, rawOutput}` — the terminal frame carries NO `title`. So:
 *
 *  - a guard that fires on the NAME reads the board BEFORE `create_task` committed,
 *    which is the stale-board symptom this branch exists to remove;
 *  - a guard that waits for the OUTCOME never sees a name at all.
 *
 * Hence park-on-the-name, raise-on-that-id's-terminal-frame. Every case below is one
 * edge of that machine, and the pair cases (announce → settle) are the ones that fail
 * if either arm is dropped.
 *
 * ## NON-VACUITY: the mutations this file was written to catch
 *
 *  1. **Delete the park arm** → the pair case goes red: nothing is remembered, so the
 *     terminal frame finds no `toolCallId` and raises nothing.
 *  2. **Delete the terminal arm** → the same case goes red the OTHER way: the park
 *     happens and nothing ever raises, so the tick stays 0.
 *  3. **Replace the evict-oldest with `parked.clear()`** → the evict case's half (a)
 *     goes red: clearing drops `c2`…`c256` alongside `c1`, so `c257`'s terminal frame
 *     still raises but `c2`'s no longer does.
 *  4. **Remove the bound entirely** → half (b) goes red: `c1` is still parked past the
 *     cap and its terminal frame raises.
 *  5. **Move the Space lookup from park to raise** → the row-moves-mid-flight case
 *     goes red: the raise repaints the Space the row is in NOW, not the one the write
 *     was announced in.
 *  6. **Re-add a "delete on re-announcement" rule** → the retry-replay case goes red:
 *     the second `tool_call` deletes the entry the first wrote and the terminal frame
 *     raises nothing.
 *  7. **Widen the raise to the announcement (drop the status gate)** → the
 *     `status: "in_progress"` case goes red: a pre-write frame repaints the board.
 *  8. **Iterate the live `Set` in the fan-out (`for (const fn of listeners)`)** → the
 *     copy-iteration case goes red: the deleted neighbour is skipped and a listener
 *     that subscribed DURING the fan-out is notified for a raise that predates it.
 *  9. **Move the `parked.delete` to AFTER the raise** → ONLY the throwing-listener case
 *     goes red, and that is the whole point of writing it: every other terminal-frame
 *     case stays green either way, because the fan-out is synchronous and the delete has
 *     run before a second frame can arrive no matter which of the two statements is
 *     first. Deleting after leaves the pair parked behind a thrown listener, so the
 *     second frame re-raises — a second tick, a second notification, a second throw.
 *  10. **Drop the Task Assistant fallback from `spaceOfWriter`** (return the walk's result
 *     alone) → the two sidecar cases go red with `expected +0 to be 1`: a sidecar id is
 *     filtered out of `list_sessions`, so the walk is silent and the park records `null`.
 *     Measured, not reasoned — run with the fallback deleted and only those two fail.
 *  11. **Consult the sidecar maps BEFORE the walk** → ONLY the precedence case goes red,
 *     for the same reason as 9: every other case has one source or the other, never both,
 *     so only a case that seeds both can see which order ran.
 */

/** A `SessionInfo` with the fields this module's walk reads. */
const sessionRow = (sessionId: string, cwd: string): SessionInfo => ({
  sessionId,
  cwd,
  capabilities: {},
  archived: false,
});

/** The ANNOUNCEMENT frame — the only frame that carries a `title`.
 *  `kind` is `"tool_call"` for the fresh announcement and `"tool_call_update"` for
 *  the already-announced arm of the pinned normaliser. */
const announce = (
  toolCallId: string,
  title: string,
  kind: "tool_call" | "tool_call_update" = "tool_call",
): AcpSessionUpdate => ({
  sessionUpdate: kind,
  toolCallId,
  title,
  status: "in_progress",
});

/** The TERMINAL frame — the only frame that carries a settling `status`, and it
 *  carries no `title` (the pinned crate writes none). */
const settle = (
  toolCallId: string,
  status: "completed" | "failed" = "completed",
): AcpSessionUpdate => ({
  sessionUpdate: "tool_call_update",
  toolCallId,
  status,
  rawOutput: {},
});

/** A live PARTIAL: `rawOutput` and NO `status` key at all. */
const partial = (toolCallId: string): AcpSessionUpdate => ({
  sessionUpdate: "tool_call_update",
  toolCallId,
  rawOutput: {},
});

/** Put one live Session carrying `cwd` into the store so the park resolves a Space. */
const liveSession = (sessionId: string, cwd: string): void => {
  useSessions.setState({ sessions: [sessionRow(sessionId, cwd)] });
};

// THE MODULE-SCOPE RESET, FIRST, before `resetStores()`. `resetStores()` cannot
// reach a module `let` (its own header states that limitation), so a tick left
// raised by one case is still raised for the next one, and a listener left
// subscribed by one case is notified by every later case in the file. The signal
// holds no store reference, so the ORDER is free today; it is stated so the three
// files that carry it stay identical. Same rule `attentionFocusSignal.test.ts`
// states for its own module-scope value.
beforeEach(() => {
  resetBoardWriteSignal();
  resetStores();
});

describe("raiseBoardWrite / boardWriteTick", () => {
  it("a raise with NO subscribers does nothing and remembers nothing", () => {
    // Nobody is listening = no work AND no memory: the tick map cannot grow for a
    // board nobody opened, or an app left running with the board closed accumulates
    // one entry per board write forever.
    raiseBoardWrite("/w/alpha");
    expect(boardWriteTick("/w/alpha")).toBe(0);

    // The memory half, observed through behaviour: subscribe AFTER the raise and the
    // ignored raise must not be in the map. Two raises from here read as 2, not 3.
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);
    raiseBoardWrite("/w/alpha");
    raiseBoardWrite("/w/alpha");
    expect(boardWriteTick("/w/alpha")).toBe(2);
    expect(notify).toHaveBeenCalledTimes(2);
    off();
  });

  it("subscribing, then raising twice, ticks 2 and notifies the listener twice", () => {
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    raiseBoardWrite("/w/alpha");
    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(notify).toHaveBeenCalledTimes(1);

    raiseBoardWrite("/w/alpha");
    expect(boardWriteTick("/w/alpha")).toBe(2);
    expect(notify).toHaveBeenCalledTimes(2);
    off();
  });

  it("a raise for Space A leaves Space B's tick alone", () => {
    // The tick is PER-SPACE, so a background Space's write cannot repaint the board
    // the user is looking at (and cannot be mistaken for one).
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    raiseBoardWrite("/w/alpha");

    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(boardWriteTick("/w/beta")).toBe(0);
    expect(notify).toHaveBeenCalledTimes(1);
    off();
  });

  it("a tick is a plain number: null and a never-raised Space both read 0", () => {
    // `useSyncExternalStore` compares the snapshot with `Object.is`, so `undefined`
    // out of a `Map.get` would be a snapshot that never settles.
    expect(boardWriteTick(null)).toBe(0);
    expect(boardWriteTick("/never/raised")).toBe(0);
  });

  it("the unsubscribe drops the listener, and a second unsubscribe is harmless", () => {
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);
    off();
    off();

    raiseBoardWrite("/w/alpha");
    expect(notify).not.toHaveBeenCalled();
    expect(boardWriteTick("/w/alpha")).toBe(0);
  });

  it("a listener that unsubscribes ANOTHER mid-notification does not skip it (fan-out walks a COPY)", () => {
    // THE COPY-ITERATION CLAIM, pinned. `raiseBoardWrite` walks `[...listeners]`, not
    // the live `Set`, and the difference is exactly this shape. A `Set`'s iterator
    // visits entries in insertion order and SKIPS one that has been deleted before the
    // cursor reaches it, so a non-copying `for (const fn of listeners)` would drop
    // `second` for good the moment `first` unsubscribed it: one board write, one board
    // that never repaints, and no error anywhere to say so. It would also VISIT a
    // listener that ARRIVES during the fan-out, notifying a subscriber about a raise
    // that was already running before it asked to hear about one. Over the copy both
    // are impossible — the snapshot is taken before the first call — so every listener
    // that was subscribed when the raise began is notified exactly once, and one that
    // was added inside the fan-out is not.
    const seen: string[] = [];
    // The late listener's unsubscribe goes into an ARRAY rather than a `let`: a `let`
    // assigned only inside the callback is narrowed by control-flow analysis to its
    // initial value at the cleanup line, and `tsc` (which `pnpm build` runs over the
    // test files too) then calls the optional call a `never`.
    const lateOffs: Array<() => void> = [];
    let offSecond = (): void => {};

    const offFirst = subscribeBoardWrite(() => {
      seen.push("first");
      offSecond();
      lateOffs.push(subscribeBoardWrite(() => seen.push("late")));
    });
    offSecond = subscribeBoardWrite(() => seen.push("second"));

    raiseBoardWrite("/w/alpha");

    // The neighbour is NOT skipped, and it is notified in its own insertion slot.
    expect(seen).toEqual(["first", "second"]);
    // The late arrival is NOT notified for the raise that predated it.
    expect(seen).not.toContain("late");
    // And the raise COMPLETED — the tick is written before the fan-out, so this reads
    // 1 only if the loop ran to the end without throwing out of it.
    expect(boardWriteTick("/w/alpha")).toBe(1);

    offFirst();
    for (const offLate of lateOffs) offLate();
  });

  it("BOARD_WRITE_TOOLS names the six writes and none of the reads", () => {
    expect(BOARD_WRITE_TOOLS).toEqual([
      "create_task",
      "edit_task",
      "move_task",
      "write_artifact",
      "tag_task",
      "mark_session_done",
    ]);
    // The reads are absent ON PURPOSE: `get_board` answers the same either way, so a
    // repaint on a read is a `get_board` that buys nothing.
    for (const read of ["list_board", "get_task", "get_artifact"]) {
      expect(BOARD_WRITE_TOOLS).not.toContain(read);
    }
  });

  // `tag_task` joins the five, and the reason it is not a "write that happens to
  // change a row": it changes WHAT `get_board` RETURNS. The board's repaint signal
  // is defined by that question ("The board verbs whose execution changes what
  // `get_board` returns"), and a card's tag set is one of the things that read
  // answers — `rows.rs`'s `BoardRow` carries `tags` on every row. So a `tag_task`
  // that raised nothing left an open Task detail dialog showing the OLD tags for
  // the rest of the turn: the write committed and the screen disagreed with it.
  //
  // Pinned by NAME in this list rather than only in the loop below, because the
  // loop is `for (const verb of [...])` and a verb MISSING from both lists is
  // invisible to it — the loop cannot report an absence it was never told about.
  it("`tag_task` is a WRITE by the module's own definition, not a read", () => {
    expect(BOARD_WRITE_TOOLS).toContain("tag_task");
    // And it is not one of the three reads whose absence is deliberate.
    expect(BOARD_WRITE_TOOLS).not.toContain("get_board");
  });
});

describe("the recogniser: the pair, end to end", () => {
  it("the announcement parks and raises NOTHING; the terminal frame raises ONCE; a second terminal frame raises nothing", () => {
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    // THE PARK. The name is on this frame and the write has not happened yet —
    // reading the board here is the stale-board bug, so this must be silent.
    noteBoardWriteFrame("s1", announce("c1", "create_task"));
    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(notify).not.toHaveBeenCalled();

    // THE RAISE. The name is gone from this frame; only the id and the outcome tie
    // it back to the parked write.
    noteBoardWriteFrame("s1", {
      sessionUpdate: "tool_call_update",
      toolCallId: "c1",
      status: "completed",
      rawOutput: {},
    });
    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(notify).toHaveBeenCalledTimes(1);

    // A THIRD terminal frame for the same id (a replayed batch, a re-delivered
    // event) raises nothing: the fan-out is synchronous, so the `parked.delete` in the
    // raise arm has already run before this frame is offered and the id is not parked.
    // Not an ordering-dependent claim — the delete-first ordering covers the throwing
    // listener path, which the last case in this `describe` pins.
    noteBoardWriteFrame("s1", settle("c1"));
    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(notify).toHaveBeenCalledTimes(1);
    off();
  });

  it("the already-announced arm (a tool_call_update carrying the title) parks and raises too", () => {
    // `normalize.rs` emits `tool_execution_start` as a `tool_call_update` when the
    // id was ALREADY announced by `toolcall_*` frames. A guard that parked only on
    // `sessionUpdate === "tool_call"` would be blind on the native harness — the
    // exact "looks configured, does nothing" shape.
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("s1", announce("c1", "create_task", "tool_call_update"));
    expect(boardWriteTick("/w/alpha")).toBe(0);

    noteBoardWriteFrame("s1", settle("c1"));
    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(notify).toHaveBeenCalledTimes(1);
    off();
  });

  it("re-announcing the same id does NOT lose the park (the retry replay)", () => {
    // There is deliberately NO "delete on re-announcement" rule: the announcement IS
    // the park, so such a rule would delete the entry it just wrote and lose the
    // write on every retry path that replays `acc.tool_calls`. A `Map` set overwrites,
    // which is exactly the no-op this case needs.
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("s1", announce("c9", "create_task"));
    noteBoardWriteFrame("s1", announce("c9", "create_task"));
    noteBoardWriteFrame("s1", settle("c9"));

    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(notify).toHaveBeenCalledTimes(1);
    off();
  });

  it("a cancelled attempt raises ONCE, and the later completed frame raises nothing", () => {
    // `close_announced_tool_calls` marks a parked call that never dispatched as
    // `failed`, so a cancelled `create_task` costs one idempotent `get_board` that
    // finds nothing new. That is cheaper than guessing, and it is why there is no
    // `isError` clause here.
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("s1", announce("c1", "create_task"));
    noteBoardWriteFrame("s1", settle("c1", "failed"));
    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(notify).toHaveBeenCalledTimes(1);

    // A `completed` after the `failed` is a second terminal frame for an id that is no
    // longer parked: the fan-out is synchronous, so the delete in the first raise has
    // run before this frame arrives. Nothing here depends on the delete coming first —
    // see the RAISE arm in `store/boardWriteSignal.ts` for what that ordering is for.
    noteBoardWriteFrame("s1", settle("c1", "completed"));
    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(notify).toHaveBeenCalledTimes(1);
    off();
  });

  it("a listener that THROWS takes the raise down with it, and the pair cannot re-raise behind it", () => {
    // THE ONE PATH THE DELETE-FIRST ORDERING IN THE RAISE ARM ACTUALLY COVERS. The
    // fan-out is synchronous and there is deliberately no `try` around it, so a
    // listener that throws makes `noteBoardWriteFrame` itself throw out of the batcher
    // observer — that is the consequence this case asserts, not a claim that the call
    // is safe. What the ordering buys is the STATE at the moment of the throw: the
    // parked entry is already gone, so the pair is spent and a second terminal frame
    // for the same `(sessionId, toolCallId)` finds nothing and raises nothing.
    // Deleting AFTER the raise would leave it parked behind the throw, and this case
    // goes red on the second frame: tick 2, a second notification, and a second throw.
    liveSession("s1", "/w/alpha");
    const boom = new Error("listener exploded");
    let notified = 0;
    const off = subscribeBoardWrite(() => {
      notified += 1;
      throw boom;
    });

    noteBoardWriteFrame("s1", announce("c1", "create_task"));
    expect(notified).toBe(0);

    // THE THROW PROPAGATES. There is no `try` in the fan-out, so the caller of the
    // observer sees it — and the tick is ALREADY 1, because `raiseBoardWrite` writes
    // it before it notifies.
    expect(() => noteBoardWriteFrame("s1", settle("c1"))).toThrow(boom);
    expect(notified).toBe(1);
    expect(boardWriteTick("/w/alpha")).toBe(1);

    // THE SPENT PAIR. The entry was deleted BEFORE the fan-out ran, so this second
    // terminal frame matches nothing: no raise, no notification, no second throw.
    expect(() => noteBoardWriteFrame("s1", settle("c1"))).not.toThrow();
    expect(notified).toBe(1);
    expect(boardWriteTick("/w/alpha")).toBe(1);
    off();
  });
});

describe("the recogniser: which titles park", () => {
  // `tag_task` is in this list for the same reason it is in `BOARD_WRITE_TOOLS`:
  // it changes what `get_board` returns. A verb absent from BOTH the list above
  // and this loop would be invisible to the loop — it asserts each named verb
  // parks, never that some verb was forgotten.
  for (const verb of [
    "create_task",
    "edit_task",
    "move_task",
    "write_artifact",
    "tag_task",
    "mark_session_done",
  ]) {
    it(`\`${verb}\` parks and its terminal frame raises`, () => {
      liveSession("s1", "/w/alpha");
      const notify = vi.fn();
      const off = subscribeBoardWrite(notify);

      noteBoardWriteFrame("s1", announce("c1", verb));
      expect(boardWriteTick("/w/alpha")).toBe(0);

      noteBoardWriteFrame("s1", settle("c1"));
      expect(boardWriteTick("/w/alpha")).toBe(1);
      expect(notify).toHaveBeenCalledTimes(1);
      off();
    });
  }

  for (const notAWrite of ["list_board", "get_task", "get_artifact", "bash"]) {
    it(`\`${notAWrite}\` never parks, so its terminal frame raises nothing`, () => {
      liveSession("s1", "/w/alpha");
      const notify = vi.fn();
      const off = subscribeBoardWrite(notify);

      noteBoardWriteFrame("s1", announce("c1", notAWrite));
      noteBoardWriteFrame("s1", settle("c1"));

      expect(boardWriteTick("/w/alpha")).toBe(0);
      expect(notify).not.toHaveBeenCalled();
      off();
    });
  }
});

describe("the recogniser: the frames that must stay silent", () => {
  it("a status: \"in_progress\" frame for a parked id does NOT raise (it is still pre-write)", () => {
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("s1", announce("c1", "create_task"));
    noteBoardWriteFrame("s1", {
      sessionUpdate: "tool_call_update",
      toolCallId: "c1",
      status: "in_progress",
      rawOutput: { partial: true },
    });

    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(notify).not.toHaveBeenCalled();
    off();
  });

  it("a live partial (rawOutput, NO status) for a parked id does NOT raise", () => {
    // The pinned normaliser's `tool_execution_update` arm writes `rawOutput` and no
    // `status` key at all, so `status` is what separates it from the settle.
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("s1", announce("c1", "create_task"));
    noteBoardWriteFrame("s1", partial("c1"));

    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(notify).not.toHaveBeenCalled();

    // …and the park survived the partial: the real settle still raises.
    noteBoardWriteFrame("s1", settle("c1"));
    expect(boardWriteTick("/w/alpha")).toBe(1);
    off();
  });

  it("a terminal frame for an UNPARKED toolCallId raises nothing", () => {
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("s1", settle("never-announced"));

    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(notify).not.toHaveBeenCalled();
    off();
  });

  it("a frame with no title at all is ignored (a bare update on an unknown id)", () => {
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("s1", { sessionUpdate: "tool_call", toolCallId: "c1" });
    noteBoardWriteFrame("s1", settle("c1"));

    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(notify).not.toHaveBeenCalled();
    off();
  });

  it("the two non-tool members are accepted by the tag gate: they raise nothing and do not throw", () => {
    // The type-level vacuity proof. `AcpSessionUpdate` is a union of EIGHT members and
    // only `tool_call` / `tool_call_update` carry `title` / `status` / `toolCallId`, so
    // the guard must open with the tag test; these two frames are what a `title`-on-an-
    // un-narrowed-union read would have refused to COMPILE, and what a cast would have
    // let through at runtime.
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    expect(() =>
      noteBoardWriteFrame("s1", {
        sessionUpdate: "agent_message_chunk",
        content: { type: "text", text: "thinking out loud" },
      }),
    ).not.toThrow();
    expect(() =>
      noteBoardWriteFrame("s1", {
        sessionUpdate: "config_option_update",
        configOptions: [],
      }),
    ).not.toThrow();

    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(notify).not.toHaveBeenCalled();
    off();
  });
});

describe("the Space is resolved AT PARK", () => {
  it("a Session with no row parks a null Space and its terminal frame raises nothing", () => {
    // Total only because the Space is resolved at park: the park records `null` and
    // the raise is a silent no-op. Move the lookup to raise time and there is nothing
    // recorded to be silent about.
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("ghost", announce("c1", "create_task"));
    noteBoardWriteFrame("ghost", settle("c1"));

    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(notify).not.toHaveBeenCalled();
    off();
  });

  it("a Session row carrying cwd \"/w/beta\" raises \"/w/beta\" specifically", () => {
    // A REAL lookup, not a stubbed one: the row is in `useSessions` state (`sessions`,
    // the live list `sessionFieldOf` walks first) so the Space this raises for is the
    // one the write was announced in.
    liveSession("s1", "/w/beta");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("s1", announce("c1", "create_task"));
    noteBoardWriteFrame("s1", settle("c1"));

    expect(boardWriteTick("/w/beta")).toBe(1);
    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(notify).toHaveBeenCalledTimes(1);
    off();
  });

  it("the SAME toolCallId in TWO Sessions raises each Space for its OWN write", () => {
    // THE KEY IS `(sessionId, toolCallId)`, NOT a bare `toolCallId`. `lib/attention.ts`
    // states why: *"Some OpenAI-compatible gateways index tool-call ids per response
    // (`call_0`, `call_1`), so an id CAN recur across turns … Nothing here may assume a
    // gate id is globally unique."* Every other consumer scopes it —
    // `lib/transcript/reducer.ts` keys it inside a per-Session array and
    // `lib/chatSessionDerivations.ts` correlates by `(source, toolCallId)` — so this
    // module may not be the one place that reads it globally. A bare-id map fails this
    // case BOTH ways: B's park overwrites A's, so A's terminal frame raises `/w/beta`
    // (a read for the wrong Space) and B's then finds nothing parked (a missed read for
    // the right one).
    useSessions.setState({
      sessions: [sessionRow("sA", "/w/alpha"), sessionRow("sB", "/w/beta")],
    });
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    // Two Sessions, one gateway, the SAME id `call_0` on both.
    noteBoardWriteFrame("sA", announce("call_0", "create_task"));
    noteBoardWriteFrame("sB", announce("call_0", "create_task"));
    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(boardWriteTick("/w/beta")).toBe(0);

    // A's terminal frame belongs to A's Space, and it settles A's park only.
    noteBoardWriteFrame("sA", settle("call_0"));
    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(boardWriteTick("/w/beta")).toBe(0);

    // B's terminal frame still finds B's park: A's settle cannot have consumed it.
    noteBoardWriteFrame("sB", settle("call_0"));
    expect(boardWriteTick("/w/beta")).toBe(1);
    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(notify).toHaveBeenCalledTimes(2);
    off();
  });

  it("a Task Assistant sidecar session raises the Space its OWN active record names", () => {
    // THE BOARD'S OWN WRITER. The per-Space Task Assistant sidecar is mounted by
    // `components/TasksBoard.tsx`, its allowlist is `TASK_ASSISTANT_TOOLS`
    // (`src-tauri/src/agent/session/task_assistant.rs`: `create_task`, `edit_task`,
    // `move_task`, `write_artifact`), and `src-tauri/src/agent/session/mod.rs`'s
    // `list_sessions` RETAINS OUT its ids (`db.task_assistant_session_ids()`) — so a
    // sidecar id is in NONE of the three lists `sessionFieldOf` walks, and a walk-only
    // resolver parks `null` and raises nothing for the one Session whose entire job is
    // writing this board. Seed ONLY the sidecar store, so the sessions lists are empty
    // and this case is red on a resolver that walks them alone.
    useTaskAssistant.setState({ activeSessionBySpace: { "/w/alpha": "ta_1" } });
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("ta_1", announce("c1", "create_task"));
    expect(boardWriteTick("/w/alpha")).toBe(0);

    noteBoardWriteFrame("ta_1", settle("c1"));

    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(notify).toHaveBeenCalledTimes(1);
    off();
  });

  it("a sidecar session that is no longer the ACTIVE one still resolves from its Space's list", () => {
    // The second map is not decoration. `sendPrompt` runs on
    // `activeSessionBySpace[spacePath]`, but `activeSessionBySpace` moves on a RESUME,
    // so a turn already in flight when the user resumes another sidecar session has
    // frames still arriving for an id that is no longer any Space's active one. Its
    // `sessionsBySpace` record (`TaskAssistantSessionRecord.spacePath`) is the only
    // thing that still names its Space.
    useTaskAssistant.setState({
      activeSessionBySpace: { "/w/beta": "ta_fresh" },
      sessionsBySpace: {
        "/w/alpha": [{ sessionId: "ta_1", spacePath: "/w/alpha", createdAt: 1, title: null }],
      },
    });
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("ta_1", announce("c1", "edit_task"));
    noteBoardWriteFrame("ta_1", settle("c1"));

    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(boardWriteTick("/w/beta")).toBe(0);
    expect(notify).toHaveBeenCalledTimes(1);
    off();
  });

  it("a real Session row still wins over a sidecar record for the same id", () => {
    // THE ORDER: three-list walk FIRST, sidecar second. `list_sessions`' filter makes an
    // id that is BOTH a Session row and a sidecar record unreachable in production, so
    // this pins the precedence rather than a symptom — the walk is current truth (a live
    // row beats a stored record) and the sidecar map is the fallback that only speaks
    // when the walk is silent. Delete the `??` and this case goes red.
    liveSession("dup", "/w/alpha");
    useTaskAssistant.setState({ activeSessionBySpace: { "/w/beta": "dup" } });
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("dup", announce("c1", "create_task"));
    noteBoardWriteFrame("dup", settle("c1"));

    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(boardWriteTick("/w/beta")).toBe(0);
    off();
  });

  it("an id in no list and no sidecar map still parks null and raises nothing", () => {
    // The fallback is ADDITIVE, and this is the case that proves it did not widen the
    // `null` park into a guess: a session belonging to NO Space has a tenant
    // workspace `cwd` and its id is filtered out of the walk too, and there is
    // deliberately NO third lookup for it — such a tenant holds no per-Space map, and
    // the board it writes is named by a model-supplied `space_path` in the result
    // payload this module refuses to read. A Subagent id (`store/subagents.ts`,
    // `SubagentEntry` carries no `cwd`) lands here for the same reason. Both stay
    // documented residuals.
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("ghost", announce("c1", "create_task"));
    noteBoardWriteFrame("ghost", settle("c1"));

    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(notify).not.toHaveBeenCalled();
    off();
  });

  it("a row that MOVES Spaces between the two frames still raises the Space it was announced in", () => {
    // THE CASE THAT MAKES PARK-TIME RESOLUTION LOAD-BEARING, and the one a raise-time
    // lookup cannot pass: a resume can move a Session to a different Space (and a close
    // can file its row elsewhere) while the tool call is in flight. The write landed in
    // the Space it was announced in, so that is the board that is stale — a lookup at
    // raise time would repaint the Space the row is in NOW and leave the stale one
    // painted. Mutate the implementation to resolve at raise and THIS case goes red.
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    noteBoardWriteFrame("s1", announce("c1", "create_task"));

    // The row moves mid-flight (a resume into another Space).
    liveSession("s1", "/w/gamma");

    noteBoardWriteFrame("s1", settle("c1"));

    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(boardWriteTick("/w/gamma")).toBe(0);
    expect(notify).toHaveBeenCalledTimes(1);
    off();
  });
});

describe("the parked map is BOUNDED by evicting the OLDEST", () => {
  it("parking a 257th id evicts only the oldest — never the whole map", () => {
    // A terminal frame that never arrives would otherwise leak one entry per call, so
    // the map carries a cap. WHERE the cap is applied is the thing under test: it must
    // be at PARK, because a map that fills from announcements alone cannot be bounded
    // from the raise side.
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    for (let i = 1; i <= 256; i += 1) {
      noteBoardWriteFrame("s1", announce(`c${i}`, "create_task"));
    }
    noteBoardWriteFrame("s1", announce("c257", "create_task"));

    expect(boardWriteTick("/w/alpha")).toBe(0);

    // (a) THE NEWEST SURVIVES. A `clear()` implementation fails HERE: clearing on the
    // 257th park drops `c257` too, so nothing raises.
    noteBoardWriteFrame("s1", settle("c257"));
    expect(boardWriteTick("/w/alpha")).toBe(1);
    expect(notify).toHaveBeenCalledTimes(1);

    // The middle of the map survives as well — also what `clear()` fails.
    noteBoardWriteFrame("s1", settle("c200"));
    expect(boardWriteTick("/w/alpha")).toBe(2);

    // (b) THE OLDEST IS GONE. An UNBOUNDED map fails HERE: `c1` would still be parked
    //  and its terminal frame would raise.
    noteBoardWriteFrame("s1", settle("c1"));
    expect(boardWriteTick("/w/alpha")).toBe(2);
    expect(notify).toHaveBeenCalledTimes(2);
    off();
  });
});

describe("resetBoardWriteSignal — the test-only reset", () => {
  it("returns the tick to 0, drops the listeners, and clears the parked ids", () => {
    liveSession("s1", "/w/alpha");
    const notify = vi.fn();
    const off = subscribeBoardWrite(notify);

    raiseBoardWrite("/w/alpha");
    noteBoardWriteFrame("s1", announce("c1", "create_task"));
    expect(boardWriteTick("/w/alpha")).toBe(1);

    resetBoardWriteSignal();
    off();

    // The tick is back to 0.
    expect(boardWriteTick("/w/alpha")).toBe(0);

    // The listeners are gone: a raise after the reset notifies nobody (and, with no
    // subscribers, records nothing).
    notify.mockClear();
    raiseBoardWrite("/w/alpha");
    expect(notify).not.toHaveBeenCalled();
    expect(boardWriteTick("/w/alpha")).toBe(0);

    // The parked ids are gone. Re-subscribe so a raise WOULD be observable, then send
    // the terminal frame for the id that was parked before the reset: a surviving
    // entry would tick here.
    const after = vi.fn();
    const offAfter = subscribeBoardWrite(after);
    noteBoardWriteFrame("s1", settle("c1"));
    expect(boardWriteTick("/w/alpha")).toBe(0);
    expect(after).not.toHaveBeenCalled();
    offAfter();
  });
});

describe("the module's shape, pinned at the source", () => {
  const IMPL = "src/store/boardWriteSignal.ts";

  it("never reads rawOutput or details in CODE (the header is REQUIRED to name both in prose)", () => {
    const code = stripJsComments(readFileSync(IMPL, "utf8"));
    // The two words the recogniser must not touch, in either spelling of access.
    expect(code).not.toContain("rawOutput");
    expect(code).not.toContain("details");
    // …and the prose really does name them, which is why the raw file cannot be
    // grepped for this. Without this half the case above is vacuous: a module that
    // never mentioned either word anywhere would pass it too.
    const raw = readFileSync(IMPL, "utf8");
    expect(stripJsComments(raw)).not.toBe(raw);
    expect(raw).toContain("rawOutput");
    expect(raw).toContain("details");
  });

  it("no cast on the frame fields, no parked.clear(), no localStorage, no async on the hot path", () => {
    const code = stripJsComments(readFileSync(IMPL, "utf8"));
    // A cast would silence the very error that forces the tag gate.
    expect(code).not.toMatch(/(title|status|toolCallId) as /);
    // The bound is evict-oldest.
    expect(code).not.toContain("parked.clear()");
    // Nothing is persisted (a board write is not a preference).
    expect(code).not.toContain("localStorage");
    // The hot path allocates no promise.
    expect(code).not.toMatch(/export async function noteBoardWriteFrame/);
    // The tag gate is the first statement of the recogniser — a compile gate, not a
    // speed filter (`store/advanceAdvice.ts`'s `readAdvanceAdvice` opens the same way).
    expect(code).toMatch(
      /noteBoardWriteFrame\([^)]*\)\s*:\s*void\s*\{\s*(\/\/[^\n]*\n\s*)*if \(update\.sessionUpdate !== "tool_call" && update\.sessionUpdate !== "tool_call_update"\)/,
    );
  });
});
