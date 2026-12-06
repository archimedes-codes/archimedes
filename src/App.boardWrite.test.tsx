import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";

import App from "./App";
import {
  getBoard,
  listenSessionUpdate,
  listSessions,
  listSpaces,
  sessionRecency,
  type SessionUpdatePayload,
  type StageDto,
  type StageWithTasks,
  type TaskCardView,
  type TaskRow,
} from "./lib/tauri";
import {
  boardWriteTick,
  resetBoardWriteSignal,
  subscribeBoardWrite,
} from "./store/boardWriteSignal";
import { useSessions } from "./store/sessions";
import { useTasks } from "./store/tasks";
import { resetStores } from "./test/resetStores";
import { setNewSpaceDialogOpen } from "./lib/newSpaceDialogState";
import { setAttentionFocusRequest } from "./lib/attentionFocusSignal";

// Node's `fs` through a COMPUTED specifier — this app ships no `@types/node`, so a
// bare `import "node:fs"` does not typecheck. The idiom `store/tasks.test.ts`,
// `lib/tauriBoundary.test.ts` and `store/boardReadyMarks.test.ts` use, borrowed here
// for the ONE assertion below that can only be made against `App`'s SOURCE.
const NODE_FS = "node:" + "fs";
const { readFileSync } = (await import(NODE_FS)) as {
  readFileSync: (path: string, encoding: string) => string;
};

/** Strip JS comments before scanning — the helper those files use. A symbol that
 *  appears only in a doc-comment is PROSE about the raise, not the raise. */
