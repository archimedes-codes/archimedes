import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";

import TasksBoard from "./TasksBoard";
import { useTasks } from "../store/tasks";
import { useSessions } from "../store/sessions";
import { useRemoteTasks } from "../store/remoteTasks";
import { resetStores } from "../test/resetStores";
import { clearSkillCatalogCache } from "../hooks/useSkillCatalog";
import {
  getBoard,
  reorderTasks,
  type StageDto,
  type StageWithTasks,
  type TaskCardView,
  type TaskRow,
} from "../lib/tauri";

/**
 * THE INK OF THE BOARD's TWO NOTE BANDS — `boost-note` (a success with a caveat) and
 * the `boostError` line (a failure).
 *
 * ## Why a new file
 *
 * `TasksBoard.test.tsx` is 998 code lines against a 1,000-line test gate that is a
 * RATCHET (`scripts/file-size-baseline-test.txt`, and the ledger may not be
 * regenerated to accommodate a feature), so a case costing more than two lines has
 * to live next door. The sanction is the PRECEDENT and not an ADR:
 * `TasksBoardReady.test.tsx` established exactly this shape for this same production
 * file and names the same ratchet. ADR 0113 is NOT cited here because it does not
 * decide this case — it governs Rust `mod tests;` plus `tests/` trees, and its own
 * words are "Where production is **one** file, the test children are named by subject
 * and there is nothing to mirror file-for-file". `TasksBoard.tsx` is one file, so
 * there is nothing to mirror; this file is named by its subject.
 *
 * ## What only THIS file can pin
 *
 * Nothing else in the repo reads a class off either band. `docs/css-theme-tokens.md`
 * records that no colour instrument grades a component's class for MEANING — every
 * gate in the repo grades contrast — so before this file the amber of `boost-note`
 * was invisible to CI in BOTH directions: leaving it amber and changing it both
 * passed. That is the gap this file closes, and it is why the ink assertion is the
 * load-bearing line here rather than decoration around the `role` assertion.
 *
 * The second thing only a mounted board can pin is ONE `role="alert"` per surface.
 * `IpcErrorLine.tsx` warns that a second one in a tree makes `getByRole("alert")`
 * throw on multiple matches, and the store CAN hold a `boostError` and an `error` at
 * once (`reorderWithinStage` and ~15 other `set({ error })` sites write `error`
 * without touching the boost maps), so the component gate that keeps them from both
 * speaking is a behaviour and not a write-ordering hope. It is pinned in both
 * halves: a lone `boostError` yields one alert, and a `boostError` PLUS a real
 * `error` still yields exactly one — the `error` one.
 *
 * ## What is deliberately NOT queried by role
 *
 * `role="status"` is queried through the testid and never through
 * `getByRole("status")`: the `boost-note` div and the `Spinner` both carry that
 * role, so a singular role query is ambiguous on this surface (the same trap
 * `TasksBoard.tsx` documents at its loading arm).
 */

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    getBoard: vi.fn(),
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
    loadHistory: vi
      .fn()
      .mockResolvedValue({ rows: [], hasMore: false, todos: null }),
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

/** The raw Rust sentence for the FAILED arm (`SessionError`'s Display, verbatim —
 *  ADR 0063 puts sentence ownership in Rust). Deliberately NOT the benign note's
 *  words, so a test cannot pass by rendering the wrong arm. */
const RUST_FAILURE =
  "i/o error: the session's WorkerManager is not attached";
const BENIGN_NOTE = "no live session to compact";

const stage = (slug: string, over: Partial<StageDto> = {}): StageDto => ({
  spacePath: SPACE,
  slug,
  label: slug[0]!.toUpperCase() + slug.slice(1),
  sortOrder: 0,
  onEnter: "none",
  onEnterSkill: null,
  nextSlugs: null,
  auto: false,
  promptPrefix: null,
  ...over,
});

