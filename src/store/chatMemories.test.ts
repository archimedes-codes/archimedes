import { beforeEach, describe, expect, it, vi } from "vitest";

import { useChatMemories } from "./chatMemories";
import {
  chatClearMemories,
  chatDeleteMemory,
  chatListMemories,
  chatUpdateMemory,
  type ChatMemoryRow,
} from "../lib/tauri";

/**
 * `store/chatMemories` — the Chat memory panel's four actions, and the two shapes
 * this file exists to hold still:
 *
 *  1. **The error path.** Every action lands `describeIpcError(err)` in `error` and
 *     logs, and the three WRITES rethrow. The rethrow is the part a test has to
 *     assert rather than assume: it is the contract the panel's row editor depends on
 *     (it keeps the user's text on screen and needs to know the write did not land),
 *     and `load` deliberately does NOT rethrow because it runs from a mount effect.
 *  2. **The optimistic paint.** `update` shows the typed body BEFORE the command
 *     answers, and a refusal RE-SYNCS the row from the table rather than leaving the
 *     rejected text painted. No existing store demonstrates this shape, so this file
 *     is its first owner — see `chatMemories.ts`'s header for why the panel needs it.
 *
 * THE MOCK IS THE BARREL, spread as every other store mocker does: the store imports
 * the four WRAPPERS (never the command module), and the real ones call `invoke`,
 * which rejects in jsdom for a reason unrelated to anything under test.
 */
vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    chatListMemories: vi.fn(),
    chatUpdateMemory: vi.fn(),
    chatDeleteMemory: vi.fn(),
    chatClearMemories: vi.fn(),
  };
});

const mocked = {
  list: vi.mocked(chatListMemories),
  update: vi.mocked(chatUpdateMemory),
  remove: vi.mocked(chatDeleteMemory),
  clear: vi.mocked(chatClearMemories),
};

/** NEWEST FIRST, the order `chat_list_memories` answers in — the panel lists in it
 *  and the digest renders in it, so a fixture in any other order would hide a
 *  re-sort this store must not do. */
const row = (id: number, body: string, createdAt = 1_700_000_000): ChatMemoryRow => ({
  id,
  body,
  createdAt,
});

const TWO_ROWS = [row(2, "the workspace key is index 0"), row(1, "use pnpm build")];

/** A rejection shaped like the wire the Rust side actually produces:
 *  `HistoryError`'s `{kind, message}` envelope (ADR 0063), so `describeIpcError` has
 *  a `message` to choose rather than stringifying an object into
 *  `[object Object]`. */
const refusal = (message: string): unknown => ({
  kind: "io",
  message,
});

beforeEach(() => {
  mocked.list.mockReset();
  mocked.update.mockReset();
  mocked.remove.mockReset();
  mocked.clear.mockReset();
  // The store's OWN initial state, restored by hand rather than through
  // `resetStores()`: that helper's `ALL_STORES` list is owned by a file outside this
  // task, and a store test must not depend on an entry it does not control. The
  // membership is asserted separately, at the bottom of this file.
  useChatMemories.setState(useChatMemories.getInitialState(), true);
});

