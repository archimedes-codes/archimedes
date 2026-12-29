import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor, within } from "@testing-library/react";

import TasksBoard from "./TasksBoard";
import { useTasks } from "../store/tasks";
import { useSessions } from "../store/sessions";
import { useWorkflowGraph } from "../store/workflowGraph";
import { useRemoteTarget } from "../store/remoteTarget";
import {
  boardWriteTick,
  raiseBoardWrite,
  resetBoardWriteSignal,
} from "../store/boardWriteSignal";
import { resetStores } from "../test/resetStores";
import { clearSkillCatalogCache } from "../hooks/useSkillCatalog";
import {
  getBoard,
  listenLeverSyncApplied,
  type LeverSyncAppliedPayload,
  type StageDto,
  type StageWithTasks,
  type TaskCardView,
  type TaskRow,
} from "../lib/tauri";

/**
 * THE BOARD RE-READS ITSELF WHEN A TURN SETTLES — gap §2 item 3 of
 * `docs/features/task-board-known-gaps.md` ("a card the model writes is invisible
 * until the board is remounted").
 *
 * ## The non-vacuity case is the first one, and it is the whole file
 *
 * `a card the model writes appears WITHOUT a remount` renders the board ONCE, writes
 * a second card into what the READ answers, settles a turn, and asserts the second
 * card appears. Nothing unmounts, nothing re-renders the board with a new key, no
 * Space change. Remove the settle trigger from `useTaskBoardAutoRefresh` and the
 * case goes red with ONE card on screen — that is the mutation the branch was
 * required to prove, and the reason this file exists separately from
 * `TasksBoard.test.tsx` (which is at 998 code lines against a 1,000 test gate —
 * re-measured with the ratchet's own instrument, `grep -vcE '^[[:space:]]*(//|\*|/\*|$)'`
 * — and whose subject is the board's anatomy, not its refresh scheduling).
 *
 * ## Why the trigger is a turn SETTLE and what that claim rests on
 *
 * The local triggers come from the frontend signals and `lever-sync-applied`, which
 * reports corpus changes pulled by background or manual sync. The earlier candidates
 * the frontend did not already receive were checked against the Rust, read-only:
 *
 *  - `agent_settled` is the engine's settle frame, and the desktop deliberately does
 *    NOT forward it: `router.rs`'s `WorkerInboundEvent::Event` arm says
 *    "Internal bookkeeping ONLY (NOT the `TauriSink` — forwarding would
 *    DOUBLE-DELIVER every `session-update` the loop emits both as an `RpcEvent` and
 *    as a `session-update` `SinkFrame`)". So no renderer event carries a settle.
 *  - `session-closed` fires when the WORKER exits (a pause/close), not per turn, so
 *    it is too rare — a long-lived Session would never repaint the board.
 *  - `turnCompleted` → `inTurn[sessionId] = false` is the frontend's OWN settle, and
 *    it provably fires: `sendPrompt` resolves on `agent_settled` (the router's
 *    `resolve_turn`), and every dispatch path calls `turnCompleted` on the other side
 *    of that await (`useChatPromptDispatch`, `usePromptQueueFlusher`,
 *    `store/taskLaunch`). `handleSessionClosed` clears the same flag, so a close or a
 *    crash reads as a fall too — which is right, a dead Worker ended the turn.
 *
 * So the falling edge of `useSessions.inTurn` IS the settle signal that reaches the
 * renderer — and as of the mid-turn raise it is NO LONGER THE ONLY trigger: the
 * board-write tick (see `store/boardWriteSignal`) repaints the same board while a
 * turn is still open, and the edge is now ANY decrease of the in-turn COUNT, so a
 * fall from two open turns to one repaints too. `store/taskLaunch`'s own comment
 * still names the settle: "`turnCompleted` is the ONLY frontend path that clears
 * `inTurn`".
 *
 * ## What the board must NOT do while it re-reads
 *
 * Not blank. `useTasks.refresh` never writes `loading` (its own doc and
 * `tasksRefresh.test.ts` hold that), and the cases below assert the loaded columns
 * stay on screen across the refresh rather than being replaced by the spinner — the
 * most likely way this feature ships visibly broken.
 */

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    getBoard: vi.fn(),
    listenLeverSyncApplied: vi.fn().mockResolvedValue(() => undefined),
    createTask: vi.fn(),
    getTask: vi.fn(),
    editTask: vi.fn(),
    moveTask: vi.fn(),
    reorderTasks: vi.fn(),
    linkSession: vi.fn(),
    createStage: vi.fn(),
    renameStage: vi.fn(),
    setStageSkill: vi.fn(),
    setStageNext: vi.fn(),
    reorderStages: vi.fn(),
    deleteStage: vi.fn(),
    setBoardStrict: vi.fn(),
    getBoardStrict: vi.fn().mockResolvedValue(false),
    writeArtifact: vi.fn(),
    getArtifact: vi.fn(),
    startTaskSession: vi.fn(),
    sendPrompt: vi.fn(),
    setSessionConfigOption: vi.fn(),
    listSkills: vi.fn().mockResolvedValue([]),
    listAgentDefinitionsForSpace: vi.fn().mockResolvedValue([]),
    listSpaceListing: vi
      .fn()
      .mockResolvedValue({ entries: [], truncated: false }),
    listCompletionEntries: vi.fn().mockResolvedValue({
      entries: [],
      truncated: false,
    }),
  };
});