const stripJsComments = (source: string): string =>
  source
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .filter((line) => !/^\s*\/\//.test(line))
    .join("\n");

/**
 * THE LIVE FRAME SEAM RAISES THE BOARD-WRITE SIGNAL — `App.tsx`'s third
 * `createBatchedSessionUpdate` argument offers every item of every batch to
 * `store/boardWriteSignal`'s `noteBoardWriteFrame`, beside the `mark_done` claim seam
 * that was already there.
 *
 * ## What this file pins, and what it deliberately does NOT
 *
 * The defect this line of work removes is a board that silently does nothing: the
 * model's `create_task` lands in the database and the card appears only when the
 * board is remounted. `hooks/useTaskBoardAutoRefresh` already closes the SETTLE half
 * of that gap; the mid-turn half needs a raiser, and the raiser needs the one place
 * every live `session-update` actually passes through — `App.tsx`'s batcher callback
 * (`lib/batchSessionUpdates.ts` explains why the seam is there and not in a store
 * action: the plural `applySessionUpdates` is the live reducer and the singular
 * action's only production caller is `addSystemLine`, so a seam in the singular
 * action would never see a live `tool_call_update` while every mocked test stayed
 * green).
 *
 * So the subject here is WIRING, and the assertion is made at the seam's own output:
 * the signal. A frame pair pushed through the callback a rendered `<App />` handed to
 * `listenSessionUpdate` must raise exactly one tick for the Space the Session lives
 * in. Delete `noteBoardWriteFrame(` from `App.tsx` and the first case below goes red
 * with the tick at 0, which is the mutation this file exists to catch — and the
 * source-level pin at the bottom catches the same deletion in a way that survives a
 * refactor of the callback.
 *
 * THE READ HALF IS HERE TOO, as of the integration — and this paragraph used to say
 * the opposite, so the correction is written down rather than deleted. It once claimed
 * a board RE-READ could not be asserted from this file because it would double-count
 * the read `components/TasksBoardAutoRefresh.test.tsx` owns. That was true while the
 * two halves were separate waves and nothing subscribed; it stopped being true the
 * moment both halves landed in one tree. `the frame pair on the live seam re-reads the
 * MOUNTED board (the card's done-when, end to end)` below pushes a real frame pair
 * through the callback `<App />` handed `listenSessionUpdate` and asserts the further
 * `get_board` for the right Space — the seam-to-read leg neither of the other two
 * files can reach (`store/boardWriteSignal.test.ts` stops at the tick;
 * `TasksBoardAutoRefresh.test.tsx` proves the tick → read leg but raises the signal by
 * CALLING `raiseBoardWrite` itself, so it never pushes a frame). Two proven halves and
 * no seam-to-read proof is how "looks configured, does nothing" ships.
 *
 * The double-count worry was also checked rather than assumed. `raiseBoardWrite`
 * notifies EVERY listener and each mounted surface schedules its OWN debounce, so the
 * honest number is "one read per mounted board surface" — and `<App />` in the Tasks
 * view renders exactly ONE (`view === "board"` mounts `<TasksBoard />`; the only other
 * consumer, `<WorkflowsCanvas />`, sits under `view === "workflows"`, a different arm
 * of the same ternary). This file's instrument subscriber counts notifications and
 * reads nothing, so the total is ONE mount read plus ONE tick-caused read. What stays
 * true from the original paragraph: the consumer's own behaviour — debounce coalescing,
 * the no-blank rule, the unmounted board, the per-Space key — is
 * `TasksBoardAutoRefresh.test.tsx`'s subject and is not re-proved here.
 *
 * ## Why the test holds a subscriber
 *
 * `raiseBoardWrite` returns immediately when `listeners.size === 0` — "nobody is
 * listening means both no work and no memory", the cost argument in the signal's own
 * header. So a raise is OBSERVABLE ONLY behind a subscriber, and the subscriber is
 * the instrument, not the subject: it is the same `useSyncExternalStore` listener the
 * hook installs, and `resetBoardWriteSignal()` clears it between cases so it cannot
 * leak into the next one.
 *
 * ## THE BOOT MOCK IS THE TRAP IN THIS FILE'S SHAPE
 *
 * Copied whole from `App.workflows.test.tsx`, for the reason that file's own header
 * gives: the factory spreads `importActual`, so a boot fetch NOT listed below
 * resolves to the real wrapper, which calls `invoke`, which rejects in jsdom; the
 * boot `Promise.all` then rejects, its `.catch` swallows the reason, and every case
 * here goes red looking unrelated. This file adds NO new `listen*` registration to
 * `App.tsx` and needs no new mock for the same reason.
 */
vi.mock("./lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("./lib/tauri");
  const ok = <T,>(value: T) => vi.fn().mockResolvedValue(value);
  return {
    ...actual,
    // The boot trio + the badge read. All four are required by the `importActual`
    // spread, not by this view's own rendering.
    listSessions: ok([]),
    listSpaces: ok([]),
    sessionRecency: ok([]),
    taskNumbers: ok([]),
    // The catalogs the permanent pane and the chat composer fetch on mount.
    listSkills: ok([]),
    listAgentDefinitionsForSpace: ok([]),
    listAgentDefinitionReports: ok([]),
    listMcpServersEffective: ok([]),
    listSpaceListing: ok({ entries: [], truncated: false }),
    listCompletionEntries: ok({ entries: [], truncated: false }),
    listModels: ok([]),
    listTools: ok([]),
    getSettings: ok({}),
    saveSettings: ok(undefined),
    startSession: ok({
      sessionId: "new1",
      cwd: "/tmp/ws",
      capabilities: {},
      archived: false,
    }),
    loadHistory: ok({ rows: [], hasMore: false, todos: null }),
    // The canvas (and the board, which the round-trip case visits) read the board on
    // MOUNT, so `getBoard` must be mocked or the store's `load` rejects in jsdom.
    getBoard: ok([]),
    getBoardStrict: ok(false),
    setBoardStrict: ok(false),
    getAutoGuards: ok({ maxSteps: null, ceilingUsd: null }),
    setAutoGuards: ok({ maxSteps: null, ceilingUsd: null }),
    createStage: ok([]),
    renameStage: ok([]),
    setStageSkill: ok([]),
    setStageNext: ok([]),
    setStageAuto: ok([]),
    setStagePromptPrefix: ok([]),
    reorderStages: ok([]),
    deleteStage: ok([]),
    writeArtifact: ok([]),
    getArtifact: ok(null),
    createTask: ok({}),
    getTask: ok(null),
    editTask: ok({}),
    moveTask: ok({ onEnter: "none", boostNote: null }),
    reorderTasks: ok(undefined),
    linkSession: ok(undefined),
    startTaskSession: ok({
      sessionId: "new1",
      cwd: "/tmp/ws",
      capabilities: {},
      archived: false,
    }),
    sendPrompt: ok("end_turn"),
    setSessionConfigOption: ok([]),
    readClipboardImage: ok(null),
    readFileBytes: ok(null),
    // Every `listen*` registration resolves a no-op unlisten, and the two attention
    // commands answer — un-mocked, either reaches a real `invoke` in jsdom.
    listenSessionUpdate: ok(() => {}),
    listenSessionClosed: ok(() => {}),
    listenSessionStalled: ok(() => {}),
    listenSessionTitled: ok(() => {}),
    listenPermissionRequest: ok(() => {}),
    listenInteractiveRequest: ok(() => {}),
    listenInteractiveRequestClose: ok(() => {}),
    listenInteractiveEvent: ok(() => {}),
    listenSubagentSessionStarted: ok(() => {}),
    listenSubagentClosed: ok(() => {}),
    listenAttentionAlertClicked: ok(() => {}),
    // ADR 0133's cue listener, mounted at the `App` root: it needs a mock in the SAME commit that mounts it (AGENTS.md's rule — an un-mocked `listen*` runs a real `listen()` in jsdom, and `vitest run` exits non-zero on the unhandled rejection while every test still reports as passed). This file arrived on `main` from PR #249 with all of `App.workflows.test.tsx`'s boot mocks but written before ADR 0133 landed, so the cue listener was the one it could not have carried.
    listenAttentionAlertSound: ok(() => {}),
    raiseAttentionWindow: ok(undefined),
    listenWindowState: ok(() => {}),
    // THE FOUR MAIL LISTENERS (`MailEventBridge`, mounted at the `App` root outside
    // the mode/view ternary). Required for the same reason as the boot trio above:
    // this factory spreads `importActual`, so an un-mocked `listen*` reaches the
    // REAL `listen()`, which rejects in jsdom — green-but-noisy, per test.
    listenMailSyncUpdated: ok(() => {}),
    listenMailAccountStatus: ok(() => {}),
    listenMailOutboxUpdated: ok(() => {}),
    listenMailDraftReady: ok(() => {}),
    attentionArm: ok(undefined),
    attentionDisarm: ok(undefined),
    externalOpen: ok(undefined),
    getWindowState: ok({
      isTiled: false,
      isMaximized: false,
      isFullscreen: false,
      native: false,
    }),
  };
});

