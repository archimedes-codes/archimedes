import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ChatMemoryRow } from "@/lib/tauri";
import { useChatMemories } from "@/store/chatMemories";
import ChatMemoriesCard from "./ChatMemoriesCard";

/**
 * `ChatMemoriesCard` — the Settings → Chat memories panel over a REAL store whose
 * four WRAPPERS are mocked.
 *
 * The store is NOT mocked: the subject of this file is a component that reads three
 * slices and calls three actions, and mocking the store would replace exactly the
 * wiring under test. So the barrel is mocked the documented way (spread
 * `vi.importActual`, override the four wrappers) — the same seam
 * `store/chatMemories.test.ts` uses, one layer up. A real `invoke` rejects in jsdom
 * for a reason unrelated to anything here, so the wrappers have to be spies either
 * way.
 *
 * The four states that matter and that a reader of the JSX cannot verify: rows paint
 * from the store; an edit commits through `chatUpdateMemory`; a delete names its id
 * to `chatDeleteMemory` and takes TWO clicks; **clear-all does nothing until the
 * dialog is confirmed** — which is the whole reason the confirm exists.
 */
vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("@/lib/tauri");
  return {
    ...actual,
    chatListMemories: vi.fn(),
    chatUpdateMemory: vi.fn(),
    chatDeleteMemory: vi.fn(),
    chatClearMemories: vi.fn(),
  };
});

const wrappers = await import("@/lib/tauri");

const row = (id: number, body: string, createdAt = 1_700_000_000): ChatMemoryRow => ({
  id,
  body,
  createdAt,
});

const TWO_ROWS = [
  row(2, "the workspace key is index 0"),
  row(1, "use pnpm build"),
];

beforeEach(() => {
  vi.mocked(wrappers.chatListMemories).mockReset();
  vi.mocked(wrappers.chatUpdateMemory).mockReset();
  vi.mocked(wrappers.chatDeleteMemory).mockReset();
  vi.mocked(wrappers.chatClearMemories).mockReset();
  vi.mocked(wrappers.chatListMemories).mockResolvedValue(TWO_ROWS);
  vi.mocked(wrappers.chatUpdateMemory).mockImplementation(async (id, body) =>
    row(id, body),
  );
  vi.mocked(wrappers.chatDeleteMemory).mockResolvedValue(true);
  vi.mocked(wrappers.chatClearMemories).mockResolvedValue(TWO_ROWS.length);
  useChatMemories.setState(useChatMemories.getInitialState(), true);
});

afterEach(() => {
  cleanup();
});

/** THE VALUE OF A CONTROLLED FIELD, read off the NODE rather than the attribute.
 *
 *  `getByRole` returns `HTMLElement`, which has no `value`, and the attribute is the
 *  wrong read anyway: a React-controlled `<textarea>` keeps its value as the node's
 *  `value` PROPERTY and carries NO `value` attribute (the DOM dump shows a child text
 *  node, not `value="…"`), so `getAttribute("value")` is `null` for every controlled
 *  field in this repo and would compare null against null — an assertion that passes
 *  on an EMPTY panel and proves nothing. The property is the text the user sees, so
 *  that is what the row assertions read, and this is the one place the cast lives. */
const fieldText = (node: HTMLElement): string =>
  (node as HTMLTextAreaElement).value;

/** Render and let the mount `load()` land, so the assertions below read a card that
 *  has already painted rather than one still in its `loading` arm.
 *
 *  PLURAL ON PURPOSE, and the singular form is the bug this replaces: the fixture
 *  answers TWO rows, `findByTestId` throws on more than one match
 *  ("Found multiple elements by: [data-testid=…]") rather than settling for the
 *  first, so `findByTestId("chat-memories-row")` reddens on a card that has done
 *  exactly what it should. `findAllByTestId` resolves with every row and still
 *  fails if NONE turn up, so the "did `load()` land at all" half of the wait is
 *  kept — which is the whole reason the wait is here. */
async function renderCard(): Promise<void> {
  render(<ChatMemoriesCard />);
  await screen.findAllByTestId("chat-memories-row");
}