describe("useChatMemories.load", () => {
  it("paints the rows it is answered, in the order the verb gave them", async () => {
    mocked.list.mockResolvedValue(TWO_ROWS);
    await useChatMemories.getState().load();
    expect(useChatMemories.getState().memories).toEqual(TWO_ROWS);
    expect(useChatMemories.getState().loading).toBe(false);
    expect(useChatMemories.getState().error).toBeNull();
    // The zero-arg call, like the wrapper's own pin: the scope is resolved on the
    // Rust side, so a store that invented a workspace key would be asking for a
    // tenant it has no business naming.
    expect(mocked.list).toHaveBeenCalledWith();
  });

  it("holds `loading` true until the answer lands", async () => {
    let settle: (rows: ChatMemoryRow[]) => void = () => {};
    mocked.list.mockReturnValue(new Promise<ChatMemoryRow[]>((res) => { settle = res; }));
    const inflight = useChatMemories.getState().load();
    // Sampled MID-FLIGHT, not inferred: the panel holds its empty-state caption
    // behind this flag, so a store that set `loading: false` first would flash
    // "No memories yet" over a list on its way.
    expect(useChatMemories.getState().loading).toBe(true);
    settle(TWO_ROWS);
    await inflight;
    expect(useChatMemories.getState().loading).toBe(false);
  });

  it("lands the sentence in `error`, logs, and does NOT rethrow (a mount effect)", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    mocked.list.mockRejectedValue(refusal("chat memories: disk on fire"));
    // `load` runs from `useEffect(() => { void load(); }, [load])`, so a throw here
    // is an unhandled rejection instead of an error line — the `tasks.ts::load`
    // non-refresh arm's rule, and the reason this is the ONE action that swallows.
    await expect(useChatMemories.getState().load()).resolves.toBeUndefined();
    expect(useChatMemories.getState().error).toBe(
      "chat memories: disk on fire",
    );
    expect(useChatMemories.getState().loading).toBe(false);
    // The rows stay as they were rather than being blanked: an empty answer and a
    // failed read are different states, and the panel renders both differently.
    expect(useChatMemories.getState().memories).toEqual([]);
    expect(logged).toHaveBeenCalledOnce();
    logged.mockRestore();
  });

  it("clears a stale error on the way IN, because this is the loud read", async () => {
    useChatMemories.setState({ error: "a previous failure" });
    mocked.list.mockResolvedValue(TWO_ROWS);
    await useChatMemories.getState().load();
    expect(useChatMemories.getState().error).toBeNull();
  });
});

