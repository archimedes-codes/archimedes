//! The `remember` verb's cases — the mirror child of `exec/memories.rs` (ADR 0113),
//! and the tenant-boundary test for the Chat memory store (ADR 0148).
//!
//! WHY ITS OWN FILE RATHER THAN MORE OF [`verbs`]: `verbs.rs`'s own header says it is
//! the seven board verbs and the Session verb, and its figure is measured against the
//! test class's 1,000 gate, so a new subject gets its own mirror the way
//! `specstream_search` got [`search`] and `tag_task` got [`tags`].
//!
//! # THE FIXTURE IS [`verbs::seeded`] AND THE SENTENCE READER IS [`verbs::text_of`]
//!
//! Reused, not copied: a second copy of either is a second owner of "what a seeded
//! thing is" and of "what the model actually sees". `seeded` is what it already is — a
//! temp `ScratchDir` and a `Db::open`ed `Db` — and what these cases use it for is the
//! DATABASE, never the board: a memory belongs to a workspace key, not to a card, so
//! no case below reads a task row and the card `seeded` makes is a tenant of the
//! fixture nobody visits. That is deliberate rather than tidy — a second four-line db
//! fixture to save one unused row would be a second owner, which is the failure this
//! file's own reuse rule exists to prevent.
//!
//! # THE SCOPE IS AN ARGUMENT HERE, AND NOT A PARAMETER — which is the whole point
//!
//! [`run`] builds its own `HostToolContext` with `workspace_key: None`, because its
//! shape is "a `Db` and a frame" and a frame from a Supervisor with no Chat workspace
//! cannot resolve a scope. So the cases whose SUBJECT IS THE WRITE go through
//! [`run_with_ctx`] with a context that carries a key — the same entry
//! `agent/session/host_dispatch.rs` calls in production, and the reason the tenant
//! boundary is assertable from this side at all.
//!
//! THE CASE THAT MUST NOT BE DROPPED is
//! [`remember_refuses_a_frame_with_no_workspace_key_and_writes_nothing`]: a `None` key
//! is the non-Chat tenant (a Task Assistant or Space Scratchpad Session, or a
//! Supervisor whose data dir was never wired), and that case is what makes "a non-Chat
//! tenant cannot write a memory" a reviewable claim rather than a sentence in a
//! docblock. It walks the SAME door a real model call walks, because a refusal reachable
//! only through a private context builder would prove nothing.

use serde_json::json;

use super::verbs::seeded;
use super::verbs::text_of;
use crate::agent::host_tools::{run, run_with_ctx, HostToolContext};

const KEY: &str = "/chat-workspace-canonical";
const OTHER_KEY: &str = "/another-chat-workspace";

/// A context carrying `workspace_key` — the shape `host_dispatch.rs` builds for a Chat
/// frame, with the frame's origin identity and child flag passed the way that arm
/// passes them.
fn scoped(db: &std::sync::Arc<crate::storage::Db>, workspace_key: &str) -> HostToolContext {
    HostToolContext {
        db: db.clone(),
        workspace_key: Some(workspace_key.to_string()),
    }
}

/// `remember` over the production entry point, with a Chat scope on the context.
async fn remember_in(
    db: &std::sync::Arc<crate::storage::Db>,
    workspace_key: &str,
    params: serde_json::Value,
) -> Result<crate::agent::tools::ToolResult, String> {
    run_with_ctx(
        &scoped(db, workspace_key),
        Some("chat-session"),
        false,
        "remember",
        params,
    )
    .await
}