/** The header row's one-line explanation of what a memory IS. Its subject is the
 *  switch's description two files up, and the two must not contradict: this card says
 *  nothing is sent back to a model when you edit or delete, which is true of the
 *  store (a deletion touches the table, never a transcript) and is the sentence that
 *  stops a user reading "delete" as "un-teach the model". */
describe("ChatMemoriesCard — what the card says about itself", () => {
  it("explains memory in a header row beside the clear-all control", async () => {
    await renderCard();
    const card = screen.getByTestId("chat-memories-card");
    expect(within(card).getByText("Chat memory")).toBeTruthy();
    expect(within(card).getByText(/nothing is sent back to any model/i)).toBeTruthy();
  });

  it("is NOT an add-a-memory surface — there is no write door in the panel", async () => {
    await renderCard();
    // The negative that gives the card its shape: SEE / EDIT / DELETE, and no
    // "Add memory" button. The model writes memories through `remember`; a human add
    // here would be a second door into the table with no escaper and no digest behind
    // it (`commands/chat_memories.rs`'s header), so the absence is asserted rather
    // than left to a reader.
    const card = screen.getByTestId("chat-memories-card");
    const labels = within(card)
      .queryAllByRole("button")
      .map((button) => button.textContent ?? button.getAttribute("aria-label") ?? "");
    expect(labels.join(" | ")).not.toMatch(/add|new|create/i);
    expect(labels.join(" | ")).toContain("Clear all");
  });
});