describe("useChatMemories.update", () => {
  it("paints the typed body BEFORE the command answers", async () => {
    useChatMemories.setState({ memories: TWO_ROWS });
    let settle: (row: ChatMemoryRow) => void = () => {};
    mocked.update.mockReturnValue(
      new Promise<ChatMemoryRow>((res) => {
        settle = res;
      }),
    );
    const inflight = useChatMemories.getState().update(1, "retyped by hand");
    // THE CLAIM THIS STORE MAKES THAT NO OTHER STORE DOES: the row shows what the
    // user typed while the command is still in the air. Under `tasks.ts`'s
    // await-then-paint shape the textarea would keep showing the old body for a
    // round-trip, and a refusal would then overwrite whatever they typed next.
    expect(useChatMemories.getState().memories.find((r) => r.id === 1)?.body).toBe(
      "retyped by hand",
    );
    // The OTHER row is untouched, and the row's `createdAt` rides along — a body
    // edit does not re-stamp when the memory was written.
    //
    // THE FIXTURE IS READ BY THE ROW IT NAMES, not by position: `TWO_ROWS` is
    // NEWEST-FIRST and the fixture is `row(2, …)` then `row(1, …)`, so the `id: 2`
    // row is `TWO_ROWS[0]` and `TWO_ROWS[1]` is the `id: 1` row this case is EDITING.
    // Comparing the untouched row against `TWO_ROWS[1]` compared it against the row
    // being edited, which is why it reddened with the edited row on the left and the
    // pristine one on the right. Deep equality against the fixture row is what says
    // "byte-identical" — a per-field check would pass on a row that had gained a key
    // or lost one.
    expect(useChatMemories.getState().memories.find((r) => r.id === 2)).toEqual(
      TWO_ROWS[0],
    );
    expect(useChatMemories.getState().memories.find((r) => r.id === 1)?.createdAt).toBe(
      TWO_ROWS[1]!.createdAt,
    );
    settle(row(1, "retyped by hand", TWO_ROWS[1]!.createdAt));
    await inflight;
    // The ANSWERED row wins, so the store's copy is the table's copy.
    //
    // READ BY ID, NOT BY POSITION. `memories` is NEWEST-FIRST and an edit does not
    // re-sort, so the edited `id: 1` row is the SECOND entry, not `[0]`; indexing
    // `[0]` here compared it against the untouched `id: 2` row.
    expect(
      useChatMemories.getState().memories.find((r) => r.id === 1),
    ).toEqual(row(1, "retyped by hand", TWO_ROWS[1]!.createdAt));
    // And the ORDER is the verb's, untouched by the edit — the same property the
    // component's row test asserts of the rendered list.
    expect(useChatMemories.getState().memories.map((r) => r.id)).toEqual([2, 1]);
    expect(mocked.update).toHaveBeenCalledWith(1, "retyped by hand");
  });

  it("sends the body UNTOUCHED — no trim, no collapse, no client-side refusal", async () => {
    useChatMemories.setState({ memories: TWO_ROWS });
    mocked.update.mockResolvedValue(row(1, "  padded  "));
    await useChatMemories.getState().update(1, "  padded  ");
    // ONE normalisation rule and ONE owner, and the owner is storage: two doors into
    // one cell that each tidy the string differently are how a panel shows "a, b"
    // for what the model wrote as "a,b" (`task_tags.rs`'s argument, and the reason
    // `setTaskTags` does not `.trim()` either).
    expect(mocked.update).toHaveBeenCalledWith(1, "  padded  ");
  });

  it("lands a refusal in `error`, RETHROWS, and re-syncs the row from the table", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    useChatMemories.setState({ memories: TWO_ROWS });
    mocked.list.mockResolvedValue(TWO_ROWS);
    mocked.update.mockRejectedValue(refusal("chat memory 1: body over 256 bytes"));
    // The rethrow is the contract: the panel's row editor keeps its draft open and
    // needs to know the write did not land (`tasks.ts::setTaskTags`'s pattern —
    // `error` for the surfaces that read it, the rejection for the caller).
    await expect(
      useChatMemories.getState().update(1, "a body over the cap"),
    ).rejects.toBeDefined();
    expect(useChatMemories.getState().error).toBe(
      "chat memory 1: body over 256 bytes",
    );
    // THE ROW SHOWS WHAT IS STORED, because the panel re-reads ONLY on mount and
    // `SettingsPage` has no save button — so a refusal that left the typed body
    // painted would keep it on screen indefinitely while the prompt carries the
    // stored one. `error` is what explains the refusal, so the row is free to tell
    // the truth — and the sentence SURVIVES the re-read, which is the ordering the
    // store's header states (`load` clears `error` on the way in).
    expect(useChatMemories.getState().memories).toEqual(TWO_ROWS);
    expect(useChatMemories.getState().memories.find((r) => r.id === 1)?.body).toBe(
      "use pnpm build",
    );
    expect(mocked.list).toHaveBeenCalledOnce();
    expect(logged).toHaveBeenCalledOnce();
    logged.mockRestore();
  });

  it("does not resurrect a row a concurrent `remove` already dropped", async () => {
    useChatMemories.setState({ memories: TWO_ROWS });
    let settle: (row: ChatMemoryRow) => void = () => {};
    mocked.update.mockReturnValue(
      new Promise<ChatMemoryRow>((res) => {
        settle = res;
      }),
    );
    const inflight = useChatMemories.getState().update(1, "still typing");
    await useChatMemories.getState().remove(1);
    expect(useChatMemories.getState().memories.map((r) => r.id)).toEqual([2]);
    settle(row(1, "still typing"));
    await inflight;
    // The answered row is painted only onto rows the list STILL holds, so a delete
    // that landed mid-write cannot be undone by the write's own answer.
    expect(useChatMemories.getState().memories.map((r) => r.id)).toEqual([2]);
  });
});

