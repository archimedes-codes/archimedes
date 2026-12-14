//! The advertised-surface half: the eighteen specs' NAMES, their parameter blocks,
//! and the two invariants that make the composed advertised set provable from this
//! side.
//!
//! The crate owns the census that spans both halves
//! (`the_composed_advertised_set_is_exactly_the_twenty_six_names`); what these
//! assertions own is the desktop's contribution to it, which the crate cannot see.
//!
//! # Why three function names below still carry historical counts
//!
//! `host_tool_specs_are_exactly_the_nine_host_verbs_in_order`,
//! `the_nine_host_specs_are_disjoint_from_the_engine_advertised_set` and
//! `the_composed_advertised_set_is_the_twenty_six_names_plus_the_two_this_repo_wrote`
//! carry the counts the surface had when each was written. They are NOT renamed, on
//! purpose: four durable docs (`docs/decisions/0123`, `docs/decisions/0126`,
//! `docs/features/session-ready-marker.md`, `docs/features/mcp-known-gaps.md`) cite
//! them by name, and two of those are DATED READINGS whose own prose forbids rewriting
//! a figure that was true at the tree it names. A rename would make those citations
//! name a symbol that never existed where they say it did — a worse artifact than a
//! stale name. Every count in PROSE and in every assertion MESSAGE here is current
//! (eighteen host verbs, 37 composed); only the three identifiers are historical.

use std::collections::HashSet;

use crate::agent::harness::tool_specs;
use crate::agent::host_tools::host_tool_specs;

/// The eighteen host verbs: the seven that sat in 0.7.0's `tool_specs()`, then the
/// two this repo wrote before Mail Mode (`mark_done`, `specstream_search`), then the
/// eight Mail Mode verbs — six draft-only Mail verbs (ADR 0131) and two Tier-2 Space
/// context/link verbs (ADR 0132) — then `tag_task`.
///
/// Spelled as a literal ON PURPOSE. Deriving the expected set from
/// `host_tool_specs()` would make the assertion tautological — it could only fail by
/// the two sides agreeing on the same wrong thing. A drop here is what ADR 0102's
/// 26-name census catches crate-side, and this is the desktop-side half of that.
const HOST_TOOL_NAMES: [&str; 18] = [
    "list_board",
    "get_task",
    "create_task",
    "edit_task",
    "move_task",
    "get_artifact",
    "write_artifact",
    "mark_done",
    "specstream_search",
    "list_mailboxes",
    "search_mail",
    "get_conversation",
    "get_message_attachment",
    "save_mail_draft",
    "organize_mail",
    "list_spaces_context",
    "link_mail_to_space",
    "tag_task",
];

#[test]
fn host_tool_specs_are_exactly_the_nine_host_verbs_in_order() {
    let names: Vec<String> = host_tool_specs().into_iter().map(|s| s.name).collect();
    assert_eq!(
        names,
        HOST_TOOL_NAMES
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
        "the desktop contributes EXACTLY these eighteen specs — the seven of ADR 0102 \
         in 0.7.0's order, then the two this repo wrote (`mark_done`, then \
         `specstream_search`), then the eight Mail Mode verbs of ADR 0131 / ADR 0132, \
         then `tag_task` — \
         because a drop here is a tool advertised to no one, an addition is a host \
         tool beyond the eighteen this repo has grounds for, and a \
         REORDER of the first seven moves the `<tools>` section a 0.7.0 Session was \
         advertised. The eleven this repo wrote APPEND: none moves a 0.7.0 name."
    );
}

#[test]
fn the_nine_host_specs_are_disjoint_from_the_engine_advertised_set() {
    // The disjointness half of ADR 0102 §2.2's census, from this side: if the crate
    // ever re-adds one of these to `tool_specs()`, the composed set advertises it
    // TWICE and the model sees one tool with two descriptions.
    let engine: HashSet<String> = tool_specs().into_iter().map(|s| s.name).collect();
    for name in HOST_TOOL_NAMES {
        assert!(
            !engine.contains(name),
            "`{name}` is in the engine's `tool_specs()` AND in the desktop's host \
             specs — the composed advertised set would carry it twice. F3 moved the \
             seven here, `mark_done` was never the crate's, and `specstream_search` is \
             NEW precisely because the crate already advertises `web_search` — \
             `host_entries` DROPS a host spec on a colliding name, so a host provider \
             spelled `web_search` would be advertised to no one. The same holds for \
             every Mail Mode verb: none of the eighteen may be in both.",
        );
    }
    assert_eq!(
        engine.len(),
        19,
        "the engine advertises 19 built-ins since F3 (26 minus the seven board verbs) \
         — a different number means the crate's half of the surface moved again, and \
         this commit's claim that the MODEL sees the same 26 names it saw at 0.7.0 \
         needs re-verifying"
    );
}