/// THE HAPPY PATH: the fact lands under the THREADED key, and the answer is storage's
/// count rather than an echo of the payload.
///
/// Three claims in one case, because they are one fact from three sides. The `Db` read
/// proves the verb wrote where the digest reads (a row anywhere else in the file would
/// satisfy a looser check); the text proves the answer carries the scope's count and
/// the cap; and `details` being `None` is the shape rule — a payload the model just
/// sent, echoed back into a UI envelope, is what moves the frozen 40-key producer tuple
/// in `src/lib/toolDetailsRegistry.test.ts`.
#[tokio::test]
async fn remember_writes_the_fact_under_the_threaded_workspace_key() {
    let (_dir, db, _task_id) = seeded("ht-mem-write-");

    let result = remember_in(&db, KEY, json!({ "fact": "the deploy key lives in 1Password" }))
        .await
        .expect("remember over the host-tool path");

    let rows = db.list_chat_memories(KEY).expect("list_chat_memories");
    assert_eq!(rows.len(), 1, "exactly one row under the threaded key, got {rows:?}");
    assert_eq!(
        rows[0].body, "the deploy key lives in 1Password",
        "and its body is the fact the model sent, verbatim — the verb stores what it \
         was given and truncates nothing"
    );

    // THE MODEL-FACING SENTENCE, with `M` spelled from storage's own cap rather than as
    // a literal, so this test follows the figure instead of owning a second copy.
    assert_eq!(
        text_of(&result),
        format!("remembered (1 of {} memories stored)", crate::storage::Db::MAX_CHAT_MEMORIES),
        "the answer carries the scope's count and the cap, which is the only honest way \
         to say `remembered` when the three caps do not compose"
    );
    assert_eq!(
        result.details, None,
        "NO `details` key: the payload is one the model just sent, and a key added here \
         moves the frozen producer tuple in `src/lib/toolDetailsRegistry.test.ts` — \
         `write_artifact` answers with meta and no echo for exactly this reason"
    );

    // THE SCOPE IS THE ARGUMENT, NOT A PARAMETER: the same table under another key is
    // empty, which is the tenant boundary the digest read depends on.
    assert!(
        db.list_chat_memories(OTHER_KEY)
            .expect("list_chat_memories")
            .is_empty(),
        "another workspace sees nothing — a memory belongs to one scope and not to the \
         table"
    );
}

/// A missing or empty `fact` is refused BY NAME, and nothing was written.
///
/// `req_str`, never `opt_str`: an omitted `fact` is the model saying nothing, and a
/// memory with no body is a line the digest would render empty. The two refusals below
/// are `exec`'s own `missing(key)` sentence, which names the key so a model that sent
/// `facts` can fix it, and storage's own "the body is empty" — the third shape, a
/// present-but-blank body that clears to nothing.
#[tokio::test]
async fn remember_refuses_an_empty_or_missing_fact_and_writes_nothing() {
    let (_dir, db, _task_id) = seeded("ht-mem-empty-");

    let missing = remember_in(&db, KEY, json!({}))
        .await
        .expect_err("an omitted `fact` must be refused");
    assert!(
        missing.contains("fact"),
        "the refusal names the key the model has to send, got {missing:?}"
    );

    for params in [json!({ "fact": "" }), json!({ "fact": "   " })] {
        let err = remember_in(&db, KEY, params.clone())
            .await
            .expect_err("a blank or whitespace-only body must be refused");
        assert!(
            !err.is_empty(),
            "a blank body is refused with prose the model can act on, got `{params}`"
        );
    }

    assert!(
        db.list_chat_memories(KEY)
            .expect("list_chat_memories")
            .is_empty(),
        "a refusal writes nothing — `chat_memory_body` runs BEFORE the connection \
         mutex, so a blank body never reaches an INSERT"
    );
}

/// A `fact` over `Db::MAX_CHAT_MEMORY_BYTES` is refused, and nothing was written.
///
/// The cap is STORAGE's and this case proves the door INHERITS it rather than
/// pre-empting it: the refusal is `add_chat_memory`'s own sentence, which names both
/// figures (the cap and the actual length) because a refusal that only said "too
/// large" sends the model back to guess. The at-the-cap write at the end is what tells
/// an off-by-one apart from a cap.
#[tokio::test]
async fn remember_refuses_a_fact_over_the_byte_cap_and_writes_nothing() {
    let (_dir, db, _task_id) = seeded("ht-mem-cap-");

    // ONE byte over, and spelled from the constant so the case follows the figure.
    let too_long = "x".repeat(crate::storage::Db::MAX_CHAT_MEMORY_BYTES + 1);
    let err = remember_in(&db, KEY, json!({ "fact": too_long }))
        .await
        .expect_err("a body over the cap must be refused");
    assert!(
        err.contains(&crate::storage::Db::MAX_CHAT_MEMORY_BYTES.to_string())
            && err.contains(&(crate::storage::Db::MAX_CHAT_MEMORY_BYTES + 1).to_string()),
        "the refusal names BOTH the cap and the actual length, got {err:?}"
    );
    assert!(
        db.list_chat_memories(KEY)
            .expect("list_chat_memories")
            .is_empty(),
        "the refusal happens before the write, so the scope is still empty"
    );

    // AND THE BOUND IS THE BOUND, not one short of it.
    let at_cap = "x".repeat(crate::storage::Db::MAX_CHAT_MEMORY_BYTES);
    remember_in(&db, KEY, json!({ "fact": at_cap }))
        .await
        .expect("a body exactly at the cap is within it");
    assert_eq!(
        db.list_chat_memories(KEY)
            .expect("list_chat_memories")
            .len(),
        1,
        "the row at the cap survives — the refusal is `>`, not `>=`"
    );
}

