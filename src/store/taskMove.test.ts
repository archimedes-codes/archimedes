import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  BOARD_REQUIRED,
  moveTaskVerb,
  NO_BOARD,
  type BoardSlice,
  type MoveTaskMode,
} from "./taskMove";
import {
  getBoard,
  listSessions,
  moveTask,
  type SessionInfo,
  type StageWithTasks,
  type TaskCardView,
  type TaskRow,
} from "../lib/tauri";
import { useSessions } from "./sessions";
import { useTasks } from "./tasks";
import { resetStores } from "../test/resetStores";
import type { StoreApi } from "zustand";

/**
 * `src/store/taskMove.ts` — the ONE owner of the cross-column move verb.
 *
 * ## Why this sibling exists (ADR 0113's mirror rule)
 *
 * The file's own header cites it and there was nothing behind it: the module shipped
 * without a test sibling, so its `NO_BOARD` arm — the arm an advice-driven launch uses,
 * and the arm the whole auto-advance chain depends on — was exercised only indirectly.
 * `workflowChain.test.ts`'s no-slice headline case reaches it through
 * `launchTaskSession`, and a chain of three collaborators between the assertion and the
 * arm means the case pins the SUCCESS half and nothing else.
 *
 * ## The hole this closes
 *
 * `taskLaunch.launchTaskSession` turns a `null` out of this verb into a THROW, and the
 * chain turns that throw into `launch_refused`. So the value this verb answers on a
 * REFUSED slice-free move is the difference between "the card stayed put, and the
 * transcript says so" and "the card stayed put, and the record claims it moved".
 * A regression returning `toStageSlug` on a refused move — the one-line mutation
 * `return toStageSlug;` moved outside the `try` — kept every existing test green. That
 * is the exact bug class D19 exists to close, and it is pinned here directly.
 *
 * ## Why the slice is hand-rolled rather than taken from `useTasks`
 *
 * `moveTaskVerb` takes its `set`/`get` as ARGUMENTS precisely so it can be driven without
 * the store that usually supplies them (`tasks.ts` forwards to it for exactly that
 * reason: the file is ratcheted at 710 code lines and the verb's second arm would not
 * fit beside it). Driving it directly means a red here names this file's subject and not
 * a wiring bug three layers up, and it makes the `undefined`-slice case trivially
 * expressible — the state the chain actually runs in.
 *
 * ## The barrel is mocked the documented way
 *
 * Spreading `vi.importActual`, because the subject IS the `move_task` wrapper: an
 * un-mocked one calls `invoke`, which rejects outside a webview, and every case would
 * pin a rejection instead of the arm under test.
 */
const SPACE = "/w/alpha";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return { ...actual, moveTask: vi.fn(), listSessions: vi.fn(), getBoard: vi.fn() };
});

function taskRow(overrides: Partial<TaskRow> = {}): TaskRow {
  return {
    id: "tsk_1",
    spacePath: SPACE,
    number: 3,
    title: "Wire the board",
    body: null,
    specPath: null,
    stageSlug: "backlog",
    sortOrder: 0,
    createdAt: 1,
    updatedAt: 1,
    archived: false,
    tags: "",
    ...overrides,
  };
}

function card(task: TaskRow): TaskCardView {
  return { task, sessions: [], costUsd: null, artifactKeys: [], ready: false, readySessions: [] };
}

function column(slug: string, tasks: TaskRow[] = []): StageWithTasks {
  return {
    stage: {
      spacePath: SPACE,
      slug,
      label: slug,
      sortOrder: 0,
      onEnter: "none",
      onEnterSkill: null,
      nextSlugs: null,
      auto: false,
      promptPrefix: null,
    },
    tasks: tasks.map(card),
  };
}

/** A `BoardSlice` this verb can drive: the four fields it is allowed to write, and
 *  nothing else. `set` accepts both shapes zustand's `setState` takes (an object and a
 *  updater function) because the verb uses both. */