const SPACE = "/w/alpha";

const stage = (slug: string, sortOrder: number): StageDto => ({
  spacePath: SPACE,
  slug,
  label: slug[0]!.toUpperCase() + slug.slice(1),
  sortOrder,
  onEnter: "none",
  onEnterSkill: null,
  nextSlugs: null,
  auto: false,
  promptPrefix: null,
});

const task = (id: string, number: number): TaskRow => ({
  id,
  spacePath: SPACE,
  number,
  title: `Card ${number}`,
  body: null,
  specPath: null,
  stageSlug: "backlog",
  sortOrder: number - 1,
  createdAt: 1,
  updatedAt: 1,
  // REQUIRED on the wire type since ADR 0124: derived in the read from `stage_slug`,
  // and `false` is every card outside the Archive. `tags` is the parsed cell, `""`
  // for a card with no tags.
  archived: false,
  tags: "",
});

const card = (id: string, number: number): TaskCardView => ({
  task: task(id, number),
  sessions: [],
  costUsd: null,
  artifactKeys: [],
  ready: false,
  readySessions: [],
});

/** One column. `titles` are the card NUMBERS the read answers with, so a case says
 *  "the board now answers with TWO cards" instead of rebuilding a wire shape. */
const boardWith = (...numbers: number[]): StageWithTasks[] => [
  {
    stage: stage("backlog", 0),
    tasks: numbers.map((n) => card(`t${n}`, n)),
  },
];

/** How many cards the rendered board shows. */
const renderedCards = () => screen.queryAllByTestId("task-card-slot").length;

const board = () => screen.getByTestId("tasks-board");

/** Open a turn on a Session and then settle it — the exact store sequence a real
 *  prompt run leaves behind (`beginTurn` on dispatch, `turnCompleted` on the other
 *  side of the `sendPrompt` await). */
const runAndSettleTurn = (sessionId: string) => {
  act(() => {
    useSessions.getState().beginTurn(sessionId);
  });
  act(() => {
    useSessions.getState().turnCompleted(sessionId, "end_turn");
  });
};

/** Open a turn and LEAVE it open — the shape a mid-turn board write lives inside. */
const openTurn = (sessionId: string) => {
  act(() => {
    useSessions.getState().beginTurn(sessionId);
  });
};

/** Settle an open turn without opening it here (the pair of `openTurn`). */
const settleTurn = (sessionId: string) => {
  act(() => {
    useSessions.getState().turnCompleted(sessionId, "end_turn");
  });
};

/** Raise the board-write signal OUTSIDE React, the way the batched `session-update`
 *  seam does (`noteBoardWriteFrame` → `raiseBoardWrite` on a terminal tool frame).
 *  `act` so the `useSyncExternalStore` listeners it wakes flush synchronously. */