/// THE TENANT BOUNDARY AT THE FRAME, and the case that makes "a non-Chat tenant cannot
/// write a memory" reviewable.
///
/// `workspace_key: None` is what a Task Assistant Session, a Space Scratchpad Session
/// or a Supervisor with no app data dir wired carries
/// (`SessionManager::chat_workspace_cwd_keys()` resolves to `None` without one), and
/// [`run`] builds exactly that context — so this walks the door a real frame walks, not
/// a private context builder. The refusal is the dispatch arm's `HostToolError::Invalid`
/// prose, which is the only sentence the frame can carry.
///
/// The `params` half is asserted beside it because the two are one decision: a
/// `workspace_key` inside model JSON is not a way in, so a model that guessed the key's
/// name has sent a string no arm reads.
#[tokio::test]
async fn remember_refuses_a_frame_with_no_workspace_key_and_writes_nothing() {
    let (_dir, db, _task_id) = seeded("ht-mem-unscoped-");

    let mut params = json!({ "fact": "a fact from a non-Chat tenant" });
    params["workspace_key"] = json!(KEY);
    let err = run(
        &db,
        Some("task-assistant-session"),
        false,
        "remember",
        params,
    )
    .await
    .expect_err("a frame with no scope must be refused even when params names one");
    assert!(
        err.contains("workspace"),
        "the refusal says WHICH scope is missing, got {err:?}"
    );

    // The explicit `None` context, through the same production entry point the arm
    // above reached.
    let err = run_with_ctx(
        &HostToolContext {
            db: db.clone(),
            workspace_key: None,
        },
        Some("space-scratchpad"),
        false,
        "remember",
        json!({ "fact": "a fact from a non-Chat tenant" }),
    )
    .await
    .expect_err("a frame with no scope must be refused");
    assert!(
        !err.is_empty(),
        "the frame's error half is prose, and it is what the model reads"
    );

    for key in [KEY, OTHER_KEY] {
        assert!(
            db.list_chat_memories(key)
                .expect("list_chat_memories")
                .is_empty(),
            "a refused write left scope `{key}` untouched — there is no default scope \
             to fall back to, which is the whole point of refusing"
        );
    }
}

/// THE ROW CAP AT THE VERB: the 21st memory evicts the OLDEST within its scope, and the
/// answer's count says so.
///
/// `Db::add_chat_memory` enforces the cap inside the same lock acquisition as the
/// insert, and storage pins that in
/// `storage/db/tests/chat_memories.rs::the_scope_never_exceeds_the_row_cap_after_any_number_of_adds`.
/// What ONLY this file can prove is that the VERB's sentence tracks the trim: a verb
/// that answered "21 of 20" would be lying, and one that read its count BEFORE the
/// insert would be off by one in the other direction.
#[tokio::test]
async fn the_verb_evicts_the_oldest_at_the_row_cap_and_says_the_true_count() {
    let (_dir, db, _task_id) = seeded("ht-mem-rowcap-");

    // FILL the scope to the cap THROUGH the verb, so the path a model walks is the path
    // under test.
    for i in 0..crate::storage::Db::MAX_CHAT_MEMORIES {
        let result = remember_in(&db, KEY, json!({ "fact": format!("memory {i:03}") }))
            .await
            .expect("every add is admitted — eviction, not refusal, is the cap");
        assert_eq!(
            text_of(&result),
            format!(
                "remembered ({} of {} memories stored)",
                i + 1,
                crate::storage::Db::MAX_CHAT_MEMORIES
            ),
            "the count grows with the scope and stops at the cap, write {i}"
        );
    }

    // ONE MORE, and the answer now says the cap rather than a number over it.
    let result = remember_in(&db, KEY, json!({ "fact": "the twenty-first memory" }))
        .await
        .expect("the cap evicts rather than refusing");
    assert_eq!(
        text_of(&result),
        format!(
            "remembered ({} of {} memories stored)",
            crate::storage::Db::MAX_CHAT_MEMORIES,
            crate::storage::Db::MAX_CHAT_MEMORIES
        ),
        "the 21st write reports the cap, never one row over it"
    );

    let rows = db.list_chat_memories(KEY).expect("list_chat_memories");
    assert_eq!(
        rows.len(),
        crate::storage::Db::MAX_CHAT_MEMORIES,
        "the scope holds the cap and not one row over it"
    );
    let bodies = rows
        .iter()
        .map(|row| row.body.as_str())
        .collect::<Vec<&str>>();
    assert_eq!(
        bodies[0], "the twenty-first memory",
        "the row just written leads the list — newest first, the digest's own order, \
         got {bodies:?}"
    );
    assert!(
        !bodies.contains(&"memory 000"),
        "the OLDEST row is what the cap evicts, in the verb's scope as in storage's"
    );
}