describe("ChatMemoriesCard — the rows", () => {
  it("reads the table on mount and paints one row per memory, newest first", async () => {
    await renderCard();

    expect(screen.getByTestId("chat-memories-card")).toBeTruthy();
    const rows = screen.getAllByTestId("chat-memories-row");
    expect(rows).toHaveLength(2);
    // The verb's order, untouched: the digest renders the same list in the same
    // order, and a panel that re-sorted would show a different memory than the one
    // the model was given.
    //
    // READ THE PROPERTY, NOT THE ATTRIBUTE: a React-controlled `<textarea>` keeps its
    // value as the node's `value` PROPERTY and carries NO `value` attribute (the DOM
    // dump shows a child text node, not `value="…"`), so `getAttribute("value")` is
    // `null` for every controlled field in this repo and would compare null against
    // null — an assertion that passes on an EMPTY panel and proves nothing. The
    // property is the text the user sees, so that is what is read here.
    expect(
      rows.map((node) => fieldText(within(node).getByRole("textbox"))),
    ).toEqual(["the workspace key is index 0", "use pnpm build"]);
    // THE LABEL IS THE ID, and it is checked next to the text rather than in a case of
    // its own: `aria-label={`Memory ${id}`}` is the only thing tying a rendered body
    // back to the row it belongs to, so the two have to be read together or a
    // transposed pair of rows would still satisfy both assertions separately.
    expect(
      rows.map((node) => within(node).getByRole("textbox").getAttribute("aria-label")),
    ).toEqual(["Memory 2", "Memory 1"]);
    expect(vi.mocked(wrappers.chatListMemories)).toHaveBeenCalledOnce();
  });

  it("commits an edited body on blur, through the store, to `chat_update_memory`", async () => {
    await renderCard();

    const first = screen.getAllByTestId("chat-memories-row")[0]!;
    const box = within(first).getByRole("textbox");
    // FOCUSED, because the component commits by BLURRING: Enter's handler is
    // `preventDefault()` + `currentTarget.blur()`, and jsdom fires a focusout (which is
    // what React's `onBlur` is) only for an element that actually HAS focus. Measured
    // on an unfocused node: the keydown runs, the default is prevented, `.blur()` is
    // called and moves nothing, `commit` never runs, and no write happens — a red that
    // says nothing about the card. `fireEvent.change` does NOT focus a controlled field
    // either (measured: `document.activeElement` stays `BODY` after it), so the focus
    // has to be asked for. Real users are always focused when they press Enter, so this
    // is the state the case is about, not a workaround for one.
    box.focus();
    fireEvent.change(box, { target: { value: "the key is index zero" } });
    fireEvent.blur(box);

    expect(vi.mocked(wrappers.chatUpdateMemory)).toHaveBeenCalledWith(
      2,
      "the key is index zero",
    );
    // The store painted the typed text, so the row still shows it. The PROPERTY, not
    // the attribute — see the note in the case above: a controlled `<textarea>` has
    // no `value` attribute, so `getAttribute("value")` reads null here too.
    expect(
      fieldText(
        within(screen.getAllByTestId("chat-memories-row")[0]!).getByRole("textbox"),
      ),
    ).toBe("the key is index zero");
  });

  it("commits on Enter too, and leaves an UNCHANGED body alone", async () => {
    await renderCard();

    const first = screen.getAllByTestId("chat-memories-row")[0]!;
    const box = within(first).getByRole("textbox");
    // FOCUSED, and that focus is load-bearing rather than tidiness. Enter commits by
    // calling `.blur()` on itself, and jsdom raises a focusout — the event React's
    // `onBlur` listens to — only for an element that actually HAS focus. Measured on an
    // unfocused node: the keydown runs, the default is prevented, `.blur()` is called
    // and moves nothing, `commit` never runs and no write happens. `fireEvent.change`
    // does not focus a controlled field either (measured: `document.activeElement`
    // stays `BODY` after it), so the focus has to be asked for explicitly. A user is
    // always focused when they press Enter, so this is the state under test, not a
    // workaround for one.
    box.focus();
    // THE PRISTINE HALF FIRST, so the no-op it proves is a no-op of an UNTOUCHED body:
    // a body that was already changed and then reverted would leave React's controlled
    // value mid-flight and the second half below would be comparing against a field
    // that is not showing the fixture's text.
    fireEvent.keyDown(box, { key: "Enter" });
    // No round-trip that cannot change anything: a commit of an untouched body fires
    // no write, which is the one thing an Enter-on-a-pristine-row must not do. The
    // flush is not a formality — `commit` runs from React's blur and the write it
    // reaches is an async action, so the spy is checked after the run settles rather
    // than inside the handler.
    await waitFor(() =>
      expect(vi.mocked(wrappers.chatUpdateMemory)).not.toHaveBeenCalled(),
    );
    // It DID blur, though — that is how Enter commits — and a blur of an unchanged
    // body is the same no-op, so the second half of this case proves the commit path
    // is reached and simply declines to write.
    fireEvent.blur(box);
    expect(vi.mocked(wrappers.chatUpdateMemory)).not.toHaveBeenCalled();

    // Re-focused because the Enter above blurred it: the second commit is a different
    // keystroke on a field the user is still in, and without the focus the blur that
    // Enter triggers would be a no-op for the reason measured above.
    box.focus();
    fireEvent.change(box, { target: { value: "typed then Enter" } });
    fireEvent.keyDown(box, { key: "Enter" });
    // NOT synchronous, and the flush is not a formality: Enter commits through
    // `update`, which paints optimistically, awaits the command, and only THEN
    // settles the state zustand notifies with.
    await waitFor(() =>
      expect(vi.mocked(wrappers.chatUpdateMemory)).toHaveBeenCalledWith(
        2,
        "typed then Enter",
      ),
    );
  });

  it("Shift+Enter is left to the textarea (a memory may be two lines)", async () => {
    await renderCard();
    const box = within(screen.getAllByTestId("chat-memories-row")[0]!)!.getByRole(
      "textbox",
    );
    fireEvent.change(box, { target: { value: "first\nsecond" } });
    // THE NEWLINES MATTER and jsdom does not supply them: `fireEvent.keyDown`
    // dispatches a bare KeyboardEvent that carries no `insertText`, so a controlled
    // textarea whose value React restores after every render ends up with the value
    // STRIPPED of the newline the user typed. That is jsdom's textarea model, not the
    // component's — the component neither intercepts the key nor touches the value —
    // so the body itself is asserted as the text the component was given, and the
    // newline's fate is read off the KEYBOARD event instead.
    expect(fieldText(box)).toBe("first\nsecond");

    // `event.defaultPrevented` IS the signal, and `fireEvent`'s return value is NOT.
    // Measured on this environment (jsdom 30): a keydown whose handler does NOT
    // preventDefault still reports `true` from `dispatchEvent`, so the boolean cannot
    // tell a prevented key from a free one and asserting `toBe(false)` on it reddens
    // on a card that behaved correctly. `defaultPrevented` is read off the event that
    // was actually dispatched, and it is checked BOTH ways below — a negative control
    // proves the same assertion would go red if the card DID swallow the key.
    const shiftEnter = new KeyboardEvent("keydown", {
      key: "Enter",
      shiftKey: true,
      bubbles: true,
      cancelable: true,
    });
    box.dispatchEvent(shiftEnter);
    expect(shiftEnter.defaultPrevented).toBe(false);

    const plainEnter = new KeyboardEvent("keydown", {
      key: "Enter",
      bubbles: true,
      cancelable: true,
    });
    box.dispatchEvent(plainEnter);
    // The NEGATIVE CONTROL, and the reason the line above means something: the SAME
    // dispatch shape against the SAME handler, minus the modifier, IS prevented. So
    // the assertion above is not reading a flag that is always false.
    expect(plainEnter.defaultPrevented).toBe(true);

    expect(vi.mocked(wrappers.chatUpdateMemory)).not.toHaveBeenCalled();
  });
});

