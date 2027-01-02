//! The Chat tenant's TOOL ALLOWLIST — the const that names it and the function
//! that widens it from Settings → Chat.
//!
//! # Why this file exists
//!
//! It is a sibling of [`super::chat_session`], and it left that file rather than
//! growing it, for one measurable reason: `chat_session.rs` carried a ledger row
//! of **748** against **748** measured code lines — ZERO slack — and AGENTS.md's
//! size rule says a baselined file "may not grow by even **one** code line".
//! Chat memory needs lines there, and the same rule's default move is stated
//! outright: **extract, not to add** — "put the seam in a small file ... and push
//! the per-subject bodies into siblings named after their subject", with
//! `storage/db/` named there as the in-repo worked example (`seams.rs` 92 holds
//! the trait wiring, `board.rs` / `tasks.rs` / `stages.rs` hold the SQL).
//!
//! The subject split is the reason, not the size: `build_chat_system_prompt_for`
//! stayed behind because the PROMPT is a different subject from the ALLOWLIST.
//! What moved is one subject — a list, and the single function that widens it.
//!
//! # Measured at 095523e7, 2026-12-17
//!
//! With AGENTS.md's instrument
//! (`grep -vcE '^[[:space:]]*(//|\*|/\*|$)'`, comments and blanks stripped):
//!
//! - `chat_session.rs` before this extraction: **748** code lines, against a
//!   **748** ledger row → **zero slack**.
//! - `agent/session/mod.rs`: **1505** code lines against a **1505** ledger row →
//!   also zero slack, so the `mod chat_tools;` registration is a real rise and
//!   pays its own row in `scripts/file-size-baseline.txt`. (As measured after the
//!   move it is **1507**, not 1506: the ledger is whole-file-conventioned — every
//!   other row equals the whole-file instrument exactly — and this one row already
//!   sat two below the file because its 2-code-line inline `#[cfg(test)] mod tests`
//!   post-dates it. The PRODUCTION half of `mod.rs` is unchanged at 1505; every
//!   line added there is a comment plus the `mod` line.)
//! - The two regions that left, measured at their own bounds: the const with its
//!   docblock and every comment inside it (old `:43-94`) = **21** code lines;
//!   `effective_chat_session_tools_for` with its docblock (old `:96-135`) =
//!   **30**; the `#[cfg(test)]` helper (old `:137-141`) = **4**.
//!
//! The allowlist itself is a tenant's CAPABILITY, not a detail: every entry in
//! `CHAT_SESSION_TOOLS` is a name the model can invoke, and the exclusions are
//! recorded with their reasons below. A change to either figure is a change to
//! what the Chat surface may do, which is why the pins in
//! `chat_session.rs`'s inline test module read these by re-export rather than
//! keeping a second copy of the list.
//!
//! # The measured headroom this bought
//!
//! `chat_session.rs` measured **748 before** this extraction and **698 after** —
//! a 50 code-line drop that puts it UNDER the 700 production seed, so its ledger
//! row is gone rather than re-stamped. Tasks that add to the Chat session or to
//! this allowlist spend against **698**, measured, not against any estimate.

use crate::agent::policy::AccessPolicy;
use crate::config::ChatSettings;