function makeSlice(initial: Partial<BoardSlice> = {}): {
  set: StoreApi<BoardSlice>["setState"];
  get: () => BoardSlice;
  slice: () => BoardSlice;
} {
  let state: BoardSlice = {
    boardsBySpace: {},
    boostNotes: {},
    boostErrors: {},
    error: null,
    ...initial,
  };
  return {
    set: (partial) => {
      state = {
        ...state,
        ...(typeof partial === "function" ? partial(state) : partial),
      };
    },
    get: () => state,
    slice: () => state,
  };
}

/** Move `taskRow()` from `backlog` to `implement` through the verb, directly. */
function move(
  store: { set: StoreApi<BoardSlice>["setState"]; get: () => BoardSlice },
  mode: MoveTaskMode,
  toStageSlug = "implement",
  taskId = "tsk_1",
): Promise<string | null> {
  return moveTaskVerb(store.set, store.get, SPACE, taskId, toStageSlug, mode);
}

/** The board the loaded-slice cases use: the card IS in `backlog`, which is not
 *  decoration — `moveTaskVerb` refuses a move whose source column does not hold the card
 *  (a stale gesture beats inventing a column) and returns without calling the command. */
function loadedBoard(): StageWithTasks[] {
  return [
    column("backlog", [taskRow()]),
    column("implement", []),
  ];
}

/** A promise plus its resolver, so a `list_sessions` read can be PARKED at a chosen
 *  instant. Every other mock in this file resolves immediately, and a read that
 *  resolves on its own cannot be made to lose a race — the out-of-order arrival the
 *  ticket case below pins has to be manufactured by hand rather than hoped for. The
 *  same helper `workflowChain.test.ts` uses for the same reason. */
function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void } {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => {
    resolve = (value) => r(value);
  });
  return { promise, resolve };
}

/** A macrotask, to flush a `void`ed refresh whose ordering microtasks cannot pin. */
const macrotask = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(moveTask).mockResolvedValue({ onEnter: "none", boostNote: null, boostError: null, archived: false });
  // The sidebar refresh's read. Defaulted to EMPTY rather than rejected: the cases
  // that do not archive anything must not be able to fail on it, and a bare `vi.fn()`
  // would resolve `undefined` into `mergeArchivedRows` — a crash, not a no-op.
  vi.mocked(listSessions).mockResolvedValue([]);
  // The board read `refresh` performs above. Defaulted to the EMPTY board rather than
  // left as a bare `vi.fn()`: a case that never calls `refresh` must not be able to
  // fail on it, and `undefined` would crash `readBoard`'s slice write.
  vi.mocked(getBoard).mockResolvedValue([]);
});