// `App` renders `WindowControls`, which calls `getCurrentWindow()` on every render; in
// jsdom `window.__TAURI_INTERNALS__` is undefined and the render throws without this.
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    minimize: vi.fn(),
    toggleMaximize: vi.fn(),
    close: vi.fn(),
    isMaximized: vi.fn().mockResolvedValue(false),
    isFullscreen: vi.fn().mockResolvedValue(false),
    onResized: vi.fn().mockResolvedValue(() => {}),
    onMoved: vi.fn().mockResolvedValue(() => {}),
    outerPosition: { get: vi.fn().mockResolvedValue({ x: 0, y: 0 }) },
    outerSize: { get: vi.fn().mockResolvedValue({ width: 800, height: 600 }) },
  }),
  currentMonitor: vi.fn().mockResolvedValue(null),
}));

const SPACE = "/tmp/ws";
/** A Space NO frame in this file names, so a raise aimed at the wrong Space is
 *  visible as a non-zero tick here rather than as an absence over `SPACE`. */
const OTHER_SPACE = "/tmp/other";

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

const board = (): StageWithTasks[] => [
  { stage: stage("backlog", 0), tasks: [card("t1", 1)] },
];

/** Longer than the hook's 350 ms debounce, so a raise that WAS meant to schedule a
 *  read has definitely been given its window. REAL timers throughout — the idiom
 *  `components/TasksBoardAutoRefresh.test.tsx` states for the same reason: `waitFor`
 *  and friends spin on the real clock, and faking it turns a wait into a timeout. */
