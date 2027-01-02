//! The EIGHTEEN host `ToolSpec`s, as the DESKTOP advertises them.
//!
//! Seven of them were `archimedes-codes-harness` 0.7.0's `harness/tool_specs.rs` entries 20–26.
//! F3 deleted them from the crate (`tool_specs()` 26 → 19) and ADR 0102 §2.3 moves the
//! advertisement to a HOST tool: a spec crosses the boundary as DATA on
//! `StartEnv::host_tools` and the ENGINE composes `builtins() ++ host_entries`. So
//! this file is where the desktop's side of that advertised surface now lives, and
//! it is the first spec text this repo has ever owned. The eighth, `mark_done`, is the
//! first spec text this repo has ever WRITTEN — it has no 0.7.0 ancestor, and the
//! byte-identity rule below therefore does not reach it. The ninth,
//! `specstream_search`, is the first whose SUBJECT IS NEITHER A CARD NOR THE CALLER:
//! it is ADR 0121's Search provider, and like `mark_done` it has no 0.7.0 ancestor, so
//! the byte-identity rule reaches neither of the last two and they APPEND.
//!
//! The remaining eight are Mail Mode: six draft-only Mail verbs (ADR 0131) and two
//! Tier-2 Space context/link verbs (ADR 0132). None has a 0.7.0 ancestor either, so
//! the byte-identity rule reaches none of them and all eight APPEND after the ninth.
//!
//! THE EIGHT ARE GONE (`specs()` now ends at `tag_task`): the email surface was
//! stripped, the Mail verbs with it. The eight still carry their ordinals here
//! because the order is the record of WHEN each was appended, and rewriting the
//! numbering would hide that; read the sentence above as history, not as a count of
//! what this file advertises.
//!
//! The eighteenth is `tag_task`, the first board verb added since `mark_done`. It has
//! no 0.7.0 ancestor, so it APPENDS after those sixteen — at the END, which is the
//! only position that keeps the rule above about the seven intact.
//!
//! The eleventh ADVERTISED spec is `remember` (ADR 0148), appended after `tag_task` by
//! the same rule: no 0.7.0 ancestor, so it moves nothing. Its ordinal in this history
//! is not its position — the eight Mail verbs sit between the two in the record above
//! and are gone from the vector, which is why the count and the ordinals in this header
//! are read together and not one in place of the other.
//!
//! # The seven texts are carried over VERBATIM, and that is a correctness rule
//!
//! ADR 0102's byte-identity rule is that the model sees ONE description per tool.
//! These strings are what 0.7.0 sent for the same seven names, so a Session that
//! existed before this commit reads the same instructions after it. Re-authoring one
//! is a prompt change wearing a refactor's clothes — it moves model behaviour
//! silently, and nothing in the Rust suite can see it. What pins the seven NAMES and
//! the shape of each `parameters` block is `super::tests::surface` — the in-crate
//! mirror of this module (`agent/tests/tool_surface.rs` does not exist and never did;
//! the citation this paragraph carried was false) — and the descriptions are pinned by
//! the rule in this paragraph and by review, not by a re-spelled literal (a second
//! copy of a string is a second owner of it).
//!
//! # HARD CONSTRAINT on every string below
//!
//! No substring `read`, no substring `subagent` — not in a description, not in a
//! parameter description, not even inside a word. Both render into the prompt's
//! `<tools>` section. The live enforcer is
//! `no_host_tool_spec_names_read_or_subagent` in `super::tests`, over the WHOLE spec
//! (name, description AND parameters) — `worker_e2e.rs` used to carry a substring
//! assertion over the whole rendered section and issue #180 F1 replaced it with an
//! ENUMERATED-NAMES assertion, because `read` and `subagent` are ENGINE tool NAMES and
//! a substring test over a section that advertises them can never be satisfied. So
//! this ban has exactly one owner in this repo and it is that in-crate test; the
//! substring form is preserved there precisely because a description carrying either
//! word makes any weaker check PASS WHILE PROVING NOTHING. Hence "fetch" / "load" /
//! "show" instead of "read". MEASURED, not inherited: `thread`, `already`, `spread`,
//! `reads` and bare `read` all contain the banned substring, and so does `ready` —
//! which is why the eighth spec below talks about a flag and a claim and never about
//! readiness. `threshold` does NOT contain it (`t-h-r-e-s`) and was never in fact
//! banned; the list this paragraph carried before `mark_done` was written included it
//! on nothing, and a ban that cannot be measured is a ban someone forgets.
//!
//! 0.7.0 enforced this from inside the crate
//! (`no_task_tool_description_names_read_or_subagent`). That test is deleted with
//! the crate's specs, so the ban would die silently — which is why the in-crate test
//! named above re-establishes it here.

