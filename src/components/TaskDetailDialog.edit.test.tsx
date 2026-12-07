import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";

import TaskDetailDialog from "./TaskDetailDialog";
import { resetTaskLaunchInFlight } from "../store/taskLaunch";
import { useTasks } from "../store/tasks";
import { resetStores } from "../test/resetStores";
import { clearSkillCatalogCache } from "../hooks/useSkillCatalog";
import { clearMentionCatalogsCache } from "../hooks/useMentionCatalogs";
import {
  editTask,
  listAgentDefinitionsForSpace,
  listCompletionEntries,
  listSkills,
  listSpaceListing,
  loadHistory,
  moveTask,
  setTaskTags,
  type StageWithTasks,
  type TaskRow,
} from "../lib/tauri";

/**
 * The dialog's EDIT behaviour, end to end through the REAL store actions.
 *
 * This file mocks the barrel the documented way: it spreads `vi.importActual` and replaces
 * only the wrappers the dialog drives. The `useTasks` store is NOT mocked. `editTask` and
 * `moveTask` write the board slice and the boost note, and the harness re-derives the
 * dialog's `task` prop from that slice, the way `TasksBoard`'s `detailCard` does. So a visible
 * change in these tests is the store's doing and not a stub's.
 */
const SPACE = "/w/alpha";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    getBoard: vi.fn(),
    moveTask: vi.fn(),
    editTask: vi.fn(),
    setTaskTags: vi.fn(),
    getArtifact: vi.fn(),
    externalOpen: vi.fn(),
    reorderTasks: vi.fn(),
    loadHistory: vi.fn(),
    listSkills: vi.fn(),
    listAgentDefinitionsForSpace: vi.fn(),
    listSpaceListing: vi.fn(),
    listCompletionEntries: vi.fn(),
    startTaskSession: vi.fn(),
    sendPrompt: vi.fn(),
    linkSession: vi.fn(),
    getTask: vi.fn(),
    createTask: vi.fn(),
    mailLinksForTask: vi.fn().mockResolvedValue([]),
  };
});

const TASK_ID = "tsk_1";

function taskRow(overrides: Partial<TaskRow> = {}): TaskRow {
  return {
    id: TASK_ID,
    spacePath: SPACE,
    number: 3,
    title: "Wire up the modal",
    body: "A card should open a modal.",
    specPath: "/w/alpha/docs/spec.md",
    stageSlug: "backlog",
    sortOrder: 0,
    createdAt: 1_700_000_000_000,
    updatedAt: 1_700_000_600_000,
    archived: false,
    tags: "",
    ...overrides,
  };
}

function column(slug: string, label = slug, tasks: TaskRow[] = []): StageWithTasks {
  return {
    stage: {
      spacePath: SPACE,
      slug,
      label,
      sortOrder: 0,
      onEnter: "none",
      onEnterSkill: null,
      nextSlugs: null,
      auto: false,
      promptPrefix: null,
    },
    tasks: tasks.map((task) => ({
      task,
      sessions: [],
      costUsd: null,
      artifactKeys: [],
      // The board computes `ready` (an OR over the linked Sessions' column); a
      // fixture with no links has no claim, so `false` is the honest value.
      ready: false,
      readySessions: [],
    })),
  };
}

function seedBoard(task: TaskRow, extraColumns: StageWithTasks[] = []) {
  const columns = [
    column("backlog", "Backlog", [task]),
    ...extraColumns,
  ];
  useTasks.setState({ boardsBySpace: { [SPACE]: columns } });
}

/**
 * The store-backed harness. It re-derives the dialog's props from the board slice on every
 * render, the same way `TasksBoard` re-derives `detailCard`, so an `editTask` or `moveTask`
 * that rewrites the slice reaches the dialog.
 */
function Harness({
  artifactKeys = [],
  spacePath = SPACE,
  onClose,
}: {
  artifactKeys?: string[];
  spacePath?: string | null;
  onClose: () => void;
}) {
  const card = useTasks((s) =>
    (s.boardsBySpace[SPACE] ?? [])
      .flatMap((c) => c.tasks)
      .find((t) => t.task.id === TASK_ID),
  );
  if (card === undefined) return null;
  return (
    <TaskDetailDialog
      task={card.task}
      sessions={card.sessions}
      costUsd={card.costUsd}
      artifactKeys={artifactKeys}
      spacePath={spacePath}
      ready={false}
      onClose={onClose}
      onOpenSession={vi.fn()}
      onLaunched={vi.fn()}
    />
  );
}

