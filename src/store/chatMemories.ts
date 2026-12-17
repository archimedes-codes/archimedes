import { create } from "zustand";
import {
  chatClearMemories as chatClearMemoriesCommand,
  chatDeleteMemory as chatDeleteMemoryCommand,
  chatListMemories as chatListMemoriesCommand,
  chatUpdateMemory as chatUpdateMemoryCommand,
  type ChatMemoryRow,
} from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";

/**
 * THE CHAT TENANT'S MEMORY LIST (ADR 0148) — the store behind Settings → Chat's
 * memories panel, which is the SEE / EDIT / DELETE half of that decision.
 *
 * Its OWN file, not a field on `store/chat.ts`. That file is the Chat SESSION
 * lifecycle (transcripts, the active session, the scratchpad) and this is a table of
 * rows a person keeps; ADR 0113's split-on-a-subject-boundary rule is the rule that
 * gave `commands/chat_memories.rs` its file beside `commands/chat.rs` on the Rust
 * side, and the frontend mirror of that split is here.
 *
 * ---------------------------------------------------------------------------
 * THIS STORE PAINTS THE ROW **BEFORE** THE AWAIT, AND THAT IS A NEW SHAPE HERE
 * ---------------------------------------------------------------------------
 *
 * Stated because the instruction it follows has no precedent to copy: no existing
 * store in this repo paints optimistically and restores on rejection. The two
 * idioms that DO exist are (a) `store/tasks.ts`'s `setTaskTags` / `editTask` — await
 * the command, then paint the answered row, and on rejection set `error`, log and
 * **rethrow** — and (b) `store/tasks.ts`'s `reorderWithinStage`, which paints a
 * provisional slice and restores the captured one in a `.catch`. `chatMemories` takes
 * the shape of (b) AND the error idiom of (a), and the reason is the surface:
 *
 *   - The panel's row is a `<Textarea>` a person has just typed into. Under (a) the
 *     command's answer lands one round-trip later and repaints the row from the
 *     server's copy, so any keystroke that arrived in between is overwritten by
 *     text the user has already moved past. Under (b) the store's copy becomes what
 *     they typed immediately, and the answer only corrects it if the server
 *     disagrees — which for a body edit it cannot, since `body` is "this is the body
 *     now".
 *   - A refusal (`chat_update_memory` sends an empty body, an id that is not in this
 *     workspace, a body over `Db::MAX_CHAT_MEMORY_BYTES`) is REFUSED by the table, and
 *     a panel that kept showing the rejected text would be showing a memory that was
 *     never stored. So the row re-reads.
 *
 * So the RESTORE is a re-read, not the old value held in memory: on rejection
 * `update` calls `load()` so the row shows what IS stored, sets `error` to the
 * refusal's sentence — in THAT order, because `load` clears `error` on the way in and
 * a line erased by the re-read would be no explanation at all — logs, and THEN
 * rethrows. The header used to justify leaving the typed text painted with "the
 * row is re-read from the table on the panel's next mount" — but the panel re-reads
 * ONLY on mount (`useEffect` on `load`), and `SettingsPage` has no save button and no
 * dirty state, so nothing remounts it: a 300-byte body refused for exceeding the
 * 256-byte cap stayed on screen indefinitely while the prompt carried the stored one.
 * The refusal's own sentence in `error` is what tells the user their text did not
 * land, so the row is free to tell the truth. `update` still RETHROWS, for the reason
 * `setTaskTags` gives: `error` is for the surfaces that already read it, and the
 * rejection is for the caller that has to keep its editor open and say why.
 *
 * ---------------------------------------------------------------------------
 * WHAT IS NOT HERE, AND WHY
 * ---------------------------------------------------------------------------
 *
 *   - **No `add` / `create` action.** A memory is written by the model through the
 *     `remember` host verb, never by a hand-typed IPC call; the panel is SEE / EDIT /
 *     DELETE and an "add" here would be a second door into the table with no escaper
 *     and no digest behind it. The Rust command layer says the same thing in its own
 *     header, and `src/lib/tauri.test.ts` pins the wrapper set so the absence cannot
 *     quietly become an oversight.
 *   - **No cap arithmetic, no escaping, no trimming.** Those live in `storage/` and in
 *     `agent/session/chat_memory.rs`, and `body` reaches the wrapper UNTOUCHED — two
 *     doors into one cell that each tidy the string differently are how a panel ends
 *     up showing `"a, b"` for what the model wrote as `"a,b"` (`task_tags.rs`'s
 *     argument against a per-door normalisation, and the reason `setTaskTags` does not
 *     `.trim()` either).
 *   - **No workspace key.** Rust resolves the scope from the Session manager
 *     (`commands/chat_memories.rs`, index 0 of `chat_workspace_cwd_keys` — the same
 *     spelling the digest read takes), so this store cannot ask for another tenant's
 *     rows and `memories` is unkeyed for the same reason `store/tasks.ts`'s
 *     `sessionRecency` is: it is one installation's snapshot, not a map.
 *
 * THE ERROR STRING IS `describeIpcError(err)` AND NOTHING ELSE: the sentence is
 * written in Rust (ADR 0063), and this store only chooses which available string to
 * show — never prose built from `kind`.
 */