/// THE SPEC IS WELL-FORMED, asserted HERE as well as by the global pins.
///
/// Two halves, and both earn their place beside `surface.rs`'s own tests. The COUNT half
/// is the one a drop needs: `host_entries` DROPS a host spec whose name the engine
/// already carries, and a duplicate name inside this repo's own specs is the same silent
/// loss from the other side. The BAN half is a LOCAL copy of
/// `no_host_tool_spec_names_read_or_subagent` scoped to `remember`, so a future
/// rewording that trips the global ban reddens a message NAMING this verb instead of one
/// iterating eleven specs and printing whichever failed first.
///
/// The check is over the JOINED string and not over the source lines: a `\` continuation
/// joins with NO space, so a wrap can create `read` across a line break that no single
/// line shows. Same instrument as the global pin — name, description and the serialized
/// parameters.
#[test]
fn the_remember_spec_is_advertised_once_and_names_neither_banned_substring() {
    let specs = crate::agent::host_tools::host_tool_specs();
    let matches: Vec<&str> = specs
        .iter()
        .filter(|spec| spec.name == "remember")
        .map(|spec| spec.name.as_str())
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "exactly ONE `remember` in `host_tool_specs()`, got {matches:?} — a second one \
         is a spec no Session ever sees, because the composed registry keys on name"
    );

    let spec = specs
        .iter()
        .find(|spec| spec.name == "remember")
        .expect("the spec above");
    let whole = format!(
        "{} {} {}",
        spec.name,
        spec.description,
        serde_json::to_string(&spec.parameters).expect("a spec's parameters serialize")
    );
    for banned in ["read", "subagent"] {
        assert!(
            !whole.contains(banned),
            "the `remember` spec contains the substring `{banned}`, which reddens \
             `super::surface::no_host_tool_spec_names_read_or_subagent` and would make \
             its Windows-leg assertion pass while proving nothing. Whole spec: {whole}"
        );
    }

    // The parameter the model must send, and the one key it is NOT. The scope is not an
    // advertised parameter, so a `workspace_key` appearing here is a scope the model
    // chose — the tenant boundary this verb exists to enforce.
    assert_eq!(
        spec.parameters["required"],
        json!(["fact"]),
        "`fact` is required, and it is the only required key"
    );
    assert!(
        spec.parameters["properties"]
            .get("workspace_key")
            .is_none(),
        "the workspace key is NOT an advertised parameter — it arrives on the frame's \
         context"
    );
}

/// THE TENANT GATE: the verb is IN the Chat allowlist and OUT of every other tenant's.
///
/// `remember` is advertised to every tenant exactly like the host verbs before it —
/// `host_entries` composes it onto the envelope regardless — so what narrows it is this
/// list membership and nothing else (there is no envelope filter to get wrong). Chat's
/// list names it; the Task Assistant's does not, and neither list may gain it by
/// accident.
///
/// The other half of the plan's version of this assertion is DROPPED rather than
/// invented: there is no `MAIL_SESSION_TOOLS`, the email surface went with ADR 0145's
/// `fdbfae96`, and a symbol that does not exist cannot be pinned.
///
/// THE PATHS ARE CRATE-ROOTED ON PURPOSE: `agent/session/`'s tenant modules are
/// private, so nothing outside them can name `chat_tools` or `task_assistant` through
/// `super`, and re-exporting either into a public path to satisfy one test would widen
/// the crate's surface for the wrong reason.
#[test]
fn remember_is_in_the_chat_allowlist_and_in_no_other_tenant_s() {
    let chat = crate::agent::session::chat_tools::effective_chat_session_tools_for(
        &[],
        &crate::config::ChatSettings::default(),
    );
    assert!(
        chat.iter().any(|tool| tool == "remember"),
        "the Chat tenant's default allowlist must name `remember` — the verb's door is \
         only open where the tenant's list opens it, got {chat:?}"
    );

    let task_assistant = crate::agent::session::task_assistant::effective_task_assistant_tools(&[]);
    assert!(
        !task_assistant.iter().any(|tool| tool == "remember"),
        "the Task Assistant tenant must NOT have the verb: it has no Chat workspace key \
         to scope a memory under, so the dispatch would refuse it anyway and \
         advertising it would promise a door that does not open — got {task_assistant:?}"
    );
    assert!(
        !crate::agent::session::task_assistant::TASK_ASSISTANT_TOOLS.contains(&"remember"),
        "and it is not in the const either — the effective list is derived from it, so a \
         name in the const is a name that reaches the model"
    );
}