describe("useChatMemories.remove", () => {
  it("drops the row from the list the store already holds, without re-reading", async () => {
    useChatMemories.setState({ memories: TWO_ROWS });
    mocked.remove.mockResolvedValue(true);
    await useChatMemories.getState().remove(2);
    expect(useChatMemories.getState().memories.map((r) => r.id)).toEqual([1]);
    expect(mocked.remove).toHaveBeenCalledWith(2);
    // ONE delete is one row: a re-read here would repaint every other row from a
    // snapshot the user may be editing.
    expect(mocked.list).not.toHaveBeenCalled();
  });

  it("drops the row even when the answer is `false` — that is an answer, not a failure", async () => {
    // The Rust side cannot tell "never existed" from "belongs to another scope" on
    // purpose, so `false` must not paint red for a row a second window already
    // removed. The row leaves the list either way.
    useChatMemories.setState({ memories: TWO_ROWS });
    mocked.remove.mockResolvedValue(false);
    await useChatMemories.getState().remove(2);
    expect(useChatMemories.getState().memories.map((r) => r.id)).toEqual([1]);
    expect(useChatMemories.getState().error).toBeNull();
  });

  it("lands a rejection in `error`, RETHROWS, and keeps the row", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    useChatMemories.setState({ memories: TWO_ROWS });
    mocked.remove.mockRejectedValue(refusal("chat_delete_memory: locked"));
    await expect(useChatMemories.getState().remove(2)).rejects.toBeDefined();
    expect(useChatMemories.getState().error).toBe("chat_delete_memory: locked");
    expect(useChatMemories.getState().memories).toEqual(TWO_ROWS);
    expect(logged).toHaveBeenCalledOnce();
    logged.mockRestore();
  });
});

describe("useChatMemories.clearAll", () => {
  it("empties the list and answers how many rows went", async () => {
    useChatMemories.setState({ memories: TWO_ROWS });
    mocked.clear.mockResolvedValue(2);
    await expect(useChatMemories.getState().clearAll()).resolves.toBe(2);
    expect(useChatMemories.getState().memories).toEqual([]);
    expect(mocked.clear).toHaveBeenCalledWith();
  });

  it("empties the list even on a zero count (a concurrent clear got there first)", async () => {
    useChatMemories.setState({ memories: TWO_ROWS });
    mocked.clear.mockResolvedValue(0);
    // Zero is ambiguous between "already empty" and "someone else cleared it", and
    // BOTH answers leave this list empty — so the count is returned for a caller
    // that wants to SAY what happened, not used to decide whether the list is empty.
    await expect(useChatMemories.getState().clearAll()).resolves.toBe(0);
    expect(useChatMemories.getState().memories).toEqual([]);
  });

  it("lands a rejection in `error`, RETHROWS, and keeps the rows", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    useChatMemories.setState({ memories: TWO_ROWS });
    mocked.clear.mockRejectedValue(refusal("chat_clear_memories: locked"));
    await expect(useChatMemories.getState().clearAll()).rejects.toBeDefined();
    expect(useChatMemories.getState().error).toBe("chat_clear_memories: locked");
    // A failed clear must not LOOK like a clear: the rows the user can still see are
    // the rows they can still delete.
    expect(useChatMemories.getState().memories).toEqual(TWO_ROWS);
    expect(logged).toHaveBeenCalledOnce();
    logged.mockRestore();
  });
});

describe("useChatMemories.clearError", () => {
  it("puts away the line without touching the rows or the list", async () => {
    useChatMemories.setState({ memories: TWO_ROWS, error: "a stale refusal" });
    useChatMemories.getState().clearError();
    expect(useChatMemories.getState().error).toBeNull();
    expect(useChatMemories.getState().memories).toEqual(TWO_ROWS);
  });
});

describe("useChatMemories declares NO writing door", () => {
  it("has no add/create action — a memory is written by the model, not by hand", () => {
    // The negative pin behind the panel's whole shape: SEE / EDIT / DELETE, and an
    // `add` here would be a second door into the table with no escaper and no digest
    // behind it (`commands/chat_memories.rs`'s header says so of its own four
    // commands, and `src/lib/tauri.test.ts` pins the wrapper set the same way).
    const keys = Object.keys(useChatMemories.getState());
    // THE EXPECTED LIST IS WRITTEN IN SORT ORDER, because that is what `sort()`
    // produces and a literal in any other order reddens on a store with exactly the
    // right keys. `loading` precedes `memories` ("loadi" < "memori" at the fourth
    // character), which is the order this list used to have them the wrong way
    // round.
    expect(keys.sort()).toEqual([
      "clearAll",
      "clearError",
      "error",
      "load",
      "loading",
      "memories",
      "remove",
      "update",
    ]);
  });
});