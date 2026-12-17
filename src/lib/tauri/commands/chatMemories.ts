/**
 * The Chat tenant's MEMORY panel commands (ADR 0148) — see, edit, delete, clear.
 *
 * FOUR one-line `invoke` wrappers and nothing else, because the Rust half is
 * already the whole story: `src-tauri/src/commands/chat_memories.rs` resolves the
 * workspace key itself (`SessionManager::chat_workspace_cwd_keys()`, index 0 — the
 * canonical spelling, and the rule the digest's own read takes), refuses what it
 * must refuse, and flattens every failure into `HistoryError`'s `{kind, message}`
 * envelope. This file adds no key, no cap check and no trimming: two doors into one
 * cell that each tidy the string differently are how a panel ends up showing
 * `"a, b"` for what the model wrote as `"a,b"` (the argument `task_tags.rs` states,
 * repeated here for the frontend side of the same seam).
 *
 * THERE IS NO `chatAddMemory` AND THERE MUST NOT BE ONE. A memory is written by the
 * model through the `remember` host verb, never by a hand-typed IPC call: the panel
 * is SEE / EDIT / DELETE, and an "add" wrapper here would be a second door into the
 * table with no escaper and no digest behind it. A reader who wants one should read
 * that command's header first.
 *
 * WHY ITS OWN FILE rather than four more exports in `commands/chat.ts`: ADR 0113's
 * split-on-a-subject-boundary rule, the rule that gave the Rust side
 * `commands/chat_memories.rs` beside `commands/chat.rs`. The subject here is the
 * memory table, not the session lifecycle.
 *
 * THE ARGUMENT KEYS ARE THE WIRE CONTRACT. Tauri maps `id`/`body` to the Rust
 * parameters of the same names, so a typo fails only at runtime in the desktop app
 * with every suite green — which is why `src/lib/tauri.test.ts` pins both command
 * names and both key spellings, and why the two-argument update takes `{ id, body }`
 * rather than a positional pair.
 */

import { invoke } from "@tauri-apps/api/core";
import type { ChatMemoryRow } from "../types";

/** Every memory of this installation's Chat workspace, NEWEST FIRST.
 *
 *  No argument and no payload: the scope is resolved on the Rust side, and a fresh
 *  install answers an EMPTY ARRAY rather than an error — "nothing remembered yet" is
 *  the state the panel renders, not a failure. */
export async function chatListMemories(): Promise<ChatMemoryRow[]> {
  return invoke<ChatMemoryRow[]>("chat_list_memories");
}

/** Rewrite one memory's body, answering with the row AS IT NOW READS.
 *
 *  Both keys are load-bearing: `id` selects the row and `body` is "this is the
 *  body now", so an empty string is a REFUSAL from storage rather than a clear.
 *  The answered row is what repaints the row — `createdAt` comes back with it
 *  untouched, so a paint off the response cannot drift from what the table holds. */
export async function chatUpdateMemory(
  id: number,
  body: string,
): Promise<ChatMemoryRow> {
  return invoke<ChatMemoryRow>("chat_update_memory", { id, body });
}

/** Forget one memory, answering whether there WAS one to forget.
 *
 *  `false` is an ANSWER and not a rejection: the Rust side cannot distinguish "never
 *  existed" from "belongs to another scope" on purpose, so a row a second window
 *  already removed deletes quietly here instead of painting red. The caller still
 *  re-reads off the `Ok` rather than trusting its own list. */
export async function chatDeleteMemory(id: number): Promise<boolean> {
  return invoke<boolean>("chat_delete_memory", { id });
}

/** Forget EVERY memory of this installation's Chat workspace, answering how many
 *  went.
 *
 *  No payload, and the count is the Rust verb's own ROWS REMOVED rather than rows
 *  seen beforehand — so a concurrent clear cannot report a number this click did not
 *  cause. Unrecoverable, which is why the panel puts a confirm dialog in front of
 *  this call rather than a second click. */
export async function chatClearMemories(): Promise<number> {
  return invoke<number>("chat_clear_memories");
}