use serde_json::json;

use crate::agent::harness::ToolSpec;

/// The seven board / artifact verbs IN 0.7.0's `tool_specs()` order, then the eighth,
/// the ninth, and the eight Mail Mode verbs of ADR 0131 / ADR 0132 — the last of
/// which left with the email surface, so this vector now ends at `tag_task`.
///
/// The ORDER is load-bearing for one thing only — it is the order the composed
/// advertised set puts them in, after the 19 engine specs. Keep the first seven stable
/// so a `<tools>` section diff between 0.7.0 and now is empty for those seven;
/// everything this repo wrote is NEW, so it appends and moves nothing.
pub(super) fn specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "list_board".into(),
            description: "List the task board for a space — one row per card (titles, \
                          stage slugs, artifact key names only; never content)."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "space_path": { "type": "string", "description": "The space whose board to list" }
                },
                "required": ["space_path"]
            }),
        },
        ToolSpec {
            name: "get_task".into(),
            description: "Fetch one task's full row by id.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string", "description": "The task id" }
                },
                "required": ["task_id"]
            }),
        },
        ToolSpec {
            name: "create_task".into(),
            description: "Create a task on a space's board (a space starts on its first \
                          stage)."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "space_path": { "type": "string", "description": "The space to create the task in" },
                    "title": { "type": "string", "description": "The task title" },
                    "body": { "type": "string", "description": "Optional task body (prose)" },
                    "stage_slug": { "type": "string", "description": "Optional starting stage (defaults to the space's first stage)" }
                },
                "required": ["space_path", "title"]
            }),
        },
        ToolSpec {
            name: "edit_task".into(),
            description: "Edit a task's title, body or spec path by id.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string", "description": "The task id" },
                    "title": { "type": "string", "description": "Optional new title" },
                    "body": { "type": "string", "description": "Optional new body (prose)" },
                    "spec_path": { "type": "string", "description": "Optional new spec path" }
                },
                "required": ["task_id"]
            }),
        },
        ToolSpec {
            name: "move_task".into(),
            description: "Move a task to another stage.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "space_path": { "type": "string", "description": "The space the task lives in" },
                    "task_id": { "type": "string", "description": "The task id" },
                    "to_stage": { "type": "string", "description": "The destination stage slug" }
                },
                "required": ["space_path", "task_id", "to_stage"]
            }),
        },
        ToolSpec {
            name: "get_artifact".into(),
            description: "Fetch a task's named artifact as full markdown (the board row \
                          lists key names only)."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string", "description": "The task id" },
                    "key": { "type": "string", "description": "The artifact key" }
                },
                "required": ["task_id", "key"]
            }),
        },
        ToolSpec {
            name: "write_artifact".into(),
            description: "Write a named markdown artifact for a task (upserts; refused \
                          over 256 KiB)."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string", "description": "The task id" },
                    "key": { "type": "string", "description": "The artifact key" },
                    "markdown": { "type": "string", "description": "The full markdown to store" }
                },
                "required": ["task_id", "key", "markdown"]
            }),
        },
        // The eighth, and the first spec text this repo has ever WRITTEN. Its
        // vocabulary is deliberate: every word here is one the `read`/`subagent`
        // substring ban above permits, and the flag is called a FLAG and a CLAIM
        // throughout because the obvious noun for it (`…ready`) contains the banned
        // substring. No `parameters` beyond an empty object, because the subject is
        // the calling Session and arrives on the frame — see `exec::session::mark_done`.
        ToolSpec {
            name: "mark_session_done".into(),
            description: "Flag THIS Session as done and hand it to a person. Call it when \
                          the work on this Session is finished and a human should look at \
                          it. It is also the ONLY way a card moves FORWARD on the board: \
                          the answer names the column it advanced to, or says plainly why \
                          it stayed where it was. The flag itself clears at the start of \
                          your next turn. The one argument is optional and names which \
                          transition to take when this column has more than one; leave it \
                          out to take the first."
                .into(),
            // THE VOCABULARY IS THE DIFFICULT HALF, and every value below was measured
            // against the ban at the top of this file. `needs_review` and bare `review`
            // LOOK cleared in the plan that drafted this list and are not: `review`
            // contains the substring `read` (`r-e-v-i-e-w`), so it fails the same test
            // `ready` fails. `done`/`failed`/`error`/`success`/`blocked`/`partial`/
            // `finished`/`complete`/`handoff` are the survivors, and the sentence above
            // says "transition" rather than the obvious four-letter word for a board's
            // second column for the same reason. A model that sends a value NOT in this
            // list is not refused — the head edge fires and the answer says so — because
            // an unlabelled board is the ordinary case and an invented name must not
            // stall a chain.
            parameters: json!({
                "type": "object",
                "properties": {
                    "outcome": {
                        "type": "string",
                        "enum": ["done", "failed", "error", "success", "blocked",
                                 "partial", "finished", "complete", "handoff"],
                        "description": "Which transition to take out of this column, when \
                                        more than one is wired. Omit it to take the first."
                    }
                },
                "required": []
            }),
        },
        // The NINTH, and ADR 0121's first shipping Search provider — the second HOST
        // TOOL, and the proof the mechanism is general: `mark_done`'s subject was the
        // calling Session, this one's is the live web, and neither is a card. The NAME
        // is load-bearing in a way no other name here is. It CANNOT be `web_search`,
        // because `host_entries` (`tools/exec/registry.rs`) DROPS — silently, with only
        // a `refused_host_tool_names` log — any host spec whose name `tool_specs()`
        // already carries, and `web_search` is one of the crate's 19. A verb spelled
        // that way would compile, would pass every desktop-side test that hand-builds
        // its own spec list, and would never be advertised to a model. `super::tests::
        // surface::the_nine_host_specs_are_disjoint_from_the_engine_advertised_set` is
        // the pin that keeps it that way.
        //
        // The vocabulary was written against the ban at the top of this file, and a
        // Search verb is the worst-shaped one this repo has to write for it: the
        // natural sentences are all "READ the results" / "alREADY indexed" / "a THREAT
        // of sources" — every one of them trips the live test. What is below says
        // "get back", "fetch", "show" and "refuse" instead, and `super::tests::
        // surface::no_host_tool_spec_names_read_or_subagent` scans these three strings
        // (name, description, the serialized parameters) on every run.
        //
        // `query` is OUR public name for the argument and the vendor's field is `q`;
        // the mapping lives in `super::exec::search`, so the model never learns the
        // vendor's spelling and a future provider with a different one costs no prompt.
        // `num_results` is advertised 1 to 20 and the executor ENFORCES that pair: a
        // `u64` outside it is CLAMPED, and a value `serde_json` cannot read as a `u64`
        // (a negative, a float, a non-number) is REFUSED naming the key — the model-facing
        // description stays "1 to 20" because both arms keep the advertised bound true.
        // The advertised bound and the sent bound are one decision in one file, because
        // a vendor whose own bounds are 1..100 (GET) or unstated (POST body) is not a
        // bound this tool should forward a model's typo into.
        ToolSpec {
            name: "specstream_search".into(),
            description: "Ask SpecStream for live web results and get back ranked sources \
                          with a title, url, and snippet for each. Needs a SpecStream API \
                          key configured in Settings; without one the call refuses with a \
                          message saying so."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "What to look for on the live web" },
                    "num_results": { "type": "integer", "description": "How many sources to return, 1 to 20" }
                },
                "required": ["query"]
            }),
        },
        // The first board verb since `mark_done` to have a
        // parameter the model has to SPELL rather than pick. Its subject is a card's
        // tag set, which is not a field the card can hold one of — a set is
        // replaceable as a unit, so this verb can CLEAR (an empty `tags` string) where
        // `edit_task` refuses every clear; see `exec::board::tag_task`.
        //
        // `tags` is a STRING and not an array on purpose: every model-written card
        // field today is a string, there is no array-valued wire precedent on a board
        // verb, and the raw text goes to `Db::set_task_tags` WHOLE — storage owns the
        // split-and-trim, because this verb and the Tauri command are two doors to one
        // cell and a per-caller trim is how they drift into writing "a, b" for "a,b".
        //
        // The vocabulary obeys the substring ban above, and the obvious phrasing for
        // the replace semantics is a TRAP: "replacing any it already has" is what this
        // comment first said, and `already` contains `read` (a-l-**read**-y) — one of
        // the measured traps the ban's own paragraph in this file's header names. So
        // the shipped wording drops the word rather than the meaning, and "whatever"
        // and "tags" are spelled here because they are clean where "ready", "thread"
        // and "spread" are not.
        ToolSpec {
            name: "tag_task".into(),
            description: "Set the tags on a task card by id, replacing whatever tags it has."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string", "description": "The task id" },
                    "tags": { "type": "string", "description": "Comma-separated lowercase tags, e.g. \"auth,bug\"" }
                },
                "required": ["task_id", "tags"]
            }),
        },
        // THE ELEVENTH, and the first whose subject is NEITHER a card NOR the caller
        // NOR the web: the Chat tenant's own memory (`chat_memories`, ADR 0148). It
        // appends for the same reason the three above do — it has no 0.7.0 ancestor,
        // so nothing about the first seven moves.
        //
        // The SCOPE IS NOT A PARAMETER, and that is the whole design of this spec.
        // There is no `workspace_key` in `properties`, so a model cannot name the
        // store it writes into: `exec::memories::remember` takes the key from the
        // `HostToolContext` the Supervisor built (`agent/session/host_dispatch.rs`
        // resolves `chat_workspace_cwd_keys()[0]`, the canonical spelling), never out
        // of `params`. `surface::every_host_tool_spec_advertises_the_keys_its_executor_
        // reads` is the pin on the parameter set, and the tenant boundary test in
        // `super::tests::memories` is the pin on the frame: a context with no key
        // refuses, which is what makes "a non-Chat tenant cannot write" reviewable.
        //
        // The vocabulary is the ban's at the top of this file, and the check is over
        // the JOINED string rather than these source lines, because a `\` continuation
        // joins with NO space and a wrap can therefore create a substring no single
        // line shows. Verified at the commit that added this: no `read`, no
        // `subagent` in the name, the description, or the parameters — and `remember`
        // is clean where the measured traps (`thread`, `already`, `spread`, `reads`,
        // `ready`, `review`) are not. "durable", "standing", "future", "injected",
        // "conversation" are the words that had to be spelled deliberately.
        ToolSpec {
            name: "remember".into(),
            description: "Store one durable fact about this person in Chat memory. It is \
                          injected into every future Chat session's prompt, newest first, \
                          and the person can see, edit and delete it from Settings. Use it \
                          for a standing preference or a correction worth keeping, not for \
                          the content of this conversation."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "fact": { "type": "string", "description": "One short sentence, stated as a fact about the person or their standing preference. Max 256 bytes." }
                },
                "required": ["fact"]
            }),
        },
        // ── The five session-context verbs (ADR: session context and worktree
        // tools). Their subject is the CALLING Session, so the frame identity —
        // never a session id in `params` — is the subject. The vocabulary obeys
        // the substring ban at the top of this file: "fetch"/"load"/"show"
        // instead of the banned substrings. These specs APPEND after `remember`;
        // none moves a 0.7.0 name or an earlier appended name.
        ToolSpec {
            name: "change_session_directory".into(),
            description: "Set this Session's metadata-only context directory for the Git \
                          sidebar. This never changes the shell execution directory, \
                          sessions.cwd, the ACP process cwd, or the shell cwd. Worktree \
                          operations use the Session repository from sessions.cwd."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "cwd": { "type": "string", "description": "The absolute context directory path to persist for this Session" }
                },
                "required": ["cwd"]
            }),
        },
        ToolSpec {
            name: "create_session_worktree".into(),
            description: "Create or reuse a Git worktree for this Session's repository from \
                          sessions.cwd, not the context-directory override, under the app-managed \
                          worktree root. Updates this Session's metadata-only context directory \
                          for the Git sidebar to the worktree path; the shell execution directory \
                          and sessions.cwd stay unchanged."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "One safe portable worktree name (letters, digits, dot, dash, underscore)" },
                    "branch": { "type": "string", "description": "A short local Git branch name for the worktree" }
                },
                "required": ["name", "branch"]
            }),
        },
        ToolSpec {
            name: "list_session_worktrees".into(),
            description: "List the actual Git worktrees of the Session repository from \
                          sessions.cwd, not the context-directory override. Each entry has its \
                          path, optional branch, and detached state."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {},
                "required": []
            }),
        },
        ToolSpec {
            name: "get_session_history".into(),
            description: "Fetch a bounded page of ONE target session's transcript, restricted \
                          to the caller's Space — rows in ascending transcript order with a \
                          next cursor. Hidden, narrowed, child, and different-Space targets \
                          are refused."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "session_id": { "type": "string", "description": "The TARGET session id whose transcript to load (required)" },
                    "limit": { "type": "integer", "description": "How many rows to return, 1 to 100 (default 50; unbounded pulls are refused)" },
                    "before_id": { "type": "integer", "description": "Optional transcript id cursor: return rows before this id" },
                    "end": { "type": "integer", "description": "Alias for before_id" },
                    "before": { "type": "integer", "description": "Alias for before_id" },
                    "start": { "type": "integer", "description": "Optional zero-based forward window offset; cannot be combined with before_id/end/before or tail" },
                    "offset": { "type": "integer", "description": "Alias for start" },
                    "tail": { "type": "integer", "description": "Optional: return the last N rows (newest page)" }
                },
                "required": ["session_id"]
            }),
        },
        ToolSpec {
            name: "save_session".into(),
            description: "Save this Session: promote the calling Space Scratchpad into a normal \
                          persistent listed Session, preserving its transcript and live runtime. \
                          Refuses Chat Scratchpad callers and sessions that are not a Space \
                          Scratchpad."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {},
                "required": []
            }),
        },
    ]
}