describe("moveTaskVerb — the slice-free arm (NO_BOARD, D19)", () => {
  it("answers the destination slug when the write lands", async () => {
    // The arm the chain runs on: no `boardsBySpace` entry exists at all, because
    // `App`'s view ternary makes the board and `ChatStream` mutually exclusive, so the
    // Session that claims has never read a board. Refusing there is what left
    // `workflow_runs` holding zero rows against 456 Sessions.
    const store = makeSlice();
    await expect(move(store, NO_BOARD)).resolves.toBe("implement");
    expect(moveTask).toHaveBeenCalledWith(SPACE, "tsk_1", "implement");
  });

  it("answers `null` when the write is REFUSED — and not the slug it was asked for", async () => {
    // THE PIN THIS FILE EXISTS FOR. `Db::move_task` refuses a `board_strict` board whose
    // edge does not exist, and `launchTaskSession` compares this answer against the slug
    // it aimed at: `landed !== slug` is a throw and the chain's `launch_refused`. Return
    // `toStageSlug` from the `catch` instead and a refused move reports success, the card
    // never moves, and the Session that starts carries a `<task stage>` naming a column
    // the card is not in — with every existing test still green.
    vi.mocked(moveTask).mockRejectedValue({
      kind: "strict_move_refused",
      message: "backlog does not lead to implement",
    });
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const store = makeSlice();
      await expect(move(store, NO_BOARD)).resolves.toBeNull();
      expect(moveTask).toHaveBeenCalledTimes(1);
    } finally {
      consoleError.mockRestore();
    }
  });

  it("paints nothing and writes no `error`, on either outcome", async () => {
    // Both skips are FORCED, not chosen: the paint maps `columns` (there are none, so it
    // would store a key holding `undefined`) and the revert re-reads
    // `boardsBySpace[spacePath]` (still none), which answers `null` and turns a move that
    // SUCCEEDED into a `launch_refused`. `error` stays untouched for the same reason the
    // transcript gets the sentence instead: the store's `error` renders only where a board
    // or a canvas is mounted, and writing it would imply a second, unowned report of a
    // failure the caller already received as a `null`.
    const accepted = makeSlice();
    await move(accepted, NO_BOARD);
    expect(accepted.slice()).toEqual({ boardsBySpace: {}, boostNotes: {}, boostErrors: {}, error: null });

    vi.mocked(moveTask).mockRejectedValue({ kind: "command", message: "move refused" });
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const refused = makeSlice();
      await move(refused, NO_BOARD);
      // Not even a `boardsBySpace` KEY for the Space — an entry holding `undefined` is a
      // different answer from "never loaded", and the whole slice contract reads absence.
      expect(refused.slice()).toEqual({ boardsBySpace: {}, boostNotes: {}, boostErrors: {}, error: null });
    } finally {
      consoleError.mockRestore();
    }
  });

  it("discards a `boostNote` rather than failing the move", async () => {
    // A real cost, stated in the header and pinned here so it stays a decision: the
    // note's only surface is a board that by definition is not mounted. The card moved
    // and the answer is still the destination — a discarded warning must not read as a
    // refusal, or a `compact` column would close every chain that enters it.
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "compact",
      boostNote: "no live Session to compact", boostError: null,
      archived: false,
    });
    const store = makeSlice();
    await expect(move(store, NO_BOARD)).resolves.toBe("implement");
    expect(store.slice().boostNotes).toEqual({});
  });

  it("takes the FULL verb when a slice happens to be loaded", async () => {
    // `NO_BOARD` is a claim about what the caller HOLDS, not a demand to skip work: a
    // slice that exists paints for free, and a person watching that board should see the
    // card move. The mode keys on itself and not on `columns === undefined`, which is
    // what keeps a person's drag that races an unload refusing instead.
    const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
    await expect(move(store, NO_BOARD)).resolves.toBe("implement");
    const columns = store.slice().boardsBySpace[SPACE]!;
    expect(columns.find((c) => c.stage.slug === "implement")?.tasks.map((t) => t.task.id)).toContain(
      "tsk_1",
    );
  });
});

describe("moveTaskVerb — the board-required arm (every existing caller)", () => {
  it("refuses with `null` and a sentence when no slice is loaded", async () => {
    // The default, and unchanged: a drag whose endpoints the store cannot see is a stale
    // gesture. The command is never reached — refusing is the whole answer.
    const store = makeSlice();
    await expect(move(store, BOARD_REQUIRED)).resolves.toBeNull();
    expect(moveTask).not.toHaveBeenCalled();
    expect(store.slice().error).toContain("No board loaded");
  });

  it("answers the card's REAL column when the backend refuses, and reverts the paint", async () => {
    // The swallowed refusal, RETURNED — the fact the swallow used to lose, and the reason
    // the chain can tell a move from a refusal at all. The answer comes from the RESTORED
    // slice rather than from `from.stage.slug`, so the return value and the state a caller
    // can observe cannot diverge.
    vi.mocked(moveTask).mockRejectedValue({ kind: "command", message: "strict refusal" });
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
      await expect(move(store, BOARD_REQUIRED)).resolves.toBe("backlog");
      const columns = store.slice().boardsBySpace[SPACE]!;
      expect(columns.find((c) => c.stage.slug === "implement")?.tasks).toHaveLength(0);
      expect(columns.find((c) => c.stage.slug === "backlog")?.tasks.map((t) => t.task.id)).toContain(
        "tsk_1",
      );
      expect(store.slice().error).toContain("strict refusal");
    } finally {
      consoleError.mockRestore();
    }
  });

  it("answers the card's real column for a stale gesture, without calling the command", async () => {
    // The endpoints are checked before anything is written, and the ANSWER is still the
    // card's column rather than the one that was asked for: a caller that meant to move it
    // must be able to see that it did not.
    const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
    await expect(move(store, BOARD_REQUIRED, "ghost")).resolves.toBe("backlog");
    expect(moveTask).not.toHaveBeenCalled();
  });

  it("answers the current column for a same-column drop, without calling the command", async () => {
    // The loaded slice has always had this guard — and it is the guard the slice-free arm
    // was missing (F5). `resolveStage` is where that case is now caught for BOTH arms,
    // because only the caller holds the `TaskRow`; this pin is the verb's own half.
    const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
    await expect(move(store, BOARD_REQUIRED, "backlog")).resolves.toBe("backlog");
    expect(moveTask).not.toHaveBeenCalled();
  });
});