const raise = (spacePath: string) => {
  act(() => {
    raiseBoardWrite(spacePath);
  });
};

// REAL timers throughout. `waitFor` spins on the real clock, so faking it here turns
// every wait into a 20 s timeout; the debounce is 350 ms, so a `waitFor` with a 2 s
// ceiling covers it with room, and the "only one read" case asserts a COUNT after a
// real 1.2 s pause rather than a tick count.
const SETTLE_WAIT = { timeout: 2000 };
/** Longer than the debounce, so a burst has definitely fired and a non-refresh has
 *  definitely NOT been missed for want of time. */
const LONGER_THAN_DEBOUNCE_MS = 1200;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

beforeEach(() => {
  resetStores();
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  useTasks.getState().reset();
  clearSkillCatalogCache();
  // THE TICK IS MODULE-SCOPED: `resetStores()` cannot reach a module `let` (its own
  // header says so), and THIS file raises the signal, so without this the isolation
  // inside the file would depend on case order. The rule `boardWriteSignal.ts` states
  // for every file that can raise.
  resetBoardWriteSignal();
  useSessions.setState({ activeSpacePath: SPACE });
  vi.mocked(getBoard).mockReset();
  vi.mocked(listenLeverSyncApplied).mockReset();
  vi.mocked(listenLeverSyncApplied).mockResolvedValue(() => undefined);
});

