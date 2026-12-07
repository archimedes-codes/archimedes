import { afterEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";

import { TaskDetailProperties, type TaskDetailPropertiesProps } from "./TaskDetailProperties";
import { absoluteTimeFromInstant, relativeTimeFromInstant } from "../../lib/sessionTime";
import { COPY_RESET_MS } from "../../hooks/useCopyButton";
import type { SessionStatus } from "../../hooks/useSessionStatus";
import type { MailSpaceLink, StageWithTasks, TaskRow } from "../../lib/tauri";

/**
 * `TaskDetailProperties` is props-only. It imports the pure `moneyOf` and `cardMarkOf`
 * helpers but reads no store and calls no IPC, so there is no `vi.mock("../../lib/tauri")`.
 * The Stage `Select` is the real `ui/select`; jsdom's pointer and scroll stubs live in
 * `src/test/setup.tsx`.
 */

const SPACE = "/w/alpha";
const CREATED = 1_700_000_000_000;
const UPDATED = 1_700_000_600_000;

function taskRow(overrides: Partial<TaskRow> = {}): TaskRow {
  return {
    id: "tsk_abc123",
    spacePath: SPACE,
    number: 3,
    title: "Wire up the modal",
    body: null,
    specPath: "/w/alpha/docs/spec.md",
    stageSlug: "backlog",
    sortOrder: 0,
    createdAt: CREATED,
    updatedAt: UPDATED,
    archived: false,
    tags: "",
    ...overrides,
  };
}

function column(slug: string, label = slug): StageWithTasks {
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
    tasks: [],
  };
}

const COLUMNS = [column("backlog", "Backlog"), column("doing", "In Progress")];

/** Every override the cases below use. `Partial<…>` would let a caller omit `tagsError`
 *  and hand the component `undefined`, which its required `string | null` refuses —
 *  the build caught it, and a default here is the honest fix (an absent override means
 *  "no error", which is what `null` already says). */
type Overrides = Partial<Omit<TaskDetailPropertiesProps, "tagsError">> & {
  tagsError?: string | null;
};

function renderProperties(overrides: Overrides = {}) {
  const props: TaskDetailPropertiesProps = {
    task: taskRow(),
    columns: COLUMNS,
    stageDisabled: false,
    status: null,
    ready: false,
    sessionCount: 0,
    costUsd: null,
    onMoveStage: vi.fn(async () => {}),
    onSaveSpecPath: vi.fn(async () => {}),
    onEditingChange: vi.fn(),
    onSaveTags: vi.fn(async () => {}),
    onTagsEditingChange: vi.fn(),
    onTagsCancel: vi.fn(),
    onTagsRejected: vi.fn(),
    moveError: null,
    moveNote: null,
    specError: null,
    tagsError: null,
    ...overrides,
  };
  const view = render(
    <div>
      <TaskDetailProperties {...props} />
    </div>,
  );
  return { props, ...view };
}

/** The Properties root. */
function aside(): HTMLElement {
  return screen.getByTestId("task-properties");
}

/** The row for one property, by its `data-property` key. */
function row(key: string): HTMLElement | null {
  return aside().querySelector(`[data-property="${key}"]`);
}

/** The Stage trigger. */
function stageTrigger(): HTMLElement {
  return screen.getByRole("combobox", { name: "Stage" });
}

afterEach(() => {
  vi.useRealTimers();
});