describe("moveTaskVerb — the boost's FAILURE field (per-Space `boostErrors`)", () => {
  it("holds a `boostError` in its OWN map, leaving `boostNotes` empty", async () => {
    // The two fields must not share a band. `boostNote` says "nothing to do" and renders
    // as advice; `boostError` says "the boost could not be requested" and renders as a
    // failure. One map would force the component to guess which ink a sentence wants,
    // which is how a refusal ends up styled as a hint.
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "compact",
      boostNote: null,
      boostError: "no live session to reach",
      archived: false,
    });
    const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
    await expect(move(store, BOARD_REQUIRED)).resolves.toBe("implement");
    expect(store.slice().boostErrors[SPACE]).toBe("no live session to reach");
    expect(store.slice().boostNotes).toEqual({});
  });

  it("keeps a `boostNote` and a `boostError` apart when one move returns both", async () => {
    // Both arms of the boost CAN answer together (Rust returns two `Option`s), and each
    // belongs in its own map. Asserting the pair pins the write against a future edit that
    // routes both through one key as a "simplification".
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "compact",
      boostNote: "nothing to compact",
      boostError: "the boost could not be requested",
      archived: false,
    });
    const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
    await expect(move(store, BOARD_REQUIRED)).resolves.toBe("implement");
    expect(store.slice().boostNotes[SPACE]).toBe("nothing to compact");
    expect(store.slice().boostErrors[SPACE]).toBe("the boost could not be requested");
  });

  it("a fresh move clears BOTH maps and the previous `error`", async () => {
    // The optimistic clear already existed for `boostNotes` for one reason: an old note
    // describes a DIFFERENT drop. The same argument binds `boostErrors` — and binds
    // `error` harder, because a stale red line above a drag that succeeded is the exact
    // silent-green inversion this repo keeps paying to close.
    const store = makeSlice({
      boardsBySpace: { [SPACE]: loadedBoard() },
      boostNotes: { [SPACE]: "an older warning" },
      boostErrors: { [SPACE]: "an older failure" },
      error: "an older error line",
    });
    await expect(move(store, BOARD_REQUIRED)).resolves.toBe("implement");
    expect(store.slice().boostNotes).toEqual({});
    expect(store.slice().boostErrors).toEqual({});
    expect(store.slice().error).toBeNull();
  });

  it("a `boostError` does not fail the move (the card moved either way)", async () => {
    // The failure is the BOOST's and not the MOVE's: the card changed columns in one
    // committed transaction, and treating a boost refusal as a rejection would revert a
    // paint that is true and answer `null`, which the chain turns into a `launch_refused`
    // on a move that happened.
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "compact",
      boostNote: null,
      boostError: "no live session to reach",
      archived: false,
    });
    const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
    await expect(move(store, BOARD_REQUIRED)).resolves.toBe("implement");
    expect(store.slice().error).toBeNull();
    const columns = store.slice().boardsBySpace[SPACE]!;
    expect(columns.find((c) => c.stage.slug === "implement")?.tasks.map((t) => t.task.id)).toContain(
      "tsk_1",
    );
  });

  it("the REAL store holds the failure map, and one dismiss puts away both bands", async () => {
    // Drives `useTasks` and not the hand-rolled slice, because the two halves pinned here
    // live in `tasks.ts`: the initial state must HOLD `boostErrors` (a missing key makes
    // the optimistic clear evaluate `in undefined` and throw), and `dismissBoostNote`
    // must clear BOTH maps — one button, both sentences.
    resetStores();
    useTasks.setState({ boardsBySpace: { [SPACE]: loadedBoard() } });
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "compact",
      boostNote: "nothing to compact",
      boostError: "the boost could not be requested",
      archived: false,
    });
    await useTasks.getState().moveTask(SPACE, "tsk_1", "implement");
    expect(useTasks.getState().boostNotes[SPACE]).toBe("nothing to compact");
    expect(useTasks.getState().boostErrors[SPACE]).toBe("the boost could not be requested");

    useTasks.getState().dismissBoostNote(SPACE);
    expect(useTasks.getState().boostNotes).toEqual({});
    expect(useTasks.getState().boostErrors).toEqual({});
  });

  it("dismisses a Space holding ONLY a `boostError` (the early return must not skip it)", async () => {
    // The hazard the old shape carried: the guard read `boostNotes` alone, so a Space whose
    // ONLY sentence was a failure could never be dismissed and its red line stayed up
    // forever. Both maps are checked now, and a Space holding neither stays a no-op.
    resetStores();
    useTasks.setState({
      boardsBySpace: { [SPACE]: loadedBoard() },
      boostErrors: { [SPACE]: "the boost could not be requested" },
    });
    useTasks.getState().dismissBoostNote(SPACE);
    expect(useTasks.getState().boostErrors).toEqual({});
    expect(useTasks.getState().boostNotes).toEqual({});
  });
});