const task = (id: string, number: number, stageSlug: string): TaskRow => ({
  id,
  spacePath: SPACE,
  number,
  title: `Card ${number}`,
  body: null,
  specPath: null,
  stageSlug,
  sortOrder: number - 1,
  createdAt: 1,
  updatedAt: 1,
  archived: false,
  tags: "",
});

const card = (id: string, number: number, stageSlug: string): TaskCardView => ({
  task: task(id, number, stageSlug),
  sessions: [],
  costUsd: null,
  artifactKeys: [],
  ready: false,
  readySessions: [],
});

/** Put a board on screen, BOTH halves load-bearing (the slice so the first render
 *  has rows, the `getBoard` answer because the board's mount effect re-reads and
 *  would otherwise replace the slice with `[]` — see the identical helper in
 *  `TasksBoardReady.test.tsx`). */
const seedBoard = (...cards: TaskCardView[]): StageWithTasks[] => {
  const board: StageWithTasks[] = [
    { stage: stage("doing", { sortOrder: 0 }), tasks: cards },
  ];
  useTasks.setState({ boardsBySpace: { [SPACE]: board } });
  vi.mocked(getBoard).mockResolvedValue(board);
  return board;
};

/** The repo's token-split idiom (`TaskCard.test.tsx`'s `classTokens`): asserts on
 *  TOKENS and not on `className` substrings, so `text-warning-200` could not satisfy
 *  a `toContain("text-warning")` and a token cannot be hidden by class order. */
const tokens = (el: Element): string[] => (el.className ?? "").split(/\s+/);

/** The `boost-note` band's text element — the `<span>` the ink lives on. */
const noteSpan = (): Element =>
  screen.getByTestId("boost-note").querySelector("span")!;

beforeEach(() => {
  resetStores();
  useTasks.getState().reset();
  clearSkillCatalogCache();
  useSessions.setState({ activeSpacePath: SPACE });
  vi.mocked(getBoard).mockReset();
  vi.mocked(getBoard).mockResolvedValue([]);
  vi.mocked(reorderTasks).mockReset();
  vi.mocked(reorderTasks).mockResolvedValue(undefined);
});