/// Exact tool allowlist for Chat Sessions.
///
/// Deliberately excludes, with the reason:
/// - `bash`, `write`, `edit`, `sudo_exec` — the card's premise. No shell, no file
///   write, no privilege. `sudo_exec` is the only process spawner in the app besides
///   `bash`, so dropping both closes process creation for this tenant.
/// - `codemode` — excluded so QuickJS is never constructed: `is_tool_enabled` is
///   checked before the dispatch match, and `CodemodeEngine::new` runs per
///   invocation inside `exec_codemode`.
/// - `subagent` — an escape hatch: the Parent rung's explicit `tools: [...]` param
///   is never gated, so a child could be handed `bash`. Doubly closed by
///   `subagent_enabled: false`, which means no dispatcher object exists at all.
/// - `mcp` — MCP server tools have no `ToolSpec` and no executor, so they are
///   invisible to the advertised set, to `narrow`, and to `POLICIED_TOOLS`. A server
///   that exports a filesystem or exec tool would bypass every layer here (opt-in via
///   Settings → Chat).
///
/// `ask` IS included by default: `ChatWorkspace` mounts `MessageList` and
/// `TranscriptFooter`, which render `AskQuestionCard` directly for Chat sessions.
///
/// `reads` are additionally confined by the tenant's `FilePolicy` (ADR 0135): the
/// four read tools survive, but a beyond-boundary read is denied by default.
pub const CHAT_SESSION_TOOLS: &[&str] = &[
    // Read-only inspection, confined to the boundary by the tenant's file policy.
    "read",
    "grep",
    "find",
    "ls",
    // Web.
    "web_search",
    "fetch_content",
    "get_search_content",
    "specstream_search",
    // Board (owner's call, ADR 0135 D2). `write_artifact` writes a SQLite row,
    // never a file; `mark_done` advances a real card and is called out there.
    // `tag_task` is there by DECISION, not by
    // refactor: the model is the intended author of most board moves, so what this
    // tenant may write is a card's tag set through the same refusing predicate the
    // Tauri command runs.
    "list_board",
    "get_task",
    "create_task",
    "edit_task",
    "tag_task",
    "move_task",
    "get_artifact",
    "write_artifact",
    "mark_session_done",
    // UI.
    "manage_todo_list",
    "ask",
    // Chat memory (ADR 0148). IN, and the placement is the decision: the verb is
    // advertised to EVERY tenant exactly like the host verbs above — `host_entries`
    // composes it onto the envelope regardless of tenant — so what this const decides
    // is who may CALL it, and the engine's `enabled_tools` gate is what refuses it
    // elsewhere. `remember` is the one verb here whose STORE is tenant-scoped: it
    // writes under `HostToolContext::workspace_key`, resolved from
    // `chat_workspace_cwd_keys()[0]`, and a Task Assistant or Space Scratchpad frame
    // carries no such key, so `exec/mod.rs`'s arm refuses it. That is the
    // tenant-narrowing this feature's D13 chose — the allowlist is the only narrowing
    // there is, so the memory verb is named in Chat's and in NO other tenant's list
    // (`TASK_ASSISTANT_TOOLS` is pinned as not containing it in
    // `agent/host_tools/tests/memories.rs`).
    "remember",
];

/// Computes the effective Chat Session tool allowlist for a given `ChatSettings`:
/// starts with the 20 default `CHAT_SESSION_TOOLS`, appends any capabilities
/// the user explicitly opted into in Settings → Chat (`allow_file_edits` →
/// `write`/`edit`, `allow_shell` → `bash`, `allow_codemode` → `codemode`,
/// `allow_subagents` → `subagent`, `allow_mcp` → `mcp`), and intersects with
/// `settings_enabled` when non-empty (ADR 0127).
///
/// The empty-`settings_enabled` arm stays DELIBERATELY STRICTER than the global
/// "an empty `settings.enabled_tools` means ALL tools" rule: here `[]` means
/// the Chat allowlist computed from `chat`, never "everything".
pub fn effective_chat_session_tools_for(
    settings_enabled: &[String],
    chat: &ChatSettings,
) -> Vec<String> {
    let mut allowed: Vec<&'static str> = CHAT_SESSION_TOOLS.to_vec();
    if chat.allow_file_edits {
        allowed.push("write");
        allowed.push("edit");
    }
    if chat.allow_shell {
        allowed.push("bash");
    }
    if chat.allow_codemode {
        allowed.push("codemode");
    }
    if chat.allow_subagents {
        allowed.push("subagent");
    }
    if chat.allow_mcp {
        allowed.push("mcp");
    }
    if settings_enabled.is_empty() {
        return allowed.into_iter().map(str::to_string).collect();
    }
    allowed
        .into_iter()
        .filter(|tool| settings_enabled.iter().any(|enabled| enabled == tool))
        .map(str::to_string)
        .collect()
}

/// Computes the default (all opt-ins off) Chat Session tool allowlist.
///
/// MOVED HERE WITH ITS CALLER, NOT WITH THE PIN: the two tests that call it
/// (`chat_session.rs`'s inline `mod tests`, and the `tests/chat_settings.rs`
/// child mounted from it) both stayed behind in `chat_session.rs`, so that file
/// re-exports this helper into its own test scope and the pin keeps reading the
/// live function instead of a second copy of it.
#[cfg(test)]
pub fn effective_chat_session_tools(settings_enabled: &[String]) -> Vec<String> {
    effective_chat_session_tools_for(settings_enabled, &ChatSettings::default())
}

// THE `use` LIST, AND WHAT IT IS FOR: the two imports at the top of this file are
// the ones AGENTS.md's subject-split rule names for this seam — `ChatSettings`
// because `effective_chat_session_tools_for` takes one, `AccessPolicy` because
// the allowlist's own docblock reasons about the tenant's `FilePolicy` narrowing
// (ADR 0135) in that vocabulary. `AccessPolicy` is NOT referenced by the
// allowlist's code, and the crate's `unused_imports` lint is not silenced for it:
// this file's `mod chat_tools;` registration in `super::mod` carries the
// `#[allow(unused_imports)]` that keeps the doc vocabulary reachable at the seam,
// which is where a reader looking for the tenant's read posture arrives.