describe("moveTaskVerb — the sidebar's Archived section after a cascade (ADR 0124)", () => {
  // The Rust cascade flags every Session linked to an archived card and closes the
  // live ones; the store's row lists were never told. `moveTaskVerb` is the ONE place
  // that sees `outcome.archived`, so the merge that lands those rows in the
  // sidebar's Archived section hangs off it — and it hangs off BOTH arms, because the
  // chain's slice-free move archives cards too.
  //
  // It is `mergeArchivedRows` and NOT `setHistorySessions`, whose own doc warns "do NOT
  // re-run this mid-run": that setter filters live ids out of BOTH lists, so it erased
  // the sticky live+archived entry this describe's second case pins. The merge is
  // APPEND-ONLY on `archivedSessions`, so the hazard is closed by what it does rather
  // than by the database-authority argument — which still holds (the cascade's write
  // completed before this read starts), and still governs `historySessions`, the arm the
  // merge does replace. It is a `.catch` and not an `await` because a `list_sessions`
  // read that LOSES the race would repaint from a pre-cascade snapshot — a stale sidebar
  // beats a drag that never finishes, and the move itself already succeeded either way.
  const archivedRow: SessionInfo = {
    sessionId: "sess_1",
    cwd: SPACE,
    capabilities: {},
    archived: true,
  };
  /** A SECOND archived row, for the case that races two reads: the newer snapshot is
   *  the one with TWO rows in it, so the older snapshot is distinguishable by content
   *  and not merely by which mock returned it. */
  const secondArchivedRow: SessionInfo = {
    sessionId: "sess_2",
    cwd: SPACE,
    capabilities: {},
    archived: true,
  };

  it("an archived outcome re-reads the row lists exactly once", async () => {
    resetStores();
    vi.mocked(listSessions).mockResolvedValue([archivedRow]);
    const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "none",
      boostNote: null, boostError: null,
      archived: true,
    });
    await expect(move(store, BOARD_REQUIRED)).resolves.toBe("implement");
    await vi.waitFor(() => expect(listSessions).toHaveBeenCalledTimes(1));
    // The argument is `true`: WITHOUT it the read omits archived rows entirely and the
    // section the whole feature writes to would be repainted EMPTY.
    expect(listSessions).toHaveBeenCalledWith(true);
    expect(useSessions.getState().archivedSessions).toEqual([archivedRow]);
    expect(useSessions.getState().historySessions).toEqual([]);
  });

  it("the refresh KEEPS a sticky live+archived row in `archivedSessions`", async () => {
    // THE MID-RUN HAZARD, and the reason the refresh is a MERGE and not the boot
    // re-split. `resumeSession` deliberately leaves a resumed archived Session in
    // `archivedSessions` WHILE it is live (the Archived view filters live ids out, so
    // the row renders once, in its Space group) — the sticky pair. `setHistorySessions`
    // computes `liveIds` from `state.sessions` and drops those ids from BOTH lists, so
    // running it here erased the pair, and the erasure is not cosmetic:
    // `handleSessionClosed`'s sticky guard reads `isArchived` off THIS list, so the next
    // close files the row under `historySessions`, and `unarchiveSession` no-ops on the
    // id it can no longer find.
    //
    // The arrival fact makes this reachable on EVERY archive now, not only on one whose
    // linked Sessions were closed: `MoveTaskOutcome.archived` answers for the ARRIVAL, so
    // a zero-link card refreshes these rows too, mid-run.
    resetStores();
    // The sticky pair, seeded the way `resumeSession` leaves it: live AND archived.
    useSessions.setState({
      sessions: [{ ...archivedRow, archived: false }],
      archivedSessions: [archivedRow],
    });
    // The database agrees the row is archived — it is the LIVE copy that carries no flag.
    vi.mocked(listSessions).mockResolvedValue([archivedRow]);
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "none",
      boostNote: null, boostError: null,
      archived: true,
    });
    const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
    await expect(move(store, BOARD_REQUIRED)).resolves.toBe("implement");
    await vi.waitFor(() => expect(listSessions).toHaveBeenCalledTimes(1));
    // STILL there. A refresh that never REMOVES an id the store already holds cannot
    // un-archive anything, whatever the snapshot's live-id arithmetic says.
    expect(
      useSessions.getState().archivedSessions.map((s) => s.sessionId),
    ).toEqual(["sess_1"]);
    // And the live row is untouched — the refresh owns the stored lists, not `sessions`.
    expect(
      useSessions.getState().sessions.map((s) => s.sessionId),
    ).toEqual(["sess_1"]);
  });

  it("an ordinary move re-read nothing (no cascade, no reason to refetch)", async () => {
    resetStores();
    const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
    await expect(move(store, BOARD_REQUIRED)).resolves.toBe("implement");
    expect(listSessions).not.toHaveBeenCalled();
  });

  it("the SLICE-FREE arm re-reads too — the chain archives cards through this verb", async () => {
    // The arm an auto-advance chain into the Archive runs on. A refresh bolted to the
    // loaded arm alone would leave every chained archive with a stale sidebar, which is
    // the half of the feature a person is most likely to notice.
    resetStores();
    vi.mocked(listSessions).mockResolvedValue([archivedRow]);
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "none",
      boostNote: null, boostError: null,
      archived: true,
    });
    const store = makeSlice();
    await expect(move(store, NO_BOARD)).resolves.toBe("implement");
    await vi.waitFor(() => expect(listSessions).toHaveBeenCalledTimes(1));
    expect(useSessions.getState().archivedSessions).toEqual([archivedRow]);
  });

  it("a REFUSED read leaves the move accepted (the drag is not held by a repaint)", async () => {
    // The `.catch` and not the `await`, pinned: a rejected `list_sessions` must not
    // turn an archived card into a failed drag. The verb still answers the destination,
    // the slice keeps the card, and `error` stays clean — the sidebar is merely stale,
    // which is what the next board read fixes.
    resetStores();
    vi.mocked(listSessions).mockRejectedValue({ kind: "command", message: "read failed" });
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "none",
      boostNote: null, boostError: null,
      archived: true,
    });
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
      await expect(move(store, BOARD_REQUIRED)).resolves.toBe("implement");
      await vi.waitFor(() => expect(listSessions).toHaveBeenCalledTimes(1));
      expect(store.slice().error).toBeNull();
      expect(useSessions.getState().archivedSessions).toEqual([]);
    } finally {
      consoleError.mockRestore();
    }
  });

  it("an OLDER archive read that lands last does not repaint a NEWER snapshot", async () => {
    // THE READ-ORDERING TICKET. Two archives are in flight — two drags, or a drag and
    // a chain — and each fires its own `list_sessions(true)`. The merge REPLACES
    // `historySessions` from whichever snapshot it is handed (only `archivedSessions` is
    // append-only), so without a ticket whichever reply ARRIVES last wins, and the older
    // read answers about a world the second archive has already moved on from: the
    // sidebar loses a row it should show, with no error and no hint, until the next
    // board read.
    //
    // WHERE THIS PIN LIVES NOW, and why it moved. It used to assert on
    // `archivedSessions`, because `setHistorySessions` replaced BOTH lists and an older
    // snapshot could un-archive the second card's row. The refresh is append-only on
    // that arm now — which is what keeps a sticky live+archived row alive — so an older
    // reply can no longer shrink it, and an assertion there would pass with the ticket
    // DELETED (verified: removing the `ticket !== archivedRefreshEpoch` guard left that
    // shape green). The stale write still lands, and it still shows, in the arm that IS
    // replaced: `historySessions`. That is what this asserts now, so the guard is still
    // the thing that fails the case.
    //
    // The rule is START order, not arrival order — arrival order is what the bug is
    // made of, so it cannot also be the tie-breaker. This is the in-repo precedent at
    // `sessions.ts`'s `refreshTaskNumbers` / `taskNumbersEpoch`, reused rather than
    // reinvented, INCLUDING its no-reset property: that epoch is a module `let`
    // `resetStores.ts` names as unreachable and gives no named reset, because a ticket
    // counter needs none — every read takes the next number, so a later test's single
    // read always holds the newest ticket whatever an earlier test left the counter at.
    //
    // The two moves are driven one after the other so the DISPATCH order is fixed by
    // the test and not raced; both reads are parked, so neither can resolve while the
    // other is being issued.
    resetStores();
    // A STORED (un-archived) row, present in the NEWER snapshot and absent from the
    // older one — the row the stale reply would drop out of the History list.
    const storedRow: SessionInfo = {
      sessionId: "sess_3",
      cwd: SPACE,
      capabilities: {},
      archived: false,
    };
    const older = deferred<SessionInfo[]>();
    const newer = deferred<SessionInfo[]>();
    vi.mocked(listSessions)
      .mockImplementationOnce(() => older.promise)
      .mockImplementationOnce(() => newer.promise);
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "none",
      boostNote: null, boostError: null,
      archived: true,
    });

    await move(makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } }), BOARD_REQUIRED);
    await vi.waitFor(() => expect(listSessions).toHaveBeenCalledTimes(1));
    await move(makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } }), BOARD_REQUIRED);
    await vi.waitFor(() => expect(listSessions).toHaveBeenCalledTimes(2));

    // The LATER read answers FIRST, and it lands: two archived rows plus the stored one,
    // the newest truth.
    newer.resolve([archivedRow, secondArchivedRow, storedRow]);
    await vi.waitFor(() =>
      expect(useSessions.getState().archivedSessions).toEqual([
        archivedRow,
        secondArchivedRow,
      ]),
    );
    expect(useSessions.getState().historySessions).toEqual([storedRow]);

    // ...then the OLDER read answers. Its snapshot predates the second archive AND does
    // not know the stored row, so writing it would blank the History list. Discarded.
    older.resolve([archivedRow]);
    await macrotask();
    expect(useSessions.getState().historySessions).toEqual([storedRow]);
    expect(useSessions.getState().archivedSessions).toEqual([
      archivedRow,
      secondArchivedRow,
    ]);
    expect(listSessions).toHaveBeenCalledTimes(2);
  });

  it("the ticket does not make the refresh awaited (a parked read still cannot hold a drag)", async () => {
    // THE OTHER HALF, and the reason the ticket had to be a module counter rather than
    // a promise the verb returns or awaits. `moveTaskVerb` must never be blocked by the
    // repaint: the move already succeeded, the card is already archived, and an `await`
    // here turns a cosmetic sidebar refresh into a drag that hangs. The verb therefore
    // resolves while the read is STILL PARKED — observable only because the read is
    // deferred, which is what this does.
    resetStores();
    const parked = deferred<SessionInfo[]>();
    vi.mocked(listSessions).mockImplementation(() => parked.promise);
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "none",
      boostNote: null, boostError: null,
      archived: true,
    });
    const store = makeSlice({ boardsBySpace: { [SPACE]: loadedBoard() } });
    await expect(move(store, BOARD_REQUIRED)).resolves.toBe("implement");
    // The verb resolved and the optimistic paint is in place, and NOTHING has been
    // written to the sessions store yet — the refresh is still outstanding.
    expect(useSessions.getState().archivedSessions).toEqual([]);
    expect(
      store.slice().boardsBySpace[SPACE]?.find((c) => c.stage.slug === "implement")?.tasks,
    ).toHaveLength(1);
    // Release it so the parked promise is not left dangling for the next case.
    parked.resolve([]);
    await macrotask();
  });
});