export interface ChatMemoriesState {
  /** Every memory of this installation's Chat workspace, NEWEST FIRST — the order
   *  `chat_list_memories` answers in, which is also the order the digest renders in
   *  and the order the panel lists. Empty array until the first `load` lands, so a
   *  component can distinguish "no read yet" (`loading`) from "nothing remembered". */
  memories: ChatMemoryRow[];
  /** A `load` is in flight. `true` from the call until its answer OR its rejection,
   *  so the panel can hold its empty-state caption instead of flashing
   *  "No memories yet" over a list that is on its way. */
  loading: boolean;
  /** The last failure's sentence, or `null`. Cleared by a successful `load` and by
   *  `clearError`; NOT cleared by a successful `update`, because a refusal on one row
   *  is not a reason to erase a line about another. */
  error: string | null;
  /** Re-read the table. The panel calls it from a mount effect, because nothing
   *  pushes when the model writes a new memory (the `ChatWorkspace` rail's reason
   *  verbatim). */
  load: () => Promise<void>;
  /** Rewrite one memory's body, painting the typed text BEFORE the await and
   *  correcting it from the answered row afterwards. On rejection: `error` is set,
   *  the row is RE-READ from the table (so it shows what IS stored, not the text the
   *  table refused), and the rejection is rethrown. */
  update: (id: number, body: string) => Promise<void>;
  /** Forget one memory. A `false` answer (never existed, or another scope's row) is
   *  an ANSWER, so the row is dropped from the list either way and nothing is
   *  painted red for it. */
  remove: (id: number) => Promise<void>;
  /** Forget EVERY memory. Unrecoverable, so the panel puts a confirm dialog in front
   *  of this call; the action itself answers how many went. */
  clearAll: () => Promise<number>;
  /** Put away the error line without touching the rows. */
  clearError: () => void;
}