describe("TaskDetailProperties — Stage", () => {
  it("shows the column LABEL in the trigger, not the slug", () => {
    renderProperties({ task: taskRow({ stageSlug: "doing" }) });
    expect(stageTrigger().textContent).toContain("In Progress");
    expect(stageTrigger().textContent).not.toContain("doing");
  });

  it("shows the SLUG in the trigger when no column matches it", () => {
    renderProperties({ task: taskRow({ stageSlug: "archived-later" }) });
    expect(stageTrigger().textContent).toContain("archived-later");
  });

  it("shows the slug when the columns are undefined, and does not throw", () => {
    renderProperties({ columns: undefined, task: taskRow({ stageSlug: "backlog" }) });
    expect(stageTrigger().textContent).toContain("backlog");
  });

  it("choosing another column calls onMoveStage with its slug", async () => {
    const { props } = renderProperties();
    fireEvent.click(stageTrigger());
    const option = await screen.findByRole("option", { name: "In Progress" });
    fireEvent.click(option);
    await waitFor(() => expect(props.onMoveStage).toHaveBeenCalledWith("doing"));
    expect(props.onMoveStage).toHaveBeenCalledTimes(1);
  });

  it("choosing the CURRENT column does not call onMoveStage", async () => {
    const { props } = renderProperties();
    fireEvent.click(stageTrigger());
    const option = await screen.findByRole("option", { name: "Backlog" });
    fireEvent.click(option);
    // A tick lets any (wrong) async call land before we assert its absence.
    await new Promise((r) => setTimeout(r, 0));
    expect(props.onMoveStage).not.toHaveBeenCalled();
  });

  it("stageDisabled disables the trigger", () => {
    renderProperties({ stageDisabled: true });
    expect((stageTrigger() as HTMLButtonElement).disabled).toBe(true);
  });

  it("a moveError renders as an alert under the Stage control", () => {
    renderProperties({ moveError: "Strict workflow refused the move." });
    expect(screen.getByRole("alert").textContent).toBe(
      "Strict workflow refused the move.",
    );
  });

  it("a moveNote renders as a role=status line with its testid", () => {
    renderProperties({ moveNote: "No live session to compact." });
    const note = screen.getByTestId("move-note");
    expect(note.getAttribute("role")).toBe("status");
    expect(note.textContent).toBe("No live session to compact.");
    // THE INK. A `boostNote` is a SUCCESS with a caveat — the card moved — so it is
    // not an attention state and wears neutral ink. No gate in the repo reads a
    // class for meaning (`docs/css-theme-tokens.md`), so this line is the only thing
    // that can tell amber from foreground here.
    const noteTokens = (note.getAttribute("class") ?? "").split(/\s+/);
    expect(noteTokens).toContain("text-foreground");
    expect(noteTokens).not.toContain("text-warning");
    // THE BELL GUARD LIVES NEXT DOOR, and it is the test that fires if the token
    // above is widened into it: `a ready claim with no live status shows the
    // BellRing glyph in text-warning, and not text-success` asserts `text-warning`
    // on `property-ready-glyph`, and that glyph is a genuine attention state — a
    // person is needed NOW. Both inks live in this one production file, which is why
    // the two cases are deliberately in the same file: delete the bell's token and
    // that case reddens, widen the note's and this one does.
  });
});

describe("TaskDetailProperties — Status (one mark, chosen by cardMarkOf)", () => {
  it("is omitted entirely when there is no mark", () => {
    renderProperties({ status: null, ready: false });
    expect(row("status")).toBeNull();
  });

  it("a waiting session shows the status mark and 'Waiting for you'", () => {
    renderProperties({ status: "waiting", ready: false });
    const r = row("status")!;
    expect(r.textContent).toContain("Waiting for you");
    expect(r.querySelector('[data-testid="property-status-mark"]')).not.toBeNull();
    expect(r.querySelector('[data-testid="property-ready-glyph"]')).toBeNull();
  });

  it("a running session shows the status mark and 'Running'", () => {
    renderProperties({ status: "running", ready: false });
    const r = row("status")!;
    expect(r.textContent).toContain("Running");
    expect(r.querySelector('[data-testid="property-status-mark"]')).not.toBeNull();
    expect(r.querySelector('[data-testid="property-ready-glyph"]')).toBeNull();
  });

  it("a ready claim with no live status shows the BellRing glyph in text-warning, and not text-success", () => {
    renderProperties({ status: null, ready: true });
    const r = row("status")!;
    expect(r.textContent).toContain("Ready");
    const glyph = r.querySelector('[data-testid="property-ready-glyph"]');
    expect(glyph).not.toBeNull();
    const cls = glyph!.getAttribute("class") ?? "";
    expect(cls).toContain("text-warning");
    expect(cls).not.toContain("text-success");
    expect(r.querySelector('[data-testid="property-status-mark"]')).toBeNull();
  });

  it("PRECEDENCE: running + ready shows ONLY Running", () => {
    renderProperties({ status: "running", ready: true });
    const r = row("status")!;
    expect(r.textContent).toContain("Running");
    expect(r.textContent).not.toContain("Ready");
    expect(r.querySelector('[data-testid="property-status-mark"]')).not.toBeNull();
    expect(r.querySelector('[data-testid="property-ready-glyph"]')).toBeNull();
  });

  it("PRECEDENCE: waiting + ready shows ONLY Waiting for you", () => {
    renderProperties({ status: "waiting", ready: true });
    const r = row("status")!;
    expect(r.textContent).toContain("Waiting for you");
    expect(r.textContent).not.toContain("Ready");
    expect(r.querySelector('[data-testid="property-ready-glyph"]')).toBeNull();
  });

  it.each<SessionStatus>(["live", "stored"])(
    "a %s session with ready=false omits the Status row",
    (status) => {
      renderProperties({ status, ready: false });
      expect(row("status")).toBeNull();
    },
  );
});