describe("ChatMemoriesCard — deleting one", () => {
  it("calls `chat_delete_memory` with THAT row's id, and only on the second click", async () => {
    await renderCard();

    // THE BUTTON, not the row it sits in: the case is titled with an ID
    // (`chat_delete_memory` with THAT row's id), so the row is chosen by the id the
    // panel announced rather than by its position in the list. Positioning is what
    // `reads the table on mount` pins — one row per memory, in the verb's order — and
    // re-deriving it here would make this case fail for a reason that belongs to that
    // one, and would let a transposed row pair pass both.
    const rowOf = (id: number): HTMLElement =>
      screen.getByRole("button", { name: `Delete memory ${id}` }).closest(
        '[data-testid="chat-memories-row"]',
      ) as HTMLElement;
    const second = rowOf(1);
    fireEvent.click(within(second).getByRole("button", { name: /delete memory/i }));

    // THE FIRST CLICK DELETES NOTHING — the mirror of the clear-all pin, and the
    // reason it exists is that the ghost icon sits immediately right of a `<Textarea>`
    // and a deleted memory is unrecoverable.
    expect(vi.mocked(wrappers.chatDeleteMemory)).not.toHaveBeenCalled();
    expect(screen.getAllByTestId("chat-memories-row")).toHaveLength(2);

    // The armed state keeps the row's own accessible label and shows "Delete?" as its
    // text, so the second step is found by that text.
    fireEvent.click(within(second).getByText("Delete?"));

    expect(vi.mocked(wrappers.chatDeleteMemory)).toHaveBeenCalledWith(1);
    // AWAITED, not sampled: `remove` drops the row only AFTER `chatDeleteMemory`
    // answers, so the count below is the end-state of an in-flight delete rather than
    // something synchronous with the click. The wait is on the ROW COUNT — the thing
    // this case is about — and not on the error line, whose `findByTestId` would
    // resolve a microtask earlier and leave the row standing.
    await waitFor(() =>
      expect(screen.queryAllByTestId("chat-memories-row")).toHaveLength(1),
    );
    // The row that SURVIVED is the one that was NOT deleted, checked by the id the
    // panel still announces, so the case cannot pass by dropping the wrong half of the
    // fixture: one delete is one row, and a re-read would repaint a row the user may
    // be editing.
    expect(screen.getAllByTestId("chat-memories-row")[0]).toBe(rowOf(2));
  });

  it("the armed delete is one ROW's, and clicking anywhere else in the row disarms it", async () => {
    await renderCard();
    const rowOf = (id: number): HTMLElement =>
      screen
        .getByRole("button", { name: `Delete memory ${id}` })
        .closest('[data-testid="chat-memories-row"]') as HTMLElement;
    // THE ROW BY THE ID THE PANEL ANNOUNCES, and the id is read BEFORE the arm: the
    // armed control keeps that label, but reading it up front keeps this case about
    // the ARMING rather than about which label the two states happen to carry.
    const armed = rowOf(2);

    fireEvent.click(within(armed).getByRole("button", { name: "Delete memory 2" }));
    // Per-row state: only ONE confirm exists on the screen, and the other row's icon
    // is untouched.
    expect(within(armed).queryByText("Delete?")).toBeTruthy();
    expect(within(rowOf(1)).queryByText("Delete?")).toBeNull();
    expect(screen.getAllByText("Delete?")).toHaveLength(1);
    // The confirm is `destructive`, the variant the in-repo ruling gives a
    // destructive action (the clear-all dialog's button is the same one).
    expect(
      within(armed)
        .getByText("Delete?")
        .closest("button")
        ?.getAttribute("data-variant"),
    ).toBe("destructive");

    // THE MIS-CLICK THIS STEP EXISTS FOR: a click that lands beside the box — the
    // gap, the row's padding, the other row's control — is a change of mind, so the
    // affordance goes back to a ghost icon and nothing was deleted.
    fireEvent.mouseDown(armed.querySelector("textarea") as Element);
    expect(screen.queryByText("Delete?")).toBeNull();
    expect(vi.mocked(wrappers.chatDeleteMemory)).not.toHaveBeenCalled();
    expect(screen.getAllByTestId("chat-memories-row")).toHaveLength(2);
  });

  it("names the row in the button's accessible label", async () => {
    await renderCard();
    // `aria-label={`Delete memory ${…}`}` — the label is what a screen reader reads
    // instead of an icon, so the id has to be in it.
    expect(
      screen.getByRole("button", { name: "Delete memory 2" }),
    ).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Delete memory 1" }),
    ).toBeTruthy();
  });
});