describe("moveTaskVerb — the derived `archived` flag across a move (ADR 0124)", () => {
  // `TaskRow.archived` is DERIVED in the Rust read (`stage_slug = 'archive'`), so an
  // optimistic spread that keeps the old `task` and rewrites only `stageSlug` leaves the
  // flag stale for the life of the slice. The honest fix is NOT a third stale-write
  // site in the paint: it is that a board `refresh` re-reads the row and the DB is
  // already right. These two cases pin both halves — the staleness (so nobody "fixes"
  // it by adding a write that can disagree with the server) and the repair.
  //
  // BOTH CASES RESET FIRST, and they are the only two in this file that drive the REAL
  // `useTasks` store rather than a hand-rolled `BoardSlice`. AGENTS.md's rule is
  // explicit: a new test that asserts on store state must reset first, or it can pass
  // for a reason nobody intends — and `flagOf` reads `boardsBySpace` straight out of
  // that store, so without a reset the first assertion is partly a claim about whatever
  // the previous case left behind. The sibling describe above already calls
  // `resetStores()` in every test; this is the same discipline, and it takes the
  // store's OWN `reset()` too because `tasks.ts` guards its `load`/`refresh` epoch with
  // a module `let` that `resetStores.ts` cannot reach (its header says so) and the first
  // case below calls `refresh`.
  beforeEach(() => {
    resetStores();
    useTasks.getState().reset();
  });

  const flagOf = (id: string): boolean | undefined =>
    useTasks
      .getState()
      .boardsBySpace[SPACE]?.flatMap((c) => c.tasks)
      .find((t) => t.task.id === id)?.task.archived;

  it("the optimistic paint leaves the flag stale, and a `refresh` re-reads it from the DB", async () => {
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "none",
      boostNote: null, boostError: null,
      archived: true,
    });
    // The Archive answers the card back the way the read does: `stageSlug` moved AND
    // `archived` derived from it.
    vi.mocked(getBoard).mockResolvedValue([
      column("backlog", []),
      {
        ...column("implement", [taskRow({ stageSlug: "implement" })]),
        tasks: [{ ...card(taskRow({ stageSlug: "implement" })), task: { ...taskRow({ stageSlug: "implement" }), archived: true } }],
      },
    ]);
    useTasks.setState({ boardsBySpace: { [SPACE]: loadedBoard() } });
    await moveTaskVerb(useTasks.setState, useTasks.getState, SPACE, "tsk_1", "implement");
    // STALE, and deliberately so: the spread rewrites `stageSlug` and carries the rest
    // of the row untouched, so the flag still says `false`.
    expect(flagOf("tsk_1")).toBe(false);
    await useTasks.getState().refresh(SPACE);
    expect(flagOf("tsk_1")).toBe(true);
  });

  it("the slice-free arm paints NOTHING, so it leaves no stale flag behind", async () => {
    // The chain's arm has no slice to make stale — the whole reason it skips the paint.
    useTasks.setState({ boardsBySpace: {} });
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "none",
      boostNote: null, boostError: null,
      archived: true,
    });
    await expect(
      moveTaskVerb(useTasks.setState, useTasks.getState, SPACE, "tsk_1", "implement", NO_BOARD),
    ).resolves.toBe("implement");
    expect(useTasks.getState().boardsBySpace[SPACE]).toBeUndefined();
  });
});