describe("the board re-reads itself when a turn settles", () => {
  it("a card the model writes appears WITHOUT a remount", async () => {
    // THE NON-VACUITY PROOF. One render, one mount, no key change, no Space change.
    // The model's `create_task` lands in the database; the only thing that can put it
    // on screen is a re-read, and the only thing that triggers one is the settle.
    //
    // Delete the trigger from `useTaskBoardAutoRefresh` and this reddens holding ONE
    // card, which is the gap the doc records.
    vi.mocked(getBoard)
      .mockResolvedValueOnce(boardWith(1))
      .mockResolvedValueOnce(boardWith(1, 2));

    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    expect(getBoard).toHaveBeenCalledTimes(1);

    runAndSettleTurn("sess_model");

    await waitFor(() => expect(renderedCards()).toBe(2), SETTLE_WAIT);
    expect(getBoard).toHaveBeenCalledTimes(2);
  });

  it("the board does NOT blank while it re-reads (no spinner, columns stay)", async () => {
    // THE FLASH CHECK, and the reason the refresh is a SILENT read rather than a
    // second `load`. Asserted on what is ON SCREEN across the debounce window: the
    // one card the user was looking at never leaves, and `Loading the task board…`
    // never appears.
    vi.mocked(getBoard)
      .mockResolvedValueOnce(boardWith(1))
      .mockResolvedValueOnce(boardWith(1, 2));

    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);

    // MID-WINDOW, before the debounce has elapsed: the board is still the board and
    // no spinner has appeared. This is the frame a `loading`-writing refresh would
    // have blanked.
    runAndSettleTurn("sess_model");
    expect(screen.queryByText("Loading the task board…")).toBeNull();
    expect(renderedCards()).toBe(1);

    await waitFor(() => expect(renderedCards()).toBe(2), SETTLE_WAIT);
    expect(screen.queryByText("Loading the task board…")).toBeNull();
    expect(useTasks.getState().loading).toBe(false);
    await waitFor(() => expect(renderedCards()).toBe(2));
    // And the original card was never replaced by a placeholder on the way there.
    expect(within(board()).getAllByTestId("task-card")).toHaveLength(2);
  });

  it("N settles in one beat cause ONE read (the debounce)", async () => {
    // The brief's requirement, stated as a count: a settling turn must not fire N
    // board reads. Three Sessions settle before the debounce elapses; the model
    // would otherwise pay three `get_board` calls for one batch of writes — and
    // `get_board` is not a pure read (ADR 0090's lazy stage seeding).
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    expect(getBoard).toHaveBeenCalledTimes(1);

    runAndSettleTurn("s1");
    runAndSettleTurn("s2");
    runAndSettleTurn("s3");

    // Past the debounce with room to spare: the burst is over and it fired ONCE.
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    expect(getBoard).toHaveBeenCalledTimes(2);
  });

  it("a turn START does not refresh — only the fall does", async () => {
    // The other half of "turn settle". A rise is a turn beginning: nothing has been
    // written yet, and refreshing on it would fire a read on every prompt the user
    // sends, before the model has had a chance to call a tool.
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);

    act(() => {
      useSessions.getState().beginTurn("s1");
    });
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    expect(getBoard).toHaveBeenCalledTimes(1);
  });

  it("a settle with NO Space open reads nothing at all", async () => {
    // `refresh(null)` is not a thing and a Space with no selection has no board. The
    // guard is what keeps a background Session's settle from firing a read for a
    // Space nobody has selected.
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);

    act(() => {
      useSessions.setState({ activeSpacePath: null });
    });
    runAndSettleTurn("s1");
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    // Exactly the mount read. (The Space-change effect cannot re-fire either, because
    // a null Space returns before `load`.)
    expect(getBoard).toHaveBeenCalledTimes(1);
  });

  it("a close counts as a settle (a dead Worker ended the turn too)", async () => {
    // `handleSessionClosed` clears `inTurn` through the same contract spread, so a
    // close is a fall. That is the right answer — a crashed or closed turn is over,
    // and any card it managed to write should show — and it is the reason the trigger
    // reads the FLAG and not `turnCompleted` itself.
    vi.mocked(getBoard)
      .mockResolvedValueOnce(boardWith(1))
      .mockResolvedValueOnce(boardWith(1, 2));
    useSessions.setState({ sessions: [{ ...row("s1", SPACE) }] });
    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);

    act(() => {
      useSessions.getState().beginTurn("s1");
    });
    act(() => {
      useSessions.getState().handleSessionClosed("s1", "user", undefined);
    });

    await waitFor(() => expect(renderedCards()).toBe(2), SETTLE_WAIT);
  });

  it("an UNMOUNTED board never reads (no read for a surface nobody is looking at)", async () => {
    // The cost decision, pinned. The hook is mounted by the board and the canvas, not
    // by `App`, so a settle while the board is closed fires NO read — the next mount
    // reads fresh anyway, and a Space's stages are only ever seeded by a read someone
    // asked for. This is also what keeps the feature from turning every prompt in the
    // app into a `get_board` call.
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    const { unmount } = render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    unmount();

    runAndSettleTurn("s1");
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    expect(getBoard).toHaveBeenCalledTimes(1);
  });

  // -------------------------------------------------------------------------
  // THE MID-TURN TRIGGER (the board-write tick) AND THE 2→1 FALL.
  //
  // Everything above is the settle half, which shipped first. These seven cases are
  // the second trigger (`store/boardWriteSignal`'s tick, raised from the batched
  // `session-update` seam) and the widening of the settle edge from the fall of the
  // whole `inTurn` map to ANY decrease of its count.
  // -------------------------------------------------------------------------

  it("a board write repaints MID-TURN, while another turn is still open", async () => {
    // THE NON-VACUITY CASE FOR THE TICK, and the case the pre-change hook CANNOT
    // pass: two turns are open and neither has fallen, so `inTurn`'s boolean never
    // moved and the old selector had nothing to react to. The model's `create_task`
    // terminal frame raises the tick; that alone must produce the read.
    vi.mocked(getBoard)
      .mockResolvedValueOnce(boardWith(1))
      .mockResolvedValueOnce(boardWith(1, 2));
    openTurn("a");
    openTurn("b");

    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    expect(getBoard).toHaveBeenCalledTimes(1);

    raise(SPACE);

    await waitFor(() => expect(renderedCards()).toBe(2), SETTLE_WAIT);
    expect(getBoard).toHaveBeenCalledTimes(2);
    // And the repaint is the SILENT one: `refresh`, never `load`.
    expect(useTasks.getState().loading).toBe(false);
  });

  it("a fall from TWO in-turn Sessions to ONE repaints (the 2 to 1 case)", async () => {
    // THE MUTATION PROOF against the header's deleted argument. The old docblock
    // claimed a 2→1 fall need not fire because "the debounce would collapse a
    // 2→1→0 into one read anyway" — which only holds when the last fall arrives, and
    // a Session that parks on a permission request never settles. One of two open
    // turns ends; that IS a settle for the board and must read.
    //
    // Replace the count selector with the old `anyInTurn` boolean and this reddens:
    // the boolean is `true` before and `true` after, so no edge exists.
    vi.mocked(getBoard)
      .mockResolvedValueOnce(boardWith(1))
      .mockResolvedValueOnce(boardWith(1, 2));
    openTurn("a");
    openTurn("b");

    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    expect(getBoard).toHaveBeenCalledTimes(1);

    settleTurn("a");

    await waitFor(() => expect(renderedCards()).toBe(2), SETTLE_WAIT);
    expect(getBoard).toHaveBeenCalledTimes(2);
  });

  it("a board write for ANOTHER Space does not read this Space", async () => {
    // The tick is per-Space and the read is per-Space: a write that landed in a
    // Space this board is not showing is none of its business. This is the case the
    // primitive-per-Space snapshot in `boardWriteSignal` exists to make cheap.
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);

    raise("/w/other");
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    expect(getBoard).toHaveBeenCalledTimes(1);
  });

  it("a board write with NO Space open reads nothing", async () => {
    // `boardWriteTick(null)` is 0 by contract, so there is no edge to see, and
    // `refresh(null)` is not a thing. The same guard the settle path leans on.
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);

    act(() => {
      useSessions.setState({ activeSpacePath: null });
    });
    raise(SPACE);
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    expect(getBoard).toHaveBeenCalledTimes(1);
  });

  it("the tick does not fire a second read on MOUNT", async () => {
    // A mount is not a tick. The board's own mount `load` is this Space's read, and
    // the tick effect must add nothing to it — including for a Space whose tick is
    // already > 0 when the board first appears (that is the switch case below).
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    render(<TasksBoard />);

    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    expect(getBoard).toHaveBeenCalledTimes(1);
  });

  it("switching INTO a Space whose tick is ALREADY > 0 adds no tick read", async () => {
    // THE CASE WITH TEETH, and the shape that gives them. A write lands in B while
    // the user is looking at A, so B's tick is 1 the moment B is opened. The tick
    // effect must SEED its ref with the tick it is looking at on a Space change —
    // a Space switch is not an edge — otherwise the stale ref (A's value, 0) differs
    // from B's live tick (1) and the switch fires a read on top of the mount read
    // this Space was going to get anyway.
    //
    // MUTATION PROOF: drop the `spaceRef` re-seed and this reddens with TWO calls
    // for B. It is written with B's mount read held OPEN (not resolved) so the tick
    // read cannot hide behind the store's epoch, and it is deliberately NOT the
    // "raise for A, then switch" shape, which is green either way: B's tick would be
    // 0, the `tick === 0` bail fires before the ref is consulted, and the Space-change
    // effect cancels A's timer besides. A case that cannot fail is worse than none.
    const BETA = "/w/beta";
    let resolveBeta: ((columns: StageWithTasks[]) => void) | null = null;
    vi.mocked(getBoard).mockImplementation((spacePath: string) =>
      spacePath === SPACE
        ? Promise.resolve(boardWith(1))
        : new Promise<StageWithTasks[]>((resolve) => {
            resolveBeta = resolve;
          }),
    );

    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    expect(boardWriteTick(SPACE)).toBe(0);

    // A write lands in the Space the user is ABOUT to open.
    raise(BETA);
    expect(boardWriteTick(BETA)).toBe(1);
    expect(getBoard).toHaveBeenCalledTimes(1);

    // Switch, with B's mount read still in flight.
    act(() => {
      useSessions.setState({ activeSpacePath: BETA });
    });
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    const readsForBeta = vi
      .mocked(getBoard)
      .mock.calls.filter(([spacePath]) => spacePath === BETA).length;
    expect(readsForBeta).toBe(1);

    // Let the held read settle so nothing is left dangling for the next case.
    await act(async () => {
      resolveBeta?.(boardWith(1));
      await sleep(0);
    });
  });

  it("RETURNING to a Space whose tick is > 0 adds no tick read (the A→B→A round trip)", async () => {
    // The round trip the header's seed argument is about: a write lands in A (A's tick
    // is now 1), the user leaves for B and comes back. A's tick has not gone anywhere —
    // it is 1 and it stays 1 — so the tick effect must treat the arrival as a re-seed
    // and not as an edge, and the ONLY read returning to A costs is the mount `load`
    // the board always pays.
    //
    // MUTATION TESTED, WITH AN HONEST CAVEAT. Deleting the `spaceRef` branch outright
    // reddens the case above (`switching INTO a Space whose tick is ALREADY > 0`), so
    // the branch has a guard. This case additionally pins the round-trip read COUNT,
    // which no other case here does. It does NOT distinguish the seed VALUE: seeding
    // the ref with `0` instead of the tick in front of it keeps all fifteen cases
    // green, measured. The reason is structural — the effect's dep array is
    // `[tick, spacePath]`, so it cannot re-run with an unchanged `tick` on an
    // unchanged Space, and a `0` seed therefore never survives to be compared against
    // a standing non-zero tick. The `0` seed is still the WRONG value (a future dep
    // change would make every return to a raised Space fire), so the seed stays the
    // live tick; but do not cite this file as the reason.
    const BETA = "/w/beta";
    vi.mocked(getBoard).mockImplementation((spacePath: string) =>
      Promise.resolve(spacePath === SPACE ? boardWith(1) : boardWith(3)),
    );

    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    expect(getBoard).toHaveBeenCalledTimes(1);

    // A write lands HERE, so this Space's tick moves to 1 and the mid-turn read fires.
    raise(SPACE);
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });
    expect(boardWriteTick(SPACE)).toBe(1);
    expect(getBoard).toHaveBeenCalledTimes(2);

    // Away and back. Neither leg is an edge.
    act(() => {
      useSessions.setState({ activeSpacePath: BETA });
    });
    await act(async () => {
      await sleep(0);
    });
    act(() => {
      useSessions.setState({ activeSpacePath: SPACE });
    });
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    // Three reads for A, all accounted for: the mount `load`, the mid-turn refresh the
    // raise earned, and the mount `load` that returning to a board always does. The
    // switch back adds NO fourth for the tick, and B's own mount read is not A's.
    const readsForAlpha = vi
      .mocked(getBoard)
      .mock.calls.filter(([spacePath]) => spacePath === SPACE).length;
    expect(readsForAlpha).toBe(3);
  });

  it("a mid-turn raise and a settle inside one beat cause ONE read", async () => {    // ONE debounce, TWO triggers. The tick and the count fall are the same news
    // ("this Space is stale") arriving twice, and the brief's cost argument for the
    // extra trigger is exactly that both paths share one timer: a burst of raises
    // and settles costs ONE `get_board`, not one per trigger.
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    openTurn("a");
    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    expect(getBoard).toHaveBeenCalledTimes(1);

    raise(SPACE);
    settleTurn("a");

    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    expect(getBoard).toHaveBeenCalledTimes(2);
  });
});