describe("the board renders its two note bands in the ink each one means", () => {
  it("boost-note is a SUCCESS with a caveat: text-foreground, and not text-warning", async () => {
    // THE PIN THIS FILE EXISTS FOR. The note says the card MOVED and only the
    // boost's caveat failed to apply, so it is not an attention state and amber was
    // a false alarm painted on a success. `docs/css-theme-tokens.md` records that no
    // gate in the repo reads a class for meaning, so before this line both the amber
    // and the neutral ink passed CI.
    seedBoard(card("t1", 1, "doing"));
    useTasks.setState({ boostNotes: { [SPACE]: BENIGN_NOTE } });
    render(<TasksBoard />);
    await waitFor(() => expect(screen.getByTestId("boost-note")).toBeTruthy());

    const cls = tokens(noteSpan());
    expect(cls).toContain("text-foreground");
    expect(cls).not.toContain("text-warning");
    expect(noteSpan().textContent).toBe(BENIGN_NOTE);
  });

  it("boost-note keeps role=status, and it is queried by testid because Spinner also carries that role", async () => {
    // The role is NOT part of the change and must not be: `IpcErrorLine`'s header
    // reserves `alert` for what the user must react to, and a successful drag is not
    // one. Queried through the testid on purpose — a singular `getByRole("status")`
    // is ambiguous on this surface, where the band and the `Spinner` both carry it.
    seedBoard(card("t1", 1, "doing"));
    useTasks.setState({ boostNotes: { [SPACE]: BENIGN_NOTE } });
    render(<TasksBoard />);
    const band = await screen.findByTestId("boost-note");

    expect(band.getAttribute("role")).toBe("status");
    expect(within(band).getByText(BENIGN_NOTE)).toBeTruthy();
  });

  it("keeps a single alert when boost and remote dispatch failures coexist", async () => {
    seedBoard(card("t1", 1, "doing"));
    useTasks.setState({ boostErrors: { [SPACE]: RUST_FAILURE } });
    useRemoteTasks.setState({
      error: Object.assign(new Error("remote failed"), {
        kind: "remote_dispatch_error",
        deviceId: "device-b",
        deviceName: "PC B",
        taskId: "t1",
        spacePath: SPACE,
      }),
    });
    render(<TasksBoard />);

    const alerts = await screen.findAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]!.textContent).toBe(RUST_FAILURE);
  });

  it("a boostError renders as role=alert in text-destructive with the raw Rust sentence", async () => {
    // THE OTHER ARM. `Boost::Failed` is a transport failure: the card moved AND the
    // compaction was never requested. That is a failure, so it keeps alarm ink and a
    // live region, and it carries Rust's sentence untouched.
    seedBoard(card("t1", 1, "doing"));
    useTasks.setState({ boostErrors: { [SPACE]: RUST_FAILURE } });
    render(<TasksBoard />);

    const alerts = await screen.findAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]!.textContent).toBe(RUST_FAILURE);
    const cls = tokens(alerts[0]!);
    expect(cls).toContain("text-destructive");
    expect(cls).not.toContain("text-warning");
    // The failure is NOT the note: no `boost-note` band paints for this arm.
    expect(screen.queryByTestId("boost-note")).toBeNull();
  });

  it("a boostError alone is the board's ONLY role=alert", async () => {
    // Half one of one-alert-per-surface. `IpcErrorLine`'s header warns that a second
    // alert in one tree makes `getByRole("alert")` throw on multiple matches; this
    // counts them instead of trusting the guard.
    seedBoard(card("t1", 1, "doing"));
    useTasks.setState({ boostErrors: { [SPACE]: RUST_FAILURE } });
    render(<TasksBoard />);
    await screen.findByRole("alert");

    expect(screen.queryAllByRole("alert")).toHaveLength(1);
  });

  it("a boostError AND a store error still render EXACTLY ONE alert, the error's", async () => {
    // THE STRONGER HALF, and the reason the component gates rather than hoping. The
    // store CAN hold both at once: `reorderWithinStage`'s rejection writes `error`
    // and touches NO boost map (as do ~15 other `set({ error })` sites), so after a
    // failed boost followed by a refused drag both slots are populated. Two
    // `IpcErrorLine`s would be two `role="alert"` nodes, and the screen reader would
    // read two failures where the person needs the one about the action they just
    // took. The store's `error` wins because it describes THAT action.
    seedBoard(card("t1", 1, "doing"), card("t2", 2, "doing"));
    useTasks.setState({ boostErrors: { [SPACE]: RUST_FAILURE } });
    render(<TasksBoard />);
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toBe(RUST_FAILURE),
    );

    // THE REAL REFUSED REORDER, driven through the action rather than faked with a
    // `setState` of `error`: this is the site that writes `error` without touching
    // `boostErrors`, which is what makes the two coexist.
    vi.mocked(reorderTasks).mockRejectedValueOnce(
      new Error("reorder was refused by the workflow"),
    );
    useTasks.getState().reorderWithinStage(SPACE, "doing", ["t2", "t1"]);
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toBe(
        "reorder was refused by the workflow",
      ),
    );

    // BOTH slots are populated — the precondition, asserted and not assumed.
    expect(useTasks.getState().error).not.toBeNull();
    expect(useTasks.getState().boostErrors[SPACE]).toBe(RUST_FAILURE);
    // …and exactly ONE alert on the board, carrying the reorder's sentence.
    expect(screen.queryAllByRole("alert")).toHaveLength(1);
    expect(screen.getByRole("alert").textContent).toBe(
      "reorder was refused by the workflow",
    );
  });

  it("a boostError ALONE can be dismissed — the failure band carries its own Dismiss", async () => {
    // THE ARM WITH NO BAND. Rust answers `Boost::Failed` with `boostError` set and
    // `boostNote` null, so the `boost-note` div — which owns the board's only Dismiss
    // button — never mounts for this failure. Without a control on the failure line
    // itself the message is UNDISMISSABLE: `dismissBoostNote` exists in the store and
    // clears both maps, but nothing on screen could reach it, so the person had to
    // make a SECOND card move (which clears it as a side effect) or reopen the board.
    // A failure the user cannot put away is a failure that outlives its own news.
    seedBoard(card("t1", 1, "doing"));
    useTasks.setState({ boostErrors: { [SPACE]: RUST_FAILURE } });
    render(<TasksBoard />);
    await screen.findByRole("alert");
    // The precondition that makes this arm different from the note's: no band, so
    // the Dismiss cannot be inherited from one.
    expect(screen.queryByTestId("boost-note")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));

    // Gone from the DOM and gone from the store — a control that only hid the line
    // while leaving `boostErrors` populated would repaint it on the next render.
    expect(screen.queryByRole("alert")).toBeNull();
    expect(useTasks.getState().boostErrors[SPACE]).toBeUndefined();
  });

  it("each arm carries EXACTLY ONE Dismiss — the two bands are mutually exclusive", async () => {
    // The button is found by NAME in every dismiss test, and `getByRole` throws on
    // multiple matches, so a second Dismiss somewhere on the board breaks tests that
    // never touched this file. Rust guarantees the collision cannot happen from the
    // data side — `commands/tasks.rs` maps one `Boost` to exactly one of
    // `boostNote` / `boostError` — but the board renders from TWO store maps that are
    // written by different calls, so the count is pinned here per arm rather than
    // inherited from a Rust invariant the frontend cannot see.
    seedBoard(card("t1", 1, "doing"));
    useTasks.setState({ boostNotes: { [SPACE]: BENIGN_NOTE } });
    const { unmount } = render(<TasksBoard />);
    await screen.findByTestId("boost-note");
    expect(screen.getAllByRole("button", { name: "Dismiss" })).toHaveLength(1);
    unmount();

    // BOTH maps are reset explicitly: `setState` merges, so a second half that only
    // wrote `boostErrors` would still be holding the first half's note and would read
    // as two bands — a count of 1 that proved nothing about the failure arm.
    useTasks.getState().reset();
    seedBoard(card("t1", 1, "doing"));
    useTasks.setState({ boostErrors: { [SPACE]: RUST_FAILURE } });
    render(<TasksBoard />);
    await screen.findByRole("alert");
    expect(useTasks.getState().boostNotes[SPACE]).toBeUndefined();
    expect(screen.getAllByRole("button", { name: "Dismiss" })).toHaveLength(1);
  });

  it("the store's own error line has NO Dismiss — it is superseded, not dismissed", async () => {
    // THE CONTROL THAT IS DELIBERATELY ABSENT. `error` is the store's single IPC
    // failure slot and it is not the boost's to put away: `dismissBoostNote` deletes
    // the two boost maps and nothing else, so a Dismiss button on `error`'s line
    // would either lie (clearing a failure that is still true) or need a second verb
    // nobody asked for. `error` is cleared by the next action instead — `moveTask`
    // sets `error: null` as it paints the new drop. The board's mount `load()` also
    // clears it (`volume === "load"` writes `error: null`), which is why this case
    // drives the failure through the action rather than seeding it with `setState`.
    seedBoard(card("t1", 1, "doing"), card("t2", 2, "doing"));
    render(<TasksBoard />);
    vi.mocked(reorderTasks).mockRejectedValueOnce(
      new Error("reorder was refused by the workflow"),
    );
    useTasks.getState().reorderWithinStage(SPACE, "doing", ["t2", "t1"]);
    await waitFor(() =>
      expect(screen.getByRole("alert").textContent).toBe(
        "reorder was refused by the workflow",
      ),
    );

    expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
    expect(useTasks.getState().error).toBe("reorder was refused by the workflow");
  });
});