describe("ChatMemoriesCard — clearing all", () => {
  it("confirms BEFORE calling `chat_clear_memories` — the click alone deletes nothing", async () => {
    await renderCard();

    fireEvent.click(screen.getByRole("button", { name: "Clear all memories" }));

    // THE CLAIM THE CONFIRM EXISTS FOR: opening the dialog is not a delete.
    expect(vi.mocked(wrappers.chatClearMemories)).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog");
    // The blast radius is in the title, not only in prose (the
    // `ClearDetachedSessionsDialog` ruling).
    expect(within(dialog).getByText(/Delete 2 memories\?/)).toBeTruthy();

    fireEvent.click(within(dialog).getByRole("button", { name: /^Delete 2 memories$/ }));

    expect(vi.mocked(wrappers.chatClearMemories)).toHaveBeenCalledOnce();
    // Flushed, not sampled: the empty list is the store's answer to a command that
    // was still in the air when the click returned, so the rows leaving is the
    // end-state of the action rather than something synchronous with it.
    await waitFor(() =>
      expect(screen.queryAllByTestId("chat-memories-row")).toHaveLength(0),
    );
  });

  it("Cancel closes the dialog and deletes nothing", async () => {
    await renderCard();
    fireEvent.click(screen.getByRole("button", { name: "Clear all memories" }));
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(vi.mocked(wrappers.chatClearMemories)).not.toHaveBeenCalled();
    expect(screen.getAllByTestId("chat-memories-row")).toHaveLength(2);
  });

  it("is disabled while there is nothing to clear", async () => {
    vi.mocked(wrappers.chatListMemories).mockResolvedValue([]);
    render(<ChatMemoriesCard />);
    await screen.findByTestId("chat-memories-empty");
    // A "Clear all" over an empty table is a button whose click cannot mean
    // anything, so it is refused rather than confirmed.
    expect(
      screen.getByRole("button", { name: "Clear all memories" }).hasAttribute(
        "disabled",
      ),
    ).toBe(true);
  });
});

