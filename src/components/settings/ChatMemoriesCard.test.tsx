import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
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
 * to `chatDeleteMemory`; **clear-all does nothing until the dialog is confirmed** —
 * which is the whole reason the confirm exists.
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

/** Render and let the mount `load()` land, so the assertions below read a card that
 *  has already painted rather than one still in its `loading` arm. */
async function renderCard(): Promise<void> {
  render(<ChatMemoriesCard />);
  await screen.findByTestId("chat-memories-row");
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
    expect(
      rows.map((node) => within(node).getByRole("textbox").getAttribute("value")),
    ).toEqual(["the workspace key is index 0", "use pnpm build"]);
    expect(vi.mocked(wrappers.chatListMemories)).toHaveBeenCalledOnce();
  });

  it("commits an edited body on blur, through the store, to `chat_update_memory`", async () => {
    await renderCard();

    const first = screen.getAllByTestId("chat-memories-row")[0]!;
    const box = within(first).getByRole("textbox");
    fireEvent.change(box, { target: { value: "the key is index zero" } });
    fireEvent.blur(box);

    expect(vi.mocked(wrappers.chatUpdateMemory)).toHaveBeenCalledWith(
      2,
      "the key is index zero",
    );
    // The store painted the typed text, so the row still shows it.
    expect(
      within(screen.getAllByTestId("chat-memories-row")[0]!).getByRole("textbox")
        .getAttribute("value"),
    ).toBe("the key is index zero");
  });

  it("commits on Enter too, and leaves an UNCHANGED body alone", async () => {
    await renderCard();

    const first = screen.getAllByTestId("chat-memories-row")[0]!;
    const box = within(first).getByRole("textbox");
    fireEvent.keyDown(box, { key: "Enter" });
    // No round-trip that cannot change anything: a commit of an untouched body fires
    // no write, which is the one thing an Enter-on-a-pristine-row must not do.
    expect(vi.mocked(wrappers.chatUpdateMemory)).not.toHaveBeenCalled();
    // It DID blur, though — that is how Enter commits — and a blur of an unchanged
    // body is the same no-op, so the second half of this case proves the commit path
    // is reached and simply declines to write.
    fireEvent.blur(box);
    expect(vi.mocked(wrappers.chatUpdateMemory)).not.toHaveBeenCalled();

    fireEvent.change(box, { target: { value: "typed then Enter" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(vi.mocked(wrappers.chatUpdateMemory)).toHaveBeenCalledWith(
      2,
      "typed then Enter",
    );
  });

  it("Shift+Enter is left to the textarea (a memory may be two lines)", async () => {
    await renderCard();
    const box = within(screen.getAllByTestId("chat-memories-row")[0]!)!.getByRole(
      "textbox",
    );
    fireEvent.change(box, { target: { value: "first\nsecond" } });
    const prevented = fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
    // `preventDefault` was NOT called, so the newline stands and no commit fired.
    expect(prevented).toBe(false);
    expect(vi.mocked(wrappers.chatUpdateMemory)).not.toHaveBeenCalled();
  });
});

describe("ChatMemoriesCard — deleting one", () => {
  it("calls `chat_delete_memory` with THAT row's id", async () => {
    await renderCard();

    const second = screen.getAllByTestId("chat-memories-row")[1]!;
    fireEvent.click(within(second).getByRole("button", { name: /delete memory/i }));

    expect(vi.mocked(wrappers.chatDeleteMemory)).toHaveBeenCalledWith(1);
    // The row is gone from the list the store holds, without a re-read: one delete
    // is one row, and a re-read would repaint a row the user may be editing.
    expect(screen.getAllByTestId("chat-memories-row")).toHaveLength(1);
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
    expect(screen.queryAllByTestId("chat-memories-row")).toHaveLength(0);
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
    await renderCard();
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});

    fireEvent.click(screen.getByRole("button", { name: "Delete memory 2" }));

    expect((await screen.findByTestId("chat-memories-error")).textContent).toContain(
      "chat_delete_memory: locked",
    );
    // The row the user could still delete is still there: a refused delete must not
    // look like one that worked.
    expect(screen.getAllByTestId("chat-memories-row")).toHaveLength(2);
    // AND nothing escapes as an unhandled rejection: the card swallows the store's
    // rethrow on purpose, because the sentence is already on screen (the row's own
    // `.catch` in `ChatMemoriesCard`). This assertion is the one that makes that
    // swallow a decision rather than an oversight — a `void promise` with no handler
    // fails a vitest run as an unhandled rejection on its own.
    expect(logged).toHaveBeenCalledOnce();
    logged.mockRestore();
  });
});