describe("TaskDetailProperties — Activity", () => {
  it("prints the singular session count and the cost", () => {
    renderProperties({ sessionCount: 1, costUsd: 0.5 });
    expect(row("activity")!.textContent).toContain("1 session");
    expect(row("activity")!.textContent).toContain("$0.50");
  });

  it("prints the plural session count", () => {
    renderProperties({ sessionCount: 2, costUsd: null });
    expect(row("activity")!.textContent).toContain("2 sessions");
  });

  it("prints '0 sessions · $0.00' for a real zero cost", () => {
    renderProperties({ sessionCount: 0, costUsd: 0 });
    expect(row("activity")!.textContent).toContain("0 sessions");
    expect(row("activity")!.textContent).toContain("$0.00");
  });

  it("a null cost prints no dollar figure", () => {
    renderProperties({ sessionCount: 1, costUsd: null });
    expect(row("activity")!.textContent).not.toContain("$");
  });
});

describe("TaskDetailProperties — spec path", () => {
  it("shows the placeholder when the spec path is null", () => {
    renderProperties({ task: taskRow({ specPath: null }) });
    expect(screen.getByTestId("spec-path-value").textContent).toContain(
      "Add spec path…",
    );
  });

  it("shows the path when set", () => {
    renderProperties({ task: taskRow({ specPath: "/a/spec.md" }) });
    expect(screen.getByTestId("spec-path-value").textContent).toBe("/a/spec.md");
  });

  it("clicking the value opens an input holding the path and reports editing", () => {
    const { props } = renderProperties({ task: taskRow({ specPath: "/a/spec.md" }) });
    fireEvent.click(screen.getByTestId("spec-path-value"));
    const input = screen.getByRole("textbox") as HTMLInputElement;
    expect(input.value).toBe("/a/spec.md");
    expect(props.onEditingChange).toHaveBeenLastCalledWith(true);
  });

  it("Enter saves the trimmed path and closes the editor", async () => {
    const { props } = renderProperties({ task: taskRow({ specPath: "/old.md" }) });
    fireEvent.click(screen.getByTestId("spec-path-value"));
    const input = screen.getByRole("textbox");
    fireEvent.change(input, { target: { value: "  /a/b  " } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(props.onSaveSpecPath).toHaveBeenCalledWith("/a/b"));
    await waitFor(() => expect(props.onEditingChange).toHaveBeenLastCalledWith(false));
  });

  it("clearing the input saves null", async () => {
    const { props } = renderProperties({ task: taskRow({ specPath: "/old.md" }) });
    fireEvent.click(screen.getByTestId("spec-path-value"));
    const input = screen.getByRole("textbox");
    fireEvent.change(input, { target: { value: "   " } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(props.onSaveSpecPath).toHaveBeenCalledWith(null));
  });

  it("an unchanged path closes without calling onSaveSpecPath", () => {
    const { props } = renderProperties({ task: taskRow({ specPath: "/same.md" }) });
    fireEvent.click(screen.getByTestId("spec-path-value"));
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    expect(props.onSaveSpecPath).not.toHaveBeenCalled();
    expect(props.onEditingChange).toHaveBeenLastCalledWith(false);
  });

  it("Escape cancels without saving", () => {
    const { props } = renderProperties({ task: taskRow({ specPath: "/a.md" }) });
    fireEvent.click(screen.getByTestId("spec-path-value"));
    const input = screen.getByRole("textbox");
    fireEvent.change(input, { target: { value: "/discarded.md" } });
    fireEvent.keyDown(input, { key: "Escape" });
    fireEvent.blur(input);
    expect(props.onSaveSpecPath).not.toHaveBeenCalled();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(props.onEditingChange).toHaveBeenLastCalledWith(false);
  });

  it("a rejected save keeps the editor open with the draft", async () => {
    const onSaveSpecPath = vi.fn(async () => {
      throw new Error("bad path");
    });
    renderProperties({
      task: taskRow({ specPath: "/a.md" }),
      onSaveSpecPath,
    });
    fireEvent.click(screen.getByTestId("spec-path-value"));
    const input = screen.getByRole("textbox");
    fireEvent.change(input, { target: { value: "/bad.md" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(onSaveSpecPath).toHaveBeenCalledWith("/bad.md"));
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.getByDisplayValue("/bad.md")).toBeTruthy();
  });

  it("specError renders as an alert", () => {
    renderProperties({ specError: "Could not save the path." });
    expect(screen.getByRole("alert").textContent).toBe("Could not save the path.");
  });

  // REGRESSION (Greptile P2, "Pending saves discard newer typing"), the SpecPathRow half.
  // The same race as the header: the spec input stayed editable while the save was in
  // flight. It must be disabled while pending and re-enable with the draft on rejection.
  it("disables the spec input while the save is pending, so newer typing cannot be discarded", async () => {
    let settle: () => void = () => {};
    const onSaveSpecPath = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          settle = resolve;
        }),
    );
    renderProperties({ task: taskRow({ specPath: "/old.md" }), onSaveSpecPath });
    fireEvent.click(screen.getByTestId("spec-path-value"));
    const input = screen.getByRole("textbox") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "/new.md" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(onSaveSpecPath).toHaveBeenCalledWith("/new.md"));
    expect((screen.getByRole("textbox") as HTMLInputElement).disabled).toBe(true);
    settle();
  });

  it("re-enables the spec input with the draft intact when the pending save rejects", async () => {
    let reject: (err: Error) => void = () => {};
    const onSaveSpecPath = vi.fn(
      () =>
        new Promise<void>((_resolve, rej) => {
          reject = rej;
        }),
    );
    renderProperties({ task: taskRow({ specPath: "/old.md" }), onSaveSpecPath });
    fireEvent.click(screen.getByTestId("spec-path-value"));
    const input = screen.getByRole("textbox") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "/bad.md" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(onSaveSpecPath).toHaveBeenCalledWith("/bad.md"));
    expect((screen.getByRole("textbox") as HTMLInputElement).disabled).toBe(true);
    reject(new Error("bad path"));
    await waitFor(() =>
      expect((screen.getByRole("textbox") as HTMLInputElement).disabled).toBe(false),
    );
    expect(screen.getByDisplayValue("/bad.md")).toBeTruthy();
  });

  // REGRESSION (Greptile P2, "Failed saves lose keyboard focus"), the SpecPathRow half.
  // A rejected save must hand focus back to the still-open input, so Escape still cancels.
  //
  // jsdom does not drop focus when a focused input is disabled, but a browser does. The drop
  // is simulated by blurring the input inside `onSaveSpecPath`, which runs during commit
  // BEFORE the disabling render. The restore runs in a passive effect after the re-enable,
  // so the assertion waits for focus rather than reading it synchronously.
  it("a rejected spec save returns keyboard focus to the input, so Escape still cancels", async () => {
    let reject: (err: Error) => void = () => {};
    let inputRef: HTMLInputElement | null = null;
    const onSaveSpecPath = vi.fn(
      () =>
        new Promise<void>((_resolve, rej) => {
          reject = rej;
          inputRef?.blur();
        }),
    );
    renderProperties({ task: taskRow({ specPath: "/old.md" }), onSaveSpecPath });
    fireEvent.click(screen.getByTestId("spec-path-value"));
    const input = screen.getByRole("textbox") as HTMLInputElement;
    inputRef = input;
    fireEvent.change(input, { target: { value: "/bad.md" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(onSaveSpecPath).toHaveBeenCalledWith("/bad.md"));
    await waitFor(() => expect(input.disabled).toBe(true));
    expect(document.activeElement).not.toBe(input);
    await act(async () => {
      reject(new Error("bad path"));
    });
    await waitFor(() => expect(document.activeElement).toBe(input));
    expect(input.disabled).toBe(false);
  });

  // REGRESSION (Greptile P2, "Failed saves interrupt another edit"), the SpecPathRow half.
  // A rejected save must not pull focus away from a control the user moved to while the save
  // was pending. The user tabs into another field; the rejection must leave focus there.
  it("a rejected spec save does NOT steal focus from another control the user moved to", async () => {
    let reject: (err: Error) => void = () => {};
    let inputRef: HTMLInputElement | null = null;
    const onSaveSpecPath = vi.fn(
      () =>
        new Promise<void>((_resolve, rej) => {
          reject = rej;
          inputRef?.blur();
        }),
    );
    renderProperties({ task: taskRow({ specPath: "/old.md" }), onSaveSpecPath });
    fireEvent.click(screen.getByTestId("spec-path-value"));
    const input = screen.getByRole("textbox") as HTMLInputElement;
    inputRef = input;
    fireEvent.change(input, { target: { value: "/bad.md" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(onSaveSpecPath).toHaveBeenCalledWith("/bad.md"));
    await waitFor(() => expect(input.disabled).toBe(true));
    // Another control the user moved to while the save is pending. Rendered as a plain button
    // so the test does not depend on the Stage select's own focus handling.
    const other = document.createElement("button");
    document.body.appendChild(other);
    act(() => {
      other.focus();
    });
    expect(document.activeElement).toBe(other);
    await act(async () => {
      reject(new Error("bad path"));
    });
    // The rejection's `act` has flushed the re-enable AND its passive restore effect, so the
    // guard has already run by here. No timer is needed: the focus is read deterministically.
    expect(input.disabled).toBe(false);
    expect(document.activeElement).toBe(other);
    other.remove();
  });
});

describe("TaskDetailProperties — Updated, Created and the id", () => {
  it("Updated and Created print relative times with absolute tooltips", () => {
    renderProperties();
    const updated = row("updated")!.querySelector("span[title]")!;
    expect(updated.textContent).toBe(relativeTimeFromInstant(UPDATED));
    expect(updated.getAttribute("title")).toBe(absoluteTimeFromInstant(UPDATED));
    const created = row("created")!.querySelector("span[title]")!;
    expect(created.textContent).toBe(relativeTimeFromInstant(CREATED));
    expect(created.getAttribute("title")).toBe(absoluteTimeFromInstant(CREATED));
  });

  it("the id row shows the task id with the id as its tooltip", () => {
    renderProperties({ task: taskRow({ id: "tsk_abc123" }) });
    const id = screen.getByTestId("task-id-value");
    expect(id.textContent).toBe("tsk_abc123");
    expect(id.getAttribute("title")).toBe("tsk_abc123");
  });

  it("the Copy control writes the id to the clipboard and flips to Copied, then resets", async () => {
    vi.useFakeTimers();
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    try {
      renderProperties({ task: taskRow({ id: "tsk_copy" }) });
      const copy = screen.getByTitle("Copy task ID");
      await act(async () => {
        fireEvent.click(copy);
      });
      expect(writeText).toHaveBeenCalledWith("tsk_copy");
      expect(copy.textContent).toContain("Copied");
      await act(async () => {
        vi.advanceTimersByTime(COPY_RESET_MS + 1);
      });
      expect(copy.textContent).not.toContain("Copied");
      expect(copy.textContent).toContain("Copy task ID");
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("TaskDetailProperties — Linked mail", () => {
  const LINK_1: MailSpaceLink = {
    id: "lnk_1",
    accountId: "acc_1",
    threadId: "thr_99",
    spacePath: SPACE,
    taskId: "tsk_abc123",
    state: "confirmed",
    source: "manual",
    reason: "Created from email: Parser crash",
    confidence: 1,
    updatedAtMs: CREATED,
  };

  it("omits the Linked mail row when linkedMail is absent or empty", () => {
    renderProperties();
    expect(row("linked-mail")).toBeNull();
  });

  it("renders clickable Linked mail chips and invokes onOpenMailThread with accountId and threadId", () => {
    const onOpenMailThread = vi.fn();
    renderProperties({
      linkedMail: [LINK_1],
      onOpenMailThread,
    });

    const mailRow = row("linked-mail");
    expect(mailRow).not.toBeNull();
    expect(mailRow!.textContent).toContain("Linked mail");

    const chip = screen.getByTestId("linked-mail-chip");
    fireEvent.click(chip);
    expect(onOpenMailThread).toHaveBeenCalledWith("acc_1", "thr_99");
  });

  it("keeps Linked mail chips VISIBLE but inert when Mail is switched off, and says why", () => {
    // The three things that matter, in this order: the row is NOT hidden (a link
    // the person created must not vanish because a mode was hidden — that reads
    // as data loss), the chip cannot be activated, and the reason is in the
    // accessible name so a hover or a screen reader gets an explanation rather
    // than a dead control.
    const onOpenMailThread = vi.fn();
    renderProperties({
      linkedMail: [LINK_1],
      mailOpenable: false,
      onOpenMailThread,
    });

    expect(row("linked-mail")).not.toBeNull();
    const chip = screen.getByTestId("linked-mail-chip");
    // `getAttribute`, not `toHaveAttribute` — this repo's vitest setup carries no jest-dom.
    expect(chip.getAttribute("disabled")).not.toBeNull();
    expect(chip.getAttribute("title")).toContain("Mail is switched off");
    // `cursor-pointer` is gone: the affordance must not promise what it will not do.
    expect(chip.className).not.toContain("cursor-pointer");

    fireEvent.click(chip);
    expect(onOpenMailThread).not.toHaveBeenCalled();
  });

  it("leaves chips enabled when mailOpenable is simply not passed (the default)", () => {
    // The default is `true`, so every existing caller is unchanged — a missing
    // prop must not disable the control.
    renderProperties({ linkedMail: [LINK_1], onOpenMailThread: vi.fn() });
    expect(
      screen.getByTestId("linked-mail-chip").getAttribute("disabled"),
    ).toBeNull();
  });
});

describe("TaskDetailProperties — layout", () => {
  it("the root has no scroller and carries the md-width and md-border column tokens", () => {
    renderProperties();
    const root = aside();
    expect(root.className).not.toContain("overflow-");
    expect(root.className).toContain("md:w-64");
    expect(root.className).toContain("md:border-l");
    expect(root.className).toContain("min-w-0");
    expect(root.className).toContain("break-words");
  });
});

describe("TaskDetailProperties — tags", () => {
  /** The tags row's resting value button. */
  const tagsValue = (): HTMLElement =>
    row("tags")!.querySelector('[data-testid="tags-value"]') as HTMLElement;

  it("shows the tags comma-joined, and a placeholder for an empty set", () => {
    const first = renderProperties({ task: taskRow({ tags: "auth,bug" }) });
    // The STORED spelling, verbatim: a re-joined render would let the control silently
    // disagree with the cell it names (a host-written `"a, b"` would print `a, b` here
    // and `a,b` there).
    expect(tagsValue().textContent).toBe("auth,bug");
    // A SECOND render, unmounted first: two live `<aside>`s would make `getByTestId`
    // below ambiguous, and the store fixture this mirrors holds exactly one card.
    first.unmount();
    renderProperties({ task: taskRow({ tags: "" }) });
    expect(tagsValue().textContent).toContain("Add tags…");
  });

  it("clicking the value opens an input seeded with the joined tags and reports editing", () => {
    const { props } = renderProperties({ task: taskRow({ tags: "auth,bug" }) });
    fireEvent.click(tagsValue());
    const input = row("tags")!.querySelector("input") as HTMLInputElement;
    expect(input.value).toBe("auth,bug");
    expect(props.onTagsEditingChange).toHaveBeenLastCalledWith(true);
  });

  it("Enter saves the string as typed and closes the editor", async () => {
    const { props } = renderProperties({ task: taskRow({ tags: "auth" }) });
    fireEvent.click(tagsValue());
    const input = row("tags")!.querySelector("input") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "bug" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(props.onSaveTags).toHaveBeenCalledWith("bug"));
    await waitFor(() =>
      expect(props.onTagsEditingChange).toHaveBeenLastCalledWith(false),
    );
  });

  it("emptying the field saves an empty string — a CLEAR, and `\"\"` is not null", async () => {
    // Unlike the spec path there is no `null` on this wire: a tag set is replaced as
    // a unit and `""` says "this is the set now, and it is empty".
    const { props } = renderProperties({ task: taskRow({ tags: "auth" }) });
    fireEvent.click(tagsValue());
    const input = row("tags")!.querySelector("input") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(props.onSaveTags).toHaveBeenCalledWith(""));
  });

  it("an unchanged set closes without calling onSaveTags", async () => {
    const { props } = renderProperties({ task: taskRow({ tags: "auth,bug" }) });
    fireEvent.click(tagsValue());
    const input = row("tags")!.querySelector("input") as HTMLInputElement;
    // SPACED and REORDERED, so the equality test must be over the SET and not over
    // the text: a rewrite that changes nothing must not write, and a write would stamp
    // `updated_at` on a card nobody changed.
    fireEvent.change(input, { target: { value: " auth , bug " } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(props.onSaveTags).not.toHaveBeenCalled());
    await waitFor(() => expect(row("tags")!.querySelector("input")).toBeNull());
  });

  it("Escape cancels without saving", () => {
    const { props } = renderProperties({ task: taskRow({ tags: "auth" }) });
    fireEvent.click(tagsValue());
    const input = row("tags")!.querySelector("input") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "discarded" } });
    fireEvent.keyDown(input, { key: "Escape" });
    fireEvent.blur(input);
    expect(props.onSaveTags).not.toHaveBeenCalled();
    expect(row("tags")!.querySelector("input")).toBeNull();
    expect(props.onTagsEditingChange).toHaveBeenLastCalledWith(false);
  });

  it("a REJECTED save keeps the editor open with the draft", async () => {
    // The rejection is storage's, so the draft is a string the client grammar ACCEPTS
    // and the command still refuses — `"x".repeat(40)` is legal on both sides and the
    // verb can still answer `MissingTask`. The client check is a fast refusal on a
    // typo, not the authority, which is exactly why this case needs one.
    const onSaveTags = vi.fn(async () => {
      throw new Error("no task with id tsk_abc123");
    });
    renderProperties({ task: taskRow({ tags: "" }), onSaveTags });
    fireEvent.click(tagsValue());
    const input = row("tags")!.querySelector("input") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "auth" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(onSaveTags).toHaveBeenCalledWith("auth"));
    await new Promise((r) => setTimeout(r, 0));
    expect(row("tags")!.querySelector("input")!.value).toBe("auth");
  });

  it("tagsError renders as an alert", () => {
    renderProperties({ tagsError: "tag \"Auth\" is not a tag" });
    expect(row("tags")!.textContent).toContain("tag \"Auth\" is not a tag");
  });

  // THE CLIENT CHECK, which is a FAST REFUSAL and nothing more: the authority is
  // `Db::set_task_tags`. The table below is the SHIPPED grammar
  // `[a-z0-9]([a-z0-9-]*[a-z0-9])?` with a 40-byte cap, so it is TIGHTER than the
  // plan's prose — `a--b`, `auth-`, `-auth` and `a_b` are all refused there too,
  // and a client check LOOSER than the server's would be the worse failure.
  it.each([
    ["a capitalised tag", "Auth"],
    ["an underscore", "a_b"],
    ["a leading hash", "#auth"],
    ["a doubled hyphen", "a--b"],
    ["a trailing hyphen", "auth-"],
    ["a leading hyphen", "-auth"],
    ["an empty segment between commas", "auth,,bug"],
    ["a 41-character tag", "a".repeat(41)],
  ])("refuses %s without calling onSaveTags at all", async (_name, typed) => {
    const { props } = renderProperties({ task: taskRow({ tags: "" }) });
    fireEvent.click(tagsValue());
    const input = row("tags")!.querySelector("input") as HTMLInputElement;
    fireEvent.change(input, { target: { value: typed } });
    fireEvent.keyDown(input, { key: "Enter" });
    // NO CALL AT ALL — not even a rejected one: "the client refused it before the
    // wire" is only provable if the save prop was never reached.
    expect(props.onSaveTags).not.toHaveBeenCalled();
    expect(props.onTagsRejected).toHaveBeenCalledWith(expect.stringContaining("tag"));
    // The editor is still open with the draft, so the person can fix the typo rather
    // than lose what they typed. The SENTENCE is not in this component: it is the
    // parent's `tagsError`, which is the next case's job to prove.
    expect(row("tags")!.querySelector("input")).not.toBeNull();
  });

  it("accepts the grammar's own shapes: one segment, hyphen-separated, digits", async () => {
    const { props } = renderProperties({ task: taskRow({ tags: "" }) });
    fireEvent.click(tagsValue());
    const input = row("tags")!.querySelector("input") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "x,a-1,a1-b,2024" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(props.onSaveTags).toHaveBeenCalledWith("x,a-1,a1-b,2024"),
    );
  });
});