function renderHarness(args: { artifactKeys?: string[]; spacePath?: string | null } = {}) {
  const onClose = vi.fn();
  render(<Harness {...args} onClose={onClose} />);
  return { onClose };
}

function dialog(): HTMLElement {
  return screen.getByRole("dialog");
}

/** The resting title button, by its visible title hint. */
function titleButton(): HTMLElement {
  return screen.getByTitle("Click to edit title");
}

/** The Properties column's tags row. */
function tagsRow(): HTMLElement {
  return dialog().querySelector('[data-property="tags"]') as HTMLElement;
}

/** The tags row's resting value button — the click-to-edit control. */
function tagsValue(): HTMLElement {
  return tagsRow().querySelector('[data-testid="tags-value"]') as HTMLElement;
}

beforeEach(() => {
  resetStores();
  useTasks.getState().reset();
  resetTaskLaunchInFlight();
  clearSkillCatalogCache();
  clearMentionCatalogsCache();
  vi.clearAllMocks();
  vi.mocked(listSkills).mockResolvedValue([]);
  vi.mocked(listAgentDefinitionsForSpace).mockResolvedValue([]);
  vi.mocked(listSpaceListing).mockResolvedValue({ entries: [], truncated: false });
  vi.mocked(listCompletionEntries).mockResolvedValue({ entries: [], truncated: false });
  vi.mocked(loadHistory).mockResolvedValue({ rows: [], hasMore: false, todos: null });
  vi.mocked(moveTask).mockResolvedValue({ onEnter: "none", boostNote: null, boostError: null, archived: false });

  vi.mocked(editTask).mockImplementation(async (id, title, body, specPath) =>
    taskRow({
      id,
      title: title ?? "Wire up the modal",
      body: body === undefined ? "A card should open a modal." : body,
      specPath: specPath === undefined ? "/w/alpha/docs/spec.md" : specPath,
    }),
  );
  // The tags command, answering the row `Db::set_task_tags` re-reads: the raw string
  // echoed back VERBATIM (the wire shape is comma-joined and the split-and-trim is
  // storage's, so a mock that tidied it would hide a caller-side trim) with a fresh
  // `updatedAt`.
  vi.mocked(setTaskTags).mockImplementation(async (id, tags) =>
    taskRow({ id, tags, updatedAt: 1_700_001_200_000 }),
  );
  seedBoard(taskRow());
});