export const useChatMemories = create<ChatMemoriesState>((set, get) => ({
  memories: [],
  loading: false,
  error: null,

  load: async () => {
    // `error: null` on the way IN, because this is the loud read: nothing is on
    // screen yet and a stale failure line beside a successful re-read is a lie.
    set({ loading: true, error: null });
    let rows: ChatMemoryRow[];
    try {
      rows = await chatListMemoriesCommand();
    } catch (err) {
      // CAPTURED and not rethrown, unlike the three writes below: `load` runs from a
      // mount `useEffect(() => { void load(); }, [load])`, and an action that throws
      // out of one produces an unhandled rejection instead of an error line
      // (`tasks.ts::load`'s non-refresh arm states the same rule for the same
      // reason). The rows stay as they were — `[]` on a cold mount, which the panel
      // renders as the empty state, with the reason underneath it.
      set({ loading: false, error: describeIpcError(err) });
      console.error("Failed to load Chat memories:", err);
      return;
    }
    // Painted AFTER the await, for the reason `tasks.ts::editTask` gives: a
    // concurrent write may have landed while the read was in flight, and this store
    // has no epoch to arbitrate two readers with. Newest first is the verb's own
    // order, so no re-sort happens here and the panel cannot drift from the digest.
    set({ memories: rows, loading: false });
  },

  update: async (id, body) => {
    // THE OPTIMISTIC PAINT, and its justification is in the header: a row the user
    // is typing into must show what they typed the moment they commit it. `body` goes
    // through UNTOUCHED — no trim, no collapse, no length check here; storage owns all
    // three. A refusal does NOT keep that text (the catch below re-reads), because a
    // panel showing a body the table rejected is a panel lying about what is stored.
    const previous = get().memories;
    set({
      memories: previous.map((row) => (row.id === id ? { ...row, body } : row)),
      error: null,
    });
    let row: ChatMemoryRow;
    try {
      row = await chatUpdateMemoryCommand(id, body);
    } catch (err) {
      // THE ROW RE-SYNCS, and this is the half the header used to get wrong: the
      // panel re-reads ONLY on mount and `SettingsPage` has no save button and no
      // dirty state, so nothing else would ever remount it — a 300-byte body refused
      // for exceeding the 256-byte cap would sit on screen as if saved, while the
      // prompt carries the stored one. `error` is what explains the refusal, so the
      // user is not left guessing which of the two they are looking at.
      //
      // THE ORDER OF THE TWO SETS IS LOAD-BEARING: `load` sets `error: null` on the
      // way in, so the re-read goes FIRST and the refusal's sentence goes after it —
      // the other way round leaves the panel with a re-synced row and no explanation.
      await get().load();
      set({ error: describeIpcError(err) });
      console.error(`Failed to update chat memory ${id}:`, err);
      // Rethrown for the `setTaskTags` reason: the caller keeps its editor open and
      // needs to know the write did not land.
      throw err;
    }
    // The ANSWERED ROW wins, and only if the row is still on the list: a `remove`
    // that landed while this write was in flight means there is nothing left to
    // correct, and re-inserting it would resurrect a deleted memory.
    set((state) => ({
      memories: state.memories.map((current) =>
        current.id === id ? row : current,
      ),
    }));
  },

  remove: async (id) => {
    try {
      // `false` is an answer, not a failure: the Rust side cannot distinguish "never
      // existed" from "belongs to another scope" on purpose. Either way the row is
      // gone from this list — the second case means it was never ours to keep, and
      // the first means somebody else already removed it. Painting red for either
      // would be a failure the user cannot act on.
      await chatDeleteMemoryCommand(id);
    } catch (err) {
      set({ error: describeIpcError(err) });
      console.error(`Failed to delete chat memory ${id}:`, err);
      throw err;
    }
    // Dropped from the list the store already holds rather than re-read: one delete
    // is one row, and a re-read would repaint every other row from a snapshot the
    // user may be editing.
    set((state) => ({
      memories: state.memories.filter((row) => row.id !== id),
    }));
  },

  clearAll: async () => {
    let removed: number;
    try {
      removed = await chatClearMemoriesCommand();
    } catch (err) {
      set({ error: describeIpcError(err) });
      console.error("Failed to clear Chat memories:", err);
      throw err;
    }
    // Emptied unconditionally rather than on `removed > 0`: the count is the verb's
    // ROWS REMOVED, and a zero either means the table was already empty or means a
    // concurrent clear got there first — both of which leave this list empty. The
    // count is returned so a caller can say what it just deleted, not so it can
    // decide whether the table is empty.
    set({ memories: [] });
    return removed;
  },

  clearError: () => set({ error: null }),
}));