describe("lever-sync-applied auto-refresh", () => {
  const emitApplied = async (payload: LeverSyncAppliedPayload) => {
    let callback: ((payload: LeverSyncAppliedPayload) => void) | undefined = undefined;
    vi.mocked(listenLeverSyncApplied).mockImplementation((next) => {
      callback = next;
      return Promise.resolve(() => undefined);
    });
    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    await act(async () => {
      callback?.(payload);
      await sleep(0);
    });
  };

  it("refreshes tasks and reloads workflows for a matching Space", async () => {
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    const refresh = vi
      .spyOn(useTasks.getState(), "refresh")
      .mockResolvedValue(undefined);
    const load = vi.spyOn(useWorkflowGraph.getState(), "load").mockResolvedValue(null);
    await emitApplied({ spacePaths: [SPACE], tasks: true, workflows: true });
    await waitFor(() => expect(refresh).toHaveBeenCalledWith(SPACE), SETTLE_WAIT);
    expect(load).toHaveBeenCalledWith(SPACE);
    refresh.mockRestore();
    load.mockRestore();
  });

  it("refreshes both the board and workflows for a workflow-only event", async () => {
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    const refresh = vi
      .spyOn(useTasks.getState(), "refresh")
      .mockResolvedValue(undefined);
    const load = vi.spyOn(useWorkflowGraph.getState(), "load").mockResolvedValue(null);
    await emitApplied({ spacePaths: [SPACE], tasks: false, workflows: true });
    await waitFor(() => expect(refresh).toHaveBeenCalledWith(SPACE), SETTLE_WAIT);
    expect(load).toHaveBeenCalledWith(SPACE);
    refresh.mockRestore();
    load.mockRestore();
  });

  it("cleans up an unresolved listener without requiring a mocked unlisten", async () => {
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    let resolveSubscription: ((cleanup: (() => void) | undefined) => void) | undefined;
    vi.mocked(listenLeverSyncApplied).mockReturnValue(
      new Promise<(() => void) | undefined>((resolve) => {
        resolveSubscription = resolve;
      }) as Promise<() => void>,
    );
    const view = render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    view.unmount();
    expect(() => resolveSubscription?.(undefined)).not.toThrow();
  });

  it("ignores an event for another Space", async () => {
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    const refresh = vi
      .spyOn(useTasks.getState(), "refresh")
      .mockResolvedValue(undefined);
    const load = vi.spyOn(useWorkflowGraph.getState(), "load").mockResolvedValue(null);
    await emitApplied({ spacePaths: ["/w/other"], tasks: true, workflows: true });
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });
    expect(refresh).not.toHaveBeenCalled();
    expect(load).not.toHaveBeenCalled();
    refresh.mockRestore();
    load.mockRestore();
  });

  it("treats an unknown Space as a refresh of the active Space", async () => {
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    const refresh = vi
      .spyOn(useTasks.getState(), "refresh")
      .mockResolvedValue(undefined);
    await emitApplied({ spacePaths: [], tasks: true, workflows: false });
    await waitFor(() => expect(refresh).toHaveBeenCalledWith(SPACE), SETTLE_WAIT);
    refresh.mockRestore();
  });

  it("suppresses lever-sync-applied refreshes while a Remote target is active", async () => {
    vi.mocked(getBoard).mockResolvedValue(boardWith(1));
    const refresh = vi
      .spyOn(useTasks.getState(), "refresh")
      .mockResolvedValue(undefined);
    const load = vi.spyOn(useWorkflowGraph.getState(), "load").mockResolvedValue(null);

    // Case 1: Remote is already active on mount -> never subscribes.
    useRemoteTarget.setState((state) => ({
      ...state,
      activeTarget: { kind: "remote", deviceId: "dev-remote", name: "Workstation" },
    }));
    const { unmount } = render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    expect(listenLeverSyncApplied).not.toHaveBeenCalled();
    unmount();

    // Case 2: Mounted Local, then switches to Remote before an in-flight event delivers.
    useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
    let callback: ((payload: LeverSyncAppliedPayload) => void) | undefined;
    vi.mocked(listenLeverSyncApplied).mockImplementation((next) => {
      callback = next;
      return Promise.resolve(() => undefined);
    });
    render(<TasksBoard />);
    await waitFor(() => expect(renderedCards()).toBe(1), SETTLE_WAIT);
    act(() => {
      useRemoteTarget.setState((state) => ({
        ...state,
        activeTarget: { kind: "remote", deviceId: "dev-remote", name: "Workstation" },
      }));
    });
    await act(async () => {
      callback?.({ spacePaths: [SPACE], tasks: true, workflows: true });
      await sleep(0);
    });
    expect(refresh).not.toHaveBeenCalled();
    expect(load).not.toHaveBeenCalled();
    refresh.mockRestore();
    load.mockRestore();
  });
});

/** A minimal live-session row — the store's `handleSessionClosed` moves it from
 *  `sessions` to `historySessions` and clears `inTurn` on the way. */
const row = (sessionId: string, cwd: string) => ({
  sessionId,
  cwd,
  capabilities: {},
  archived: false,
});