const LONGER_THAN_DEBOUNCE_MS = 1200;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Drain the batcher: the seam runs inside ONE `requestAnimationFrame`, so the push
 *  above does not reach `apply` and the callback until a real frame has fired. The
 *  wait is 50 ms and not 0 because jsdom's `pretendToBeVisual` clock fires `rAF` on a
 *  ~16 ms tick — a `setTimeout(0)` resolves FIRST, the batch is still pending, and the
 *  assertion below reads a tick of 0 for a raise that simply has not run yet. */
const drainFrame = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 50));
  });

/** Render, let the boot trio land, give the app an ACTIVE Space whose board loads, and
 *  walk through the sidebar's `Tasks` door so a real board is on screen.
 *
 *  The order is the point, not ceremony (the same reason `App.test.tsx`'s helper gives):
 *  the boot effect calls `setSpaces([])`, which rewrites `activeSpacePath`
 *  unconditionally, so a seed placed before the drain is erased by the boot effect
 *  rather than by the click. The `getBoard` arm is armed BEFORE the render so the
 *  board's mount fetch finds a real column set. */
async function bootedOnBoard(): Promise<{
  /** How many times the signal notified since boot. */
  notified: () => number;
  /** The `session-update` callback THIS render registered. */
  onSessionUpdate: (payload: SessionUpdatePayload) => void;
}> {
  // THE INSTRUMENT, and it is load-bearing for every case in this file rather than a
  // convenience for the first one: `raiseBoardWrite` bails while `listeners.size === 0`,
  // so with no subscriber the tick is 0 no matter what the seam does — which would make
  // the two NEGATIVE cases below pass for a reason that has nothing to do with the
  // frames. A subscriber is what turns "the tick is 0" into a claim.
  let notified = 0;
  subscribeBoardWrite(() => {
    notified += 1;
  });
  vi.mocked(getBoard).mockResolvedValue(board());
  render(<App />);
  await act(async () => {
    await Promise.resolve();
  });
  act(() => {
    useSessions.setState({
      sessions: [
        {
          sessionId: "s1",
          cwd: SPACE,
          capabilities: {},
          archived: false,
        },
      ],
      spaces: [
        { path: SPACE, createdAt: 1, lastOpenedAt: 1, trusted: false },
      ],
      activeSessionId: "s1",
      activeSpacePath: SPACE,
    });
  });
  fireEvent.click(screen.getByRole("button", { name: "Tasks" }));
  await drainFrame();
  expect(screen.getByTestId("tasks-board")).toBeTruthy();
  return { notified: () => notified, onSessionUpdate: sessionUpdateCallback() };
}

/** Capture the `session-update` callback the LAST render registered — the exact
 *  function the webview invokes per event. `App.test.tsx`'s idiom (`:1290`, `:1607`),
 *  and the reason it is the LAST call: this file never clears mocks, so a previous
 *  case's render pushed its own callback first. */
function sessionUpdateCallback(): (payload: SessionUpdatePayload) => void {
  const calls = vi.mocked(listenSessionUpdate).mock.calls;
  return calls[calls.length - 1][0];
}

/** THE REAL FRAME PAIR a board verb produces, exactly as the pinned crate's
 *  `normalize.rs` emits it: `tool_execution_start` carries the `title` and
 *  `status: "in_progress"` and NO output, `tool_execution_end` carries
 *  `status: "completed"`, the final `rawOutput`, and NO `title`.
 *
 *  Both frames are pushed because NO single frame carries both halves — no arm of
 *  `normalize.rs` emits a frame with a `title` AND a settling `status` (the name is
 *  at `:517-534`, the terminal status at `:549-557`). A test built on a single frame
 *  holding both would prove a path that never occurs, and the recogniser that passes
 *  it would be dead against a real Session.
 *
 *  `details: null` is KEPT, and kept null, deliberately: the recogniser is forbidden
 *  to read `rawOutput` or `details` (the write answer is a bare `TaskRow`, not the
 *  `TaskCardView` the board renders) and the assertions below never touch either
 *  field, so any richer `details` would be pure fixture-maintenance liability — it
 *  could redden this file through the card's `normalizeToolOutput` render path for a
 *  reason that has nothing to do with the trigger. */