describe("TaskDetailDialog — inline editing", () => {
  it("title: click, type, Enter calls editTask positionally and updates the heading", async () => {
    renderHarness();
    fireEvent.click(titleButton());
    const input = within(dialog()).getByRole("textbox") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "New title" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(editTask).toHaveBeenCalledWith(TASK_ID, "New title", undefined, undefined),
    );
    expect(vi.mocked(editTask).mock.calls[0]).toHaveLength(4);
    await waitFor(() =>
      expect(within(dialog()).getByTitle("Click to edit title").textContent).toBe(
        "New title",
      ),
    );
  });

  it("an unchanged title does not call editTask", () => {
    renderHarness();
    fireEvent.click(titleButton());
    fireEvent.keyDown(within(dialog()).getByRole("textbox"), { key: "Enter" });
    expect(editTask).not.toHaveBeenCalled();
  });

  it("a whitespace-only title does not clear the title and does not call editTask", () => {
    renderHarness();
    fireEvent.click(titleButton());
    const input = within(dialog()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "   " } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(editTask).not.toHaveBeenCalled();
    expect(titleButton().textContent).toBe("Wire up the modal");
  });

  it("Escape in the title input cancels WITHOUT calling onClose; a following Escape closes", async () => {
    const { onClose } = renderHarness();
    fireEvent.click(titleButton());
    const input = within(dialog()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "Discarded" } });
    fireEvent.keyDown(input, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
    expect(editTask).not.toHaveBeenCalled();
    // The editor is gone and the modal is still open: a second Escape, with no editor, closes.
    expect(within(dialog()).queryByRole("textbox")).toBeNull();
    fireEvent.keyDown(dialog(), { key: "Escape" });
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("a rejected editTask keeps the title input open and shows a role=alert", async () => {
    vi.mocked(editTask).mockRejectedValue(new Error("empty_title"));
    renderHarness();
    fireEvent.click(titleButton());
    const input = within(dialog()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "Doomed" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(within(dialog()).getByRole("alert").textContent).toContain("empty_title"),
    );
    expect(within(dialog()).getByDisplayValue("Doomed")).toBeTruthy();
  });

  it("description: clicking the placeholder opens the editor and blur keeps it open", () => {
    seedBoard(taskRow({ body: null }));
    renderHarness();
    fireEvent.click(within(dialog()).getByTestId("task-body-empty"));
    const area = within(dialog()).getByRole("textbox");
    fireEvent.blur(area);
    expect(within(dialog()).getByRole("textbox")).toBeTruthy();
    expect(editTask).not.toHaveBeenCalled();
  });

  it("description: Save calls editTask with the body, and the body updates on the card", async () => {
    renderHarness();
    fireEvent.click(within(dialog()).getByRole("button", { name: "Edit" }));
    const area = within(dialog()).getByRole("textbox");
    fireEvent.change(area, { target: { value: "Rewritten body" } });
    fireEvent.click(within(dialog()).getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(editTask).toHaveBeenCalledWith(TASK_ID, undefined, "Rewritten body", undefined),
    );
    await waitFor(() =>
      expect(within(dialog()).getByTestId("task-body").textContent).toContain(
        "Rewritten body",
      ),
    );
  });

  it("description: emptying the text saves a null body (a clear)", async () => {
    renderHarness();
    fireEvent.click(within(dialog()).getByRole("button", { name: "Edit" }));
    fireEvent.change(within(dialog()).getByRole("textbox"), { target: { value: "" } });
    fireEvent.click(within(dialog()).getByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(editTask).toHaveBeenCalledWith(TASK_ID, undefined, null, undefined),
    );
  });

  it("description: Escape cancels without calling onClose or editTask", () => {
    const { onClose } = renderHarness();
    fireEvent.click(within(dialog()).getByRole("button", { name: "Edit" }));
    const area = within(dialog()).getByRole("textbox");
    fireEvent.change(area, { target: { value: "Scrapped" } });
    fireEvent.keyDown(area, { key: "Escape" });
    expect(editTask).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(within(dialog()).queryByRole("textbox")).toBeNull();
  });

  it("description: Ctrl+Enter saves", async () => {
    renderHarness();
    fireEvent.click(within(dialog()).getByRole("button", { name: "Edit" }));
    const area = within(dialog()).getByRole("textbox");
    fireEvent.change(area, { target: { value: "By key" } });
    fireEvent.keyDown(area, { key: "Enter", ctrlKey: true });
    await waitFor(() =>
      expect(editTask).toHaveBeenCalledWith(TASK_ID, undefined, "By key", undefined),
    );
  });

  it("the description draft SURVIVES a tab switch: type, go to an artifact tab, return to Overview", async () => {
    renderHarness({ artifactKeys: ["design"] });
    fireEvent.click(within(dialog()).getByRole("button", { name: "Edit" }));
    fireEvent.change(within(dialog()).getByRole("textbox"), {
      target: { value: "Half-written draft" },
    });
    fireEvent.click(
      within(dialog()).getByTestId("detail-tabs").querySelector('[data-tab-key="design"]')!,
    );
    fireEvent.click(
      within(dialog()).getByTestId("detail-tabs").querySelector('[data-tab-key="overview"]')!,
    );
    expect(
      (within(dialog()).getByRole("textbox") as HTMLTextAreaElement).value,
    ).toBe("Half-written draft");
  });

  it("on an artifact tab with a pending draft, Escape CLOSES: the draft is not mounted there", () => {
    // `bodyEditorMounted` is false on an artifact tab, so an unsaved draft held in memory
    // must not block Escape from closing the modal.
    const { onClose } = renderHarness({ artifactKeys: ["design"] });
    fireEvent.click(within(dialog()).getByRole("button", { name: "Edit" }));
    fireEvent.change(within(dialog()).getByRole("textbox"), {
      target: { value: "Held in memory" },
    });
    fireEvent.click(
      within(dialog()).getByTestId("detail-tabs").querySelector('[data-tab-key="design"]')!,
    );
    fireEvent.keyDown(dialog(), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("Escape with a blurred Description draft cancels it, then a second Escape closes", async () => {
    // THE MANDATORY CASE. The Description editor has no `onBlur`, so a click elsewhere leaves
    // its draft open with the textarea unfocused, and the Escape keydown never reaches the
    // textarea. The dialog's own `onEscapeKeyDown` must cancel it directly. A textarea-only
    // handler cannot satisfy this, which is why the guard lives on the dialog.
    const { onClose } = renderHarness();
    fireEvent.click(within(dialog()).getByRole("button", { name: "Edit" }));
    const area = within(dialog()).getByRole("textbox");
    fireEvent.change(area, { target: { value: "Blurred draft" } });
    // Focus leaves the textarea. The draft is deliberately NOT cancelled by blur.
    fireEvent.blur(area);
    expect(within(dialog()).getByRole("textbox")).toBeTruthy();

    // The first Escape reaches the dialog, not the textarea.
    fireEvent.keyDown(dialog(), { key: "Escape" });
    expect(within(dialog()).queryByRole("textbox")).toBeNull();
    // The resting Description is back: the original body, and no save happened.
    expect(within(dialog()).getByTestId("task-body").textContent).toContain(
      "A card should open a modal.",
    );
    expect(editTask).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();

    // A second Escape, with no editor open, closes the modal exactly once.
    fireEvent.keyDown(dialog(), { key: "Escape" });
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("spec path: clicking the value, typing and Enter calls editTask with the path", async () => {
    renderHarness();
    fireEvent.click(within(dialog()).getByTestId("spec-path-value"));
    const input = within(dialog()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "/w/alpha/new.md" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(editTask).toHaveBeenCalledWith(TASK_ID, undefined, undefined, "/w/alpha/new.md"),
    );
  });

  it("spec path: clearing the field saves null", async () => {
    renderHarness();
    fireEvent.click(within(dialog()).getByTestId("spec-path-value"));
    const input = within(dialog()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(editTask).toHaveBeenCalledWith(TASK_ID, undefined, undefined, null),
    );
  });

  it("spec path: Escape cancels without calling onClose", () => {
    const { onClose } = renderHarness();
    fireEvent.click(within(dialog()).getByTestId("spec-path-value"));
    const input = within(dialog()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "/discarded.md" } });
    fireEvent.keyDown(input, { key: "Escape" });
    expect(editTask).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(within(tagsRow()).queryByRole("textbox")).toBeNull();
  });
});

describe("TaskDetailDialog — tags", () => {
  it("clicking the tags value opens an input seeded with the comma-joined tags", () => {
    seedBoard(taskRow({ tags: "auth,bug" }));
    renderHarness();
    fireEvent.click(tagsValue());
    const input = within(tagsRow()).getByRole("textbox") as HTMLInputElement;
    expect(input.value).toBe("auth,bug");
  });

  it("shows a placeholder when the card has no tags", () => {
    renderHarness();
    expect(tagsValue().textContent).toContain("Add tags…");
  });

  it("Enter calls setTaskTags with the string EXACTLY as typed — no trim, storage owns that", async () => {
    // `" a , b "` reaches the command verbatim. The split-and-trim lives in
    // `Db::set_task_tags` and in NO caller: the Tauri command and the `tag_task`
    // host verb are two doors to one cell, and a per-caller trim is how they drift
    // into writing `"a, b"` where the other writes `"a,b"` for the same intent.
    renderHarness();
    fireEvent.click(tagsValue());
    const input = within(tagsRow()).getByRole("textbox");
    fireEvent.change(input, { target: { value: " a , b " } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(setTaskTags).toHaveBeenCalledWith(TASK_ID, " a , b "));
    expect(editTask).not.toHaveBeenCalled();
  });

  it("the card shows the new tags WITHOUT a reload — asserted on the store slice", async () => {
    // THE `withCardText` TRAP. `withCardText` paints only a fixed list of fields, so a
    // tag omitted from it compiles clean and silently never repaints: the IPC would
    // still have been called and the card would still read the old set. So this
    // asserts on the slice `TasksBoard` re-derives the dialog's `task` prop from.
    renderHarness();
    expect(
      useTasks.getState().boardsBySpace[SPACE]!.flatMap((c) => c.tasks)[0]!.task.tags,
    ).toBe("");
    fireEvent.click(tagsValue());
    const input = within(tagsRow()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "auth,bug" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(
        useTasks.getState().boardsBySpace[SPACE]!.flatMap((c) => c.tasks)[0]!.task.tags,
      ).toBe("auth,bug"),
    );
    // …and the dialog reads the same slice, so the resting control shows them too.
    await waitFor(() => expect(tagsValue().textContent).toBe("auth,bug"));
  });

  it("clearing the field calls setTaskTags with an empty string", async () => {
    seedBoard(taskRow({ tags: "auth" }));
    renderHarness();
    fireEvent.click(tagsValue());
    const input = within(tagsRow()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(setTaskTags).toHaveBeenCalledWith(TASK_ID, ""));
    await waitFor(() =>
      expect(
        useTasks.getState().boardsBySpace[SPACE]!.flatMap((c) => c.tasks)[0]!.task.tags,
      ).toBe(""),
    );
  });

  it("an unchanged set closes the editor without calling setTaskTags", async () => {
    seedBoard(taskRow({ tags: "auth,bug" }));
    renderHarness();
    fireEvent.click(tagsValue());
    const input = within(tagsRow()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "auth,bug" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(setTaskTags).not.toHaveBeenCalled());
    await waitFor(() => expect(within(tagsRow()).queryByRole("textbox")).toBeNull());
  });

  it("a malformed tag is refused CLIENT-SIDE: no command, the editor stays open, an alert says why", async () => {
    // THE SHIPPED GRAMMAR, the tighter of the two the plan's prose describes:
    // `[a-z0-9]([a-z0-9-]*[a-z0-9])?`, so `a--b`, `auth-` and `-auth` are out. The
    // client check exists for the fast refusal ONLY — `Db::set_task_tags` is the
    // authority, and a client check LOOSER than that one is worse than none.
    // ONE render for the whole table: re-rendering inside the loop leaves the earlier
    // dialogs mounted, and `getByRole("textbox")` would then be ambiguous — or, worse,
    // find the STALE editor and pass for the wrong reason.
    renderHarness();
    const bad: [string, string][] = [
      ["a capitalised tag", "Auth"],
      ["an underscore", "a_b"],
      ["a leading hash", "#auth"],
      ["a doubled hyphen", "a--b"],
      ["a trailing hyphen", "auth-"],
      ["a leading hyphen", "-auth"],
      ["an empty tag between two commas", "auth,,bug"],
      ["a 41-character tag", "a".repeat(41)],
    ];
    for (const [name, typed] of bad) {
      // Open, type, commit, and the row is still open with the draft — so the next
      // case types into the SAME editor rather than reopening one.
      fireEvent.click(tagsValue());
      const input = within(tagsRow()).getByRole("textbox") as HTMLInputElement;
      fireEvent.change(input, { target: { value: typed } });
      fireEvent.keyDown(input, { key: "Enter" });
      expect(setTaskTags, name).not.toHaveBeenCalled();
      expect(input.value, name).toBe(typed);
      expect(tagsRow().textContent, name).toContain("lowercase a-z");
      // Escape back to the resting state for the next row in the table.
      fireEvent.keyDown(input, { key: "Escape" });
    }
  });

  it("a well-formed multi-segment tag IS accepted: `a-1`, `a1-b`, `x`", async () => {
    renderHarness();
    fireEvent.click(tagsValue());
    const input = within(tagsRow()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "a-1,a1-b,x" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(setTaskTags).toHaveBeenCalledWith(TASK_ID, "a-1,a1-b,x"));
  });

  it("a REJECTED save keeps the editor open with the draft and shows its error", async () => {
    vi.mocked(setTaskTags).mockRejectedValue({
      kind: "not_found",
      message: 'tag "Auth" is not a tag — lowercase a-z, digits and hyphens, 1-40 characters',
    });
    renderHarness();
    fireEvent.click(tagsValue());
    const input = within(tagsRow()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "auth" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(tagsRow().textContent).toContain("is not a tag"),
    );
    expect(within(tagsRow()).getByRole("textbox")).toBeTruthy();
  });

  it("Escape cancels the tags editor without calling setTaskTags or onClose", () => {
    const { onClose } = renderHarness();
    fireEvent.click(tagsValue());
    const input = within(tagsRow()).getByRole("textbox");
    fireEvent.change(input, { target: { value: "discarded" } });
    fireEvent.keyDown(input, { key: "Escape" });
    expect(setTaskTags).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(within(tagsRow()).queryByRole("textbox")).toBeNull();
  });

  it("an open tags editor BLOCKS the modal's Escape: the first closes it, the second closes the modal", () => {
    // The dialog's `onEscapeKeyDown` cannot see the row's own `editing` state, so the
    // row reports it upward the way `SpecPathRow` reports its own — and a click-to-edit
    // input is the same trap the header's has: a second Escape must reach the modal.
    const { onClose } = renderHarness();
    fireEvent.click(tagsValue());
    expect(within(tagsRow()).getByRole("textbox")).toBeTruthy();
    fireEvent.keyDown(dialog(), { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
    expect(within(tagsRow()).queryByRole("textbox")).toBeNull();
    fireEvent.keyDown(dialog(), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe("TaskDetailDialog — Stage switching", () => {
  it("picking another Stage calls moveTask with the Space, the id and the slug, and the control re-derives", async () => {
    seedBoard(taskRow(), [column("doing", "In Progress")]);
    renderHarness();
    fireEvent.click(within(dialog()).getByRole("combobox", { name: "Stage" }));
    fireEvent.click(await screen.findByRole("option", { name: "In Progress" }));
    await waitFor(() => expect(moveTask).toHaveBeenCalledWith(SPACE, TASK_ID, "doing"));
    await waitFor(() =>
      expect(
        within(dialog()).getByRole("combobox", { name: "Stage" }).textContent,
      ).toContain("In Progress"),
    );
  });

  it("a refused move reverts the Stage to the original label and shows a role=alert sentence", async () => {
    // The store reverts the optimistic slice and writes `error`; `moveTask` then answers the
    // card's REAL column, which is not the one asked for. The dialog shows the store's sentence.
    seedBoard(taskRow(), [column("doing", "In Progress")]);
    vi.mocked(moveTask).mockRejectedValue(new Error("Strict workflow refused this move."));
    renderHarness();
    fireEvent.click(within(dialog()).getByRole("combobox", { name: "Stage" }));
    fireEvent.click(await screen.findByRole("option", { name: "In Progress" }));
    await waitFor(() =>
      expect(within(dialog()).getByRole("alert").textContent).toContain(
        "Strict workflow refused this move.",
      ),
    );
    expect(
      within(dialog()).getByRole("combobox", { name: "Stage" }).textContent,
    ).toContain("Backlog");
  });

  it("a boostNote renders as a role=status line in the Properties column", async () => {
    seedBoard(taskRow(), [column("doing", "In Progress")]);
    vi.mocked(moveTask).mockResolvedValue({
      onEnter: "compact",
      boostNote: "No live session", boostError: null,
      archived: false,
    });
    renderHarness();
    fireEvent.click(within(dialog()).getByRole("combobox", { name: "Stage" }));
    fireEvent.click(await screen.findByRole("option", { name: "In Progress" }));
    await waitFor(() =>
      expect(within(dialog()).getByTestId("move-note").textContent).toBe("No live session"),
    );
    expect(within(dialog()).getByTestId("move-note").getAttribute("role")).toBe("status");
  });

  it("with no Space the Stage control is disabled", () => {
    renderHarness({ spacePath: null });
    const combobox = within(dialog()).getByRole("combobox", { name: "Stage" });
    expect((combobox as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("TaskDetailDialog — the artifact tabs are a WAI-ARIA tablist", () => {
  // REGRESSION (Greptile P2, "Tabs lack keyboard navigation"). `role="tab"` was declared
  // with click-only behaviour: arrow keys did nothing, every tab was a separate Tab stop,
  // and the panel had no link to its selected tab. These cases pin the full pattern.

  /** The tab for one key (or Overview), by its `data-tab-key`. */
  const tab = (key: string): HTMLElement =>
    within(dialog()).getByTestId("detail-tabs").querySelector(
      `[data-tab-key="${key}"]`,
    ) as HTMLElement;

  /** Every tab in document order. */
  const allTabs = (): HTMLElement[] =>
    within(dialog()).getAllByRole("tab") as HTMLElement[];

  it("each tab's id is unique, and its aria-controls names the one shared panel", () => {
    renderHarness({ artifactKeys: ["plan", "research"] });
    const panel = within(dialog()).getByRole("tabpanel");
    for (const t of allTabs()) {
      expect(t.id).toBeTruthy();
      expect(t.getAttribute("aria-controls")).toBe(panel.id);
    }
    const ids = allTabs().map((t) => t.id);
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("an artifact keyed 'overview' does NOT collide with the Overview tab's id", () => {
    // `overview` is a legal artifact key (`[a-z0-9][a-z0-9-]*`, ≤40 chars), so a tab id
    // built from the raw key would duplicate the Overview tab's. Ids must stay distinct.
    renderHarness({ artifactKeys: ["overview"] });
    const ids = allTabs().map((t) => t.id);
    expect(new Set(ids).size).toBe(ids.length);
    expect(allTabs()).toHaveLength(2);
  });

  it("only the active tab is in the Tab order; the rest are tabIndex -1", () => {
    renderHarness({ artifactKeys: ["plan", "research"] });
    expect(tab("overview").getAttribute("tabindex")).toBe("0");
    expect(tab("plan").getAttribute("tabindex")).toBe("-1");
    expect(tab("research").getAttribute("tabindex")).toBe("-1");
  });

  it("ArrowRight moves selection AND DOM focus to the next tab, and wraps at the end", () => {
    renderHarness({ artifactKeys: ["plan", "research"] });
    tab("overview").focus();
    fireEvent.keyDown(tab("overview"), { key: "ArrowRight" });
    expect(tab("plan").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(tab("plan"));
    fireEvent.keyDown(tab("plan"), { key: "ArrowRight" });
    fireEvent.keyDown(tab("research"), { key: "ArrowRight" });
    expect(tab("overview").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(tab("overview"));
  });

  it("ArrowLeft moves to the previous tab and wraps from the first to the last", () => {
    renderHarness({ artifactKeys: ["plan", "research"] });
    tab("overview").focus();
    fireEvent.keyDown(tab("overview"), { key: "ArrowLeft" });
    expect(tab("research").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(tab("research"));
  });

  it("Home selects the first tab and End selects the last", () => {
    renderHarness({ artifactKeys: ["plan", "research"] });
    tab("overview").focus();
    fireEvent.keyDown(tab("overview"), { key: "End" });
    expect(tab("research").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(tab("research"));
    fireEvent.keyDown(tab("research"), { key: "Home" });
    expect(tab("overview").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(tab("overview"));
  });

  it("an arrow key calls preventDefault so the page does not scroll under the tablist", () => {
    renderHarness({ artifactKeys: ["plan"] });
    tab("overview").focus();
    const ev = new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true });
    tab("overview").dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
  });

  it("the tabpanel is labelled by the ACTIVE tab and follows the selection", () => {
    renderHarness({ artifactKeys: ["plan", "research"] });
    const panel = within(dialog()).getByRole("tabpanel");
    expect(panel.getAttribute("aria-labelledby")).toBe(tab("overview").id);
    tab("overview").focus();
    fireEvent.keyDown(tab("overview"), { key: "ArrowRight" });
    expect(panel.getAttribute("aria-labelledby")).toBe(tab("plan").id);
  });

  it("the tab strip wraps or scrolls inside its column, never past the window", () => {
    // REGRESSION (Greptile P1, "Artifact tabs leave the window"). A single unbroken row of
    // 40-char keys ran off the right edge. The strip must wrap onto more rows within its
    // column. jsdom has no layout, so this pins the class contract that makes it true.
    renderHarness({ artifactKeys: ["a".repeat(40), "b".repeat(40)] });
    const strip = within(dialog()).getByTestId("detail-tabs");
    expect(strip.className).toContain("flex-wrap");
    expect(strip.className).toContain("min-w-0");
  });

  it("a long artifact key truncates inside its tab and keeps the full name in title", () => {
    const longKey = "a".repeat(40);
    renderHarness({ artifactKeys: [longKey] });
    const t = tab(longKey);
    expect(t.getAttribute("title")).toBe(longKey);
    expect(t.className).toContain("max-w-");
  });
});