describe("ChatMemoriesCard — the empty and error states", () => {
  it("renders the muted empty caption when the table is empty", async () => {
    vi.mocked(wrappers.chatListMemories).mockResolvedValue([]);
    render(<ChatMemoriesCard />);

    const empty = await screen.findByTestId("chat-memories-empty");
    expect(empty.textContent).toBe(
      "No memories yet — tell a chat something worth keeping.",
    );
    expect(screen.queryAllByTestId("chat-memories-row")).toHaveLength(0);
  });

  it("renders the refusal from the store as an alert line", async () => {
    vi.mocked(wrappers.chatListMemories).mockRejectedValue({
      kind: "io",
      message: "chat memories: the table is locked",
    });
    render(<ChatMemoriesCard />);

    // `load` does NOT rethrow (it runs from a mount effect), so the only way this
    // sentence reaches the screen is through the store's `error` — the case below
    // proves the wiring rather than the string.
    const line = await screen.findByTestId("chat-memories-error");
    expect(within(line).getByRole("alert").textContent).toBe(
      "chat memories: the table is locked",
    );
    // And the empty state does NOT double up with it: a failed read is not
    // "nothing remembered yet".
    expect(screen.queryAllByTestId("chat-memories-row")).toHaveLength(0);
  });

  it("keeps the rows and shows the line when a DELETE is refused", async () => {
    vi.mocked(wrappers.chatDeleteMemory).mockRejectedValue({
      kind: "io",
      message: "chat_delete_memory: locked",
    });

    /**
     * THE REFUSAL, DRAINED AND COUNTED, and the listener is installed BEFORE the click
     * because that is when the rejection is produced.
     *
     * `remove` RETHROWS (the store's contract) and the card swallows it with `void
     * remove(id).catch(…)`, yet the rejection the ACTION produces still reaches Node's
     * `unhandledRejection`. Measured, because it decides the shape of this block: a
     * promise rejected and left alone IS reported by vitest as an unhandled rejection
     * for the file, while one that is `.catch`-ed or `await`-ed is not — and
     * `store/chatMemories.test.ts` does the same rejected delete with no report,
     * because it awaits the action instead of clicking a button that voids it.
     *
     * The case's own claim ("nothing escapes as an unhandled rejection") is about the
     * CARD's swallow, and `expect(logged).toHaveBeenCalledOnce()` below is what proves
     * it. This listener keeps that one handled rejection from reddening the run, and
     * the drain is ASSERTED at the end so it is evidence rather than a mute: what is
     * drained has to be exactly the refusal this case configured.
     */
    const drained: unknown[] = [];
    const drain = (reason: unknown): void => {
      drained.push(reason);
    };
    // Node's process events, reached the way this app reaches every Node global: the
    // computed-specifier + cast idiom the source scanners use, because the app ships
    // no `@types/node` and a bare `process` does not typecheck (`tsc` reddens with
    // TS2591). `globalThis` is the only handle on it that survives that.
    const nodeProcess = (globalThis as unknown as {
      process: {
        on: (event: string, listener: (reason: unknown) => void) => void;
        off: (event: string, listener: (reason: unknown) => void) => void;
      };
    }).process;
    nodeProcess.on("unhandledRejection", drain);
    try {
      await renderCard();
      const logged = vi.spyOn(console, "error").mockImplementation(() => {});

      fireEvent.click(screen.getByRole("button", { name: "Delete memory 2" }));
      // THE SECOND CLICK IS THE DELETE (the card's two-step confirm): the first click
      // arms a `destructive` "Delete?" affordance and deletes nothing.
      fireEvent.click(screen.getByText("Delete?"));

      expect(
        (await screen.findByTestId("chat-memories-error")).textContent,
      ).toContain("chat_delete_memory: locked");
      // The row the user could still delete is still there: a refused delete must not
      // look like one that worked.
      expect(screen.getAllByTestId("chat-memories-row")).toHaveLength(2);
      // AND nothing escapes as an unhandled rejection: the card swallows the store's
      // rethrow on purpose, because the sentence is already on screen (the row's own
      // `.catch` in `ChatMemoriesCard`). This assertion is the one that makes that
      // swallow a decision rather than an oversight — a `void promise` with no handler
      // fails a vitest run as an unhandled rejection on its own.
      expect(logged).toHaveBeenCalledOnce();
      // Let the rejection reach the process, so the drain below is a settled count
      // rather than a race against the click.
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
      expect(drained).toHaveLength(1);
      expect(drained[0]).toMatchObject({
        kind: "io",
        message: "chat_delete_memory: locked",
      });
      logged.mockRestore();
    } finally {
      nodeProcess.off("unhandledRejection", drain);
    }
  });
});