const announceFrame = (title: string): SessionUpdatePayload => ({
  sessionId: "s1",
  update: {
    sessionUpdate: "tool_call",
    toolCallId: "c1",
    title,
    status: "in_progress",
    rawInput: { space_path: SPACE, title: "x" },
  },
});

const terminalFrame = (): SessionUpdatePayload => ({
  sessionId: "s1",
  update: {
    sessionUpdate: "tool_call_update",
    toolCallId: "c1",
    status: "completed",
    rawOutput: { content: [], details: null, isError: false },
  },
});

beforeEach(() => {
  // `useTasks` and `useSessions` are module-global singletons, so a board left behind
  // by the case that opened it survives into the next — the documented flakiness
  // source `src/test/resetStores.ts` exists to end. The store's own `reset()` is the
  // only thing that reaches its module-scope load epoch.
  resetStores();
  useTasks.getState().reset();
  // THE TICK IS MODULE-SCOPED TOO: `ticks`, `parked` and `listeners` are module
  // `let`s that `resetStores()` cannot reach (its own header states that a module
  // `let` is not store state), and THIS file raises them. Both resets are the house
  // pattern `src/store/tasksRefresh.test.ts` and `boardWriteSignal.test.ts` use.
  resetBoardWriteSignal();
  setNewSpaceDialogOpen(false);
  setAttentionFocusRequest(null);
  vi.mocked(listSessions).mockResolvedValue([]);
  vi.mocked(listSpaces).mockResolvedValue([]);
  vi.mocked(sessionRecency).mockResolvedValue([]);
  vi.mocked(getBoard).mockClear();
  vi.mocked(getBoard).mockResolvedValue([]);
});