#[test]
fn the_composed_advertised_set_is_the_twenty_six_names_plus_the_two_this_repo_wrote() {
    // The invariant ADR 0102 makes the whole refactor safe: SAME NAMES TO THE MODEL,
    // different owners underneath — COMPOSED the way the engine composes it,
    // `builtins() ++ host_entries(env.host_tools)`. The eleven verbs this repo wrote
    // are then the DELIBERATE additions to that set, which is why they sit at the END
    // of this list rather than being folded into the 26. That placement is the
    // mechanism of the assertion, and it is what survives the tail growing from one
    // addition to eleven: a name the CRATE added would land inside the 26-name block
    // and break the equality there, while a desktop verb shows up only at the tail,
    // where the length pin below counts it. So the test still tells apart the two
    // things it was written to tell apart — "the seven owners moved and the 0.7.0
    // surface is intact" from "the surface changed" — and it still does it with ONE
    // list, because the tail is exactly as long as the number of additions this repo
    // has argued for. A verb that
    // quietly appeared in the MIDDLE reddens the sorted list, and a twelfth tail name
    // nobody argued for reddens the length; neither half can satisfy the other.
    let mut names: Vec<String> = tool_specs().into_iter().map(|s| s.name).collect();
    names.extend(host_tool_specs().into_iter().map(|s| s.name));
    let mut sorted = names.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(
        sorted,
        [
            "ask",
            "bash",
            "codemode",
            "create_task",
            "edit",
            "edit_task",
            "fetch_content",
            "find",
            "get_artifact",
            "get_conversation",
            "get_message_attachment",
            "get_search_content",
            "get_task",
            "grep",
            "link_mail_to_space",
            "list_agents",
            "list_board",
            "list_mailboxes",
            "list_skills",
            "list_spaces_context",
            "ls",
            "manage_todo_list",
            "mark_done",
            "mcp",
            "move_task",
            "organize_mail",
            "read",
            "read_skill",
            "save_mail_draft",
            "search_mail",
            "specstream_search",
            "subagent",
            "sudo_exec",
            "tag_task",
            "web_search",
            "write",
            "write_artifact",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>(),
        "the composed set must be EXACTLY the 26 names a Session was advertised at \
         0.7.0 PLUS the eleven verbs this repo wrote (`mark_done`, `specstream_search`, \
         the six draft-only Mail host tools, the two Tier-2 Space context/link \
         verbs, and `tag_task`). \
         Those 26 were MEASURED off `archimedes-codes-harness` 0.7.0's `tool_specs()` (26 \
         names), not copied from the parent doc — which enumerates a \
         `dispatch_subagent` that is not a production spec there and omits `ls`, which \
         is. `sorted` is deduped, so a name in BOTH halves collapses and shows up as a \
         MISSING name rather than a duplicate — the count and the contents together pin \
         both. `web_search` is one of the 26 and stays the CRATE's: the desktop's Search \
         verb is named `specstream_search` BECAUSE `host_entries` drops a host spec \
         whose name `tool_specs()` already carries."
    );
    assert_eq!(
        names.len(),
        37,
        "and 37 WITHOUT dedup — the 26 unchanged names plus the eleven this repo wrote \
         (`mark_done`, `specstream_search`, the six draft-only Mail verbs, the two \
         Tier-2 Space context/link verbs, and `tag_task`), and no name in both halves"
    );
}

#[test]
fn no_host_tool_spec_names_read_or_subagent() {
    // 0.7.0 enforced this from inside the crate
    // (`no_task_tool_description_names_read_or_subagent`); that test is deleted with
    // the specs, so without this one the ban dies silently and the Windows-leg
    // substring assertion in `worker_e2e.rs` starts passing while proving nothing.
    // Over the WHOLE spec — name, description AND the parameters JSON.
    for spec in host_tool_specs() {
        let whole = format!(
            "{} {} {}",
            spec.name,
            spec.description,
            serde_json::to_string(&spec.parameters).expect("a spec's parameters serialize")
        );
        for banned in ["read", "subagent"] {
            assert!(
                !whole.contains(banned),
                "the `{}` spec contains the substring `{banned}`, which makes \
                 worker_e2e's `!tools_section.contains(\"{banned}\")` assertion pass \
                 while proving nothing — a silent CI weakening that only shows on the \
                 Windows leg. Whole spec: {whole}",
                spec.name,
            );
        }
    }
}

#[test]
fn every_host_tool_spec_advertises_the_keys_its_executor_reads() {
    // A spec that advertises a key the executor never reads (or omits one it
    // requires) is a tool whose documented interface and behaviour disagree. The key
    // sets below are the ones `exec/board.rs` and `exec/session.rs` actually call
    // `req_str`/`opt_str` on, plus the two `exec/search.rs` reaches its own readers
    // for; the `required` arrays are what the model is told it must send.
    let cases: &[(&str, &[&str], &[&str])] = &[
        ("list_board", &["space_path"], &["space_path"]),
        ("get_task", &["task_id"], &["task_id"]),
        (
            "create_task",
            &["space_path", "title", "body", "stage_slug"],
            &["space_path", "title"],
        ),
        (
            "edit_task",
            &["task_id", "title", "body", "spec_path"],
            &["task_id"],
        ),
        (
            "move_task",
            &["space_path", "task_id", "to_stage"],
            &["space_path", "task_id", "to_stage"],
        ),
        ("get_artifact", &["task_id", "key"], &["task_id", "key"]),
        (
            "write_artifact",
            &["task_id", "key", "markdown"],
            &["task_id", "key", "markdown"],
        ),
        // The one verb whose SUBJECT is the frame's origin id rather than a value in
        // `params`, which is why it advertises exactly ONE key and why that key is not
        // an id. `exec/session.rs` calls `opt_str` on `outcome` and on NOTHING else —
        // no `req_str`, no `session_id`, no `task_id`, no `space_path` — and this row is
        // the pin that keeps it to one: a second advertised key on this verb is either a
        // spoofable subject or an advertised parameter with no reader, and this table
        // exists to catch both. `required` stays empty because the parameter is optional
        // by design — omitting it takes the head edge, which is every seeded board.
        ("mark_done", &["outcome"], &[] as &[&str]),
        // The Search verb, and the only host verb whose parameter is not a board id.
        // `exec/search.rs` calls `req_str` on `query` and NOTHING else, and reaches
        // `num_results` through its own clamped integer reader — a number is not a
        // string, so `opt_str` is the wrong helper and the clamp is the reason `0` can
        // never leave this process. `query` is OUR public name; the vendor's field is
        // `q`, and the mapping lives in the executor, not on the wire the model sees.
        ("specstream_search", &["query", "num_results"], &["query"]),
        ("list_mailboxes", &["account_id"], &[] as &[&str]),
        (
            "search_mail",
            &[
                "query",
                "account_id",
                "mailbox_id",
                "unseen_only",
                "remote",
                "limit",
            ],
            &["query"],
        ),
        (
            "get_conversation",
            &["conversation_id", "account_id"],
            &["conversation_id"],
        ),
        (
            "get_message_attachment",
            &["account_id", "blob_id", "name", "max_bytes"],
            &["account_id", "blob_id", "name"],
        ),
        (
            "save_mail_draft",
            &[
                "account_id",
                "to",
                "subject",
                "text_body",
                "cc",
                "bcc",
                "in_reply_to",
                "conversation_id",
                "draft_id",
                "identity_id",
            ],
            &["account_id", "to", "subject", "text_body"],
        ),
        (
            "organize_mail",
            &["account_id", "message_ids", "action", "mailbox_id"],
            &["account_id", "message_ids", "action"],
        ),
        ("list_spaces_context", &["space_path"], &[] as &[&str]),
        (
            "link_mail_to_space",
            &[
                "account_id",
                "conversation_id",
                "space_path",
                "reason",
                "task_id",
            ],
            &["account_id", "conversation_id", "space_path", "reason"],
        ),
        // The board verb with a parameter that is not an id and not a card field:
        // `tags` is the raw comma-separated text `exec/board.rs` forwards WHOLE to
        // `Db::set_task_tags`, which owns the split-and-trim. `tags` is REQUIRED even
        // though an empty string is meaningful, because the clear has to be SENT —
        // an omitted `tags` is the model saying nothing, which `req_str` refuses.
        ("tag_task", &["task_id", "tags"], &["task_id", "tags"]),
    ];
    let specs = host_tool_specs();
    for (name, advertised, required) in cases {
        let spec = specs
            .iter()
            .find(|s| s.name == *name)
            .unwrap_or_else(|| panic!("no host spec named `{name}`"));
        let props = spec.parameters["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("`{name}` has no `properties` object"));
        let keys: HashSet<String> = props.keys().cloned().collect();
        let want: HashSet<String> = advertised.iter().map(|s| s.to_string()).collect();
        assert_eq!(
            keys, want,
            "`{name}` advertises a different parameter set than its executor reads"
        );
        let req: Vec<String> = spec.parameters["required"]
            .as_array()
            .unwrap_or_else(|| panic!("`{name}` has no `required` array"))
            .iter()
            .map(|v| {
                v.as_str()
                    .expect("every `required` entry is a string")
                    .to_string()
            })
            .collect();
        assert_eq!(
            req,
            required.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            "`{name}`'s `required` list is what the model is told it must send — a \
             divergence from the executor's `req_str` calls is a tool that refuses \
             the calls its own documentation invites"
        );
    }
}

#[test]
fn every_host_tool_description_and_name_is_non_empty() {
    for spec in host_tool_specs() {
        assert!(
            !spec.name.is_empty() && !spec.description.is_empty(),
            "a spec with an empty name or description is an advertised tool the \
             model cannot use"
        );
        assert_eq!(
            spec.parameters["type"], "object",
            "`{}`'s parameters must be a JSON Schema object",
            spec.name
        );
    }
}