describe("the live frame seam raises the board-write signal", () => {
  it("the frame pair a board verb emits raises ONE tick for its Space, and the announcement alone raises nothing", async () => {
    const { notified, onSessionUpdate } = await bootedOnBoard();

    // The board's MOUNT read is the only read on record before any frame arrives.
    expect(getBoard).toHaveBeenCalledTimes(1);
    expect(getBoard).toHaveBeenCalledWith(SPACE);
    expect(boardWriteTick(SPACE)).toBe(0);

    // FRAME ONE — the announcement. It names a board verb, so it PARKS; it carries no
    // settling `status`, so reading the board here would be a read taken BEFORE the
    // write committed, which is the stale-board symptom this branch exists to remove.
    act(() => {
      onSessionUpdate(announceFrame("create_task"));
    });
    await drainFrame();

    expect(boardWriteTick(SPACE)).toBe(0);
    expect(notified()).toBe(0);
    expect(getBoard).toHaveBeenCalledTimes(1);

    // FRAME TWO — the terminal frame for the SAME `toolCallId`, no `title`. This is the
    // settle of the write, and it is what raises.
    act(() => {
      onSessionUpdate(terminalFrame());
    });
    await drainFrame();

    expect(boardWriteTick(SPACE)).toBe(1);
    expect(notified()).toBe(1);
    // And the raise is PER-SPACE: the Space nobody wrote in is untouched, and no read
    // anywhere in the app was aimed at a Space other than the one the write landed in.
    expect(boardWriteTick(OTHER_SPACE)).toBe(0);
    expect(
      vi.mocked(getBoard).mock.calls.every((args) => args[0] === SPACE),
    ).toBe(true);
    // The board is still mounted and still showing its columns — a raise must not
    // blank the surface it is refreshing.
    expect(screen.getByTestId("tasks-board")).toBeTruthy();

    // Past the debounce window: nothing about the raise turns into a STORM. Whatever
    // the consumer schedules, the seam itself raised exactly once for one write.
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });
    expect(boardWriteTick(SPACE)).toBe(1);
    expect(notified()).toBe(1);
    expect(
      vi.mocked(getBoard).mock.calls.every((args) => args[0] === SPACE),
    ).toBe(true);
  });

  it("a replayed terminal frame does not raise twice for one write", async () => {
    // A duplicated `tool_execution_end` (the harness replays `acc.tool_calls` on some
    // retry paths) is one read and not two, because the fan-out is SYNCHRONOUS: the
    // `parked.delete` has already run by the time the second frame is offered, so the
    // entry is gone either way. NOT an ordering-dependent guarantee — see the RAISE arm
    // in `store/boardWriteSignal.ts`, which says what the delete-first ordering does
    // cover (a throwing listener) and pins it in `boardWriteSignal.test.ts`.
    const { onSessionUpdate } = await bootedOnBoard();

    act(() => {
      onSessionUpdate(announceFrame("create_task"));
    });
    await drainFrame();
    act(() => {
      onSessionUpdate(terminalFrame());
      onSessionUpdate(terminalFrame());
    });
    await drainFrame();

    expect(boardWriteTick(SPACE)).toBe(1);
  });

  it("the same pair for a NON-board tool raises nothing", async () => {
    // `bash` changes no row, so `BOARD_WRITE_TOOLS` must not name it and the parked
    // map must never see it. The count that matters here is the TICK's, not the read's:
    // a raise for a `bash` frame is an extra `get_board` per shell command.
    const { onSessionUpdate } = await bootedOnBoard();

    act(() => {
      onSessionUpdate(announceFrame("bash"));
    });
    await drainFrame();
    act(() => {
      onSessionUpdate(terminalFrame());
    });
    await drainFrame();
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });

    expect(boardWriteTick(SPACE)).toBe(0);
    expect(
      vi.mocked(getBoard).mock.calls.every((args) => args[0] === SPACE),
    ).toBe(true);
  });

  it("a Session with no Space row raises nothing (the total `null` park)", async () => {
    // The Space is resolved AT PARK. A frame whose `sessionId` matches no row has no
    // Space to repaint, and its terminal frame is a silent no-op rather than a read
    // aimed at `undefined`.
    const { onSessionUpdate } = await bootedOnBoard();

    act(() => {
      onSessionUpdate({ ...announceFrame("create_task"), sessionId: "no-such-session" });
    });
    await drainFrame();
    act(() => {
      onSessionUpdate({ ...terminalFrame(), sessionId: "no-such-session" });
    });
    await drainFrame();

    expect(boardWriteTick(SPACE)).toBe(0);
  });

  it("the frame pair on the live seam re-reads the MOUNTED board (the card's done-when, end to end)", async () => {
    // THE END-TO-END CASE — the half the other two files are structurally unable to
    // reach, and the card's own `done-when`: with the board open, a Session in that
    // Space calls `create_task`, and a `get_board` fires within ~350 ms of that tool
    // call's TERMINAL frame arriving, while another Session's turn is still open.
    //
    // The wave integrated both halves — the seam that raises (`App.tsx` →
    // `noteBoardWriteFrame`) and the consumer that reads (`TasksBoard` →
    // `useTaskBoardAutoRefresh` → `boardWriteTick`) — but neither file crosses the
    // middle: `App.boardWrite.test.tsx`'s other cases stop at the TICK because, when
    // they were written, nothing subscribed; `TasksBoardAutoRefresh.test.tsx` proves
    // the tick → read leg but raises the signal by CALLING `raiseBoardWrite` itself,
    // so it never pushes a real frame. Two proven halves and no seam-to-read proof is
    // exactly how "looks configured, does nothing" ships, so this case pins the whole
    // chain through the mounted board: a real frame pair on the callback `<App />`
    // handed to `listenSessionUpdate` in, one further `get_board` for the right Space
    // out. Delete `noteBoardWriteFrame(` from `App.tsx` and this goes red holding ONE
    // read — the mount `load` — which is the mutation the case exists to catch.
    //
    // THE COUNT IS ONE, and it is one for a reason, not by assumption. `raiseBoardWrite`
    // notifies EVERY listener and each mounted surface schedules its OWN debounce, so
    // the honest number is "one per mounted board surface". `<App />` in the Tasks view
    // renders exactly one: `view === "board"` mounts `<TasksBoard />`, and the only
    // other consumer of `useTaskBoardAutoRefresh` — `<WorkflowsCanvas />`, under
    // `view === "workflows"` — is a DIFFERENT arm of the same ternary and is not
    // rendered. This file's own instrument subscriber counts notifications and reads
    // nothing, so it cannot add a read. One raise, one tick, one timer, one `get_board`.
    const { notified, onSessionUpdate } = await bootedOnBoard();
    expect(getBoard).toHaveBeenCalledTimes(1);

    // TWO SESSIONS IN TURN, the second a DIFFERENT Session in the same Space, and
    // NEITHER is ever settled. Two jobs. (1) The card's `done-when` asks for the
    // repaint "while another Session's turn is still open", which is the mid-turn case
    // the settle trigger cannot serve. (2) It makes the read's cause unambiguous:
    // `useTaskBoardAutoRefresh` schedules on a FALL of the in-turn COUNT, nothing here
    // ever calls `turnCompleted`, and a RISE fires nothing by design — so the tick is
    // the ONLY thing in this case that can produce a second `get_board`. A case that
    // settled a turn alongside would pass with the seam deleted, which is the trap.
    act(() => {
      useSessions.setState({
        sessions: [
          { sessionId: "s1", cwd: SPACE, capabilities: {}, archived: false },
          { sessionId: "s2", cwd: SPACE, capabilities: {}, archived: false },
        ],
      });
    });
    act(() => {
      useSessions.getState().beginTurn("s1");
      useSessions.getState().beginTurn("s2");
    });
    await drainFrame();

    // A rise in the count is not news ("a turn START has written nothing yet"), so the
    // board still sits on its single mount read.
    expect(getBoard).toHaveBeenCalledTimes(1);
    expect(boardWriteTick(SPACE)).toBe(0);

    // FRAME ONE — the announcement, `title: "create_task"`, `status: "in_progress"`.
    // It PARKS and raises nothing, and the board must therefore still not be re-read:
    // a read taken here would be taken BEFORE the write committed.
    act(() => {
      onSessionUpdate(announceFrame("create_task"));
    });
    await drainFrame();
    expect(boardWriteTick(SPACE)).toBe(0);
    expect(getBoard).toHaveBeenCalledTimes(1);

    // FRAME TWO — the terminal frame for the SAME `toolCallId` (the SAME `c1` the
    // other cases use; the id's VALUE is irrelevant, its identity across the pair is
    // the whole mechanism). This raises, and the debounce opens.
    act(() => {
      onSessionUpdate(terminalFrame());
    });
    await drainFrame();

    // MID-WINDOW (≈50 ms after the raise, inside the 350 ms debounce): the read has
    // NOT fired yet — so the read below cannot be an accident of timing, it is the
    // timer the raise armed. And the board is still the board: the refresh is SILENT
    // (`store/tasks`'s `refresh` never writes `loading`), so the card the user was
    // looking at never leaves and no spinner replaces it.
    expect(getBoard).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId("tasks-board")).toBeTruthy();
    expect(screen.queryAllByTestId("task-card-slot")).toHaveLength(1);
    expect(screen.queryByText("Loading the task board…")).toBeNull();
    expect(useTasks.getState().loading).toBe(false);

    // PAST THE DEBOUNCE: exactly ONE further read, and it is aimed at the Space the
    // write landed in. THIS is the assertion that carries the case: with
    // `noteBoardWriteFrame` deleted from `App.tsx` the seam never raises, the hook never
    // schedules, and this fails reading ONE — the mount `load` and nothing else.
    //
    // `waitFor` and not a bare count after a fixed sleep, because a fixed sleep is a
    // timing margin in disguise: the 500 ms below sat ~550 ms of wall clock against a
    // 350 ms debounce (a 1.57x margin) and an event loop starved by an oversubscribed
    // machine — this file measured 10 s at 1x and 83 s at 8x — can read `1` and redden
    // a case whose logic is fine. `waitFor` polls until the read lands, so the margin is
    // the timeout and not a constant. THE CLAIM IS NOT WEAKENED: it still asserts the
    // EXACT count (2, i.e. the mount `load` plus ONE refresh), and the "exactly one, no
    // storm" half stays a DIRECT assertion after a further 1200 ms below, where the
    // window is already 3.4x the debounce.
    await act(async () => {
      await sleep(500);
    });
    await waitFor(() => expect(getBoard).toHaveBeenCalledTimes(2), { timeout: 10000 });
    expect(vi.mocked(getBoard).mock.calls[1]?.[0]).toBe(SPACE);
    // And the cause of that read is the tick, not a turn settling: nothing in this
    // case ever calls `turnCompleted`, so the in-turn COUNT only ever ROSE (0 → 2) and
    // the settle trigger is provably inert here.
    expect(boardWriteTick(SPACE)).toBe(1);
    expect(notified()).toBe(1);

    // AND NO STORM: the debounce is one timer per burst, and one parked id raises once
    // — the entry is off `parked` by the time any further frame for the pair arrives,
    // and since the fan-out is synchronous that is not order-dependent — so nothing
    // else arrives for the rest of the open turns. The count for THIS Space is the
    // whole story — no other Space is read.
    await act(async () => {
      await sleep(LONGER_THAN_DEBOUNCE_MS);
    });
    expect(
      vi.mocked(getBoard).mock.calls.filter(([spacePath]) => spacePath === SPACE),
    ).toHaveLength(2);
    expect(getBoard).toHaveBeenCalledTimes(2);
    expect(boardWriteTick(SPACE)).toBe(1);
    expect(screen.getByTestId("tasks-board")).toBeTruthy();
    expect(useTasks.getState().loading).toBe(false);
    // THE PER-CASE CEILING (the third `it` argument, 40_000, the shape
    // `SessionConfigSelect.test.ts` and `SettingsPage.test.tsx` already use and the
    // `vite.config.ts` `testTimeout` comment names as its precedent). The shared
    // default is 20_000, and this case's PATHOLOGICAL path costs up to ~12.7 s of
    // deliberately real wall clock — the 500 ms pre-roll, the `waitFor`'s full 10 s
    // when the debounced read is slow to land, and the 1200 ms no-storm window above.
    // This file's own recorded measurement is 10 s at 1x contention and 83 s at 8x, so
    // on an oversubscribed CI box that path can cross 20 s and redden with a TIMEOUT —
    // the exact symptom this case's `waitFor` was introduced to end, arriving as a
    // false red instead of a flake. The headroom is for the SLEEPING, not the logic:
    // every assertion in this case is an exact count and none of them relaxes.
  }, 40_000);

  it("`App.tsx` raises the signal from its own source (the pin a refactor cannot lose)", () => {
    // THE PIN AGAINST THE SILENT NO-OP. A board repaint that quietly does nothing is
    // the exact failure this line of work exists to remove, and the shape of that
    // failure is a callback that stops calling the raiser during a refactor while
    // every other test stays green. Mirrors
    // `store/boardReadyMarks.test.ts`'s `tasks.ts writes the slot through the ACTION
    // and never pokes the map`: a comment-stripped SOURCE scan, because a symbol that
    // appears only in prose is not a call.
    const src = stripJsComments(readFileSync("src/App.tsx", "utf8"));
    expect(src).toContain("noteBoardWriteFrame(");
  });
});
