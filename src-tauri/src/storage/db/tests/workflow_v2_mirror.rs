//! Tests for the **stage-mirror** subject of `db` — [`super::workflow_v2_mirror`],
//! ADR 0113's same-named child.
//!
//! ## WHAT THIS CHILD OWNS
//!
//! The DERIVATION that turns `workflow_edges` back into the `stages` columns three
//! other readers still consume (`next_slugs`, `next_outcomes`, `auto`), and the
//! lazy one-time migration that goes the OTHER way, materializing edges from
//! `next_slugs` for a Space that has never had a v2 graph. The graph's own CRUD
//! verbs live in [`super::workflow_v2`] and are tested in the parent child; this
//! child asserts what the MIRROR columns say after those verbs run, because that
//! is the surface the board reads, Strict-workflow drags and card launch buttons
//! actually see.
//!
//! ## THE REPLACEMENT POLICY, PINNED HERE
//!
//! `replace_workflow_graph` is a WHOLE-document write. For a stage with no
//! outgoing v2 edges it must PRESERVE the stored mirror verbatim — an explicit
//! `[]`/`[]` configured-empty pair stays `[]`/`[]`, an unconfigured `NULL` stays
//! `NULL`, and an existing non-empty legacy destination is not cleared — and it
//! must stamp only `graph_mirrored = 1` so the lazy seed cannot resurrect a
//! transition the replacement deleted. The incremental verbs (upsert, update,
//! delete) keep their own semantics: deleting a stage's last edge clears a
//! configured-empty mirror to `NULL`, which is the state the canvas's dead-end
//! warning and `advise.rs`'s `no_next_stage` both key off. The two policies are
//! deliberately different and both are pinned here.
//!
//! ## FIXTURES
//!
//! Every test drives a real `Db` through public verbs — `set_stage_next`,
//! `reorder_stages`, `upsert_workflow_edge`, `delete_workflow_edge`,
//! `replace_workflow_graph` — and reads the mirror back through `get_board`.
//! Raw SQL appears ONLY where `StageRow` cannot answer the question: the
//! `graph_mirrored` flag, read through
//! [`super::support::raw_scalar`]. The `[]` state is never created by a raw
//! write; it is written by `set_stage_next(space, slug, &[], &[])`, the same
//! call the frontend makes. The `stage` and `edge` helpers stay local to this
//! child rather than moving into `support.rs`: their bodies are identical to the
//! copies in [`super::workflow_v2`], and the duplicates are kept local only to
//! avoid churning a sibling file during this fix. The `sequence_action` helper is
//! this child's own `WorkflowActionInput` literal, with no counterpart helper in
//! [`super::workflow_v2`]; sharing these fixtures into `support.rs` would churn
//! unrelated workflow fixtures.

use crate::storage::db::workflow_v2::{
    WorkflowActionInput, WorkflowEdgeInput, ACTION_KIND_SEQUENCE, SESSION_MODE_NEW,
};
use crate::storage::{Db, StageRow};

use super::support::{raw_scalar, seeded};

/// The one column of a `StageRow` these tests read — `next_slugs` and its two
/// companions — off the board read, which is the surface that mirrors the graph.
fn stage(db: &Db, space: &str, slug: &str) -> StageRow {
    db.get_board(space)
        .expect("get board")
        .into_iter()
        .find(|row| row.stage.slug == slug)
        .unwrap_or_else(|| panic!("no stage `{slug}`"))
        .stage
}

/// The raw `graph_mirrored` flag for one stage — the one column `StageRow` does
/// not expose. `1` means the lazy seed is retired for this Space.
fn graph_mirrored(db: &Db, space: &str, slug: &str) -> i64 {
    raw_scalar(
        db,
        &format!(
            "SELECT graph_mirrored FROM stages WHERE space_path = '{space}' AND slug = '{slug}'"
        ),
    )
}

/// ONE edge input, with the two fields that carry no information at every call
/// site — the `out` port and a `new` Session mode — filled in here rather than
/// spelled at each of them. `source_kind` is DERIVED: an id under `act_` names
/// an Action node and anything else names a Stage.
fn edge(
    id: &str,
    source_id: &str,
    target_kind: &str,
    target_id: &str,
    sort_order: i64,
    auto: bool,
    outcome: Option<&str>,
) -> WorkflowEdgeInput {
    WorkflowEdgeInput {
        id: Some(id.to_string()),
        source_kind: if source_id.starts_with("act_") {
            "action"
        } else {
            "stage"
        }
        .to_string(),
        source_id: source_id.to_string(),
        source_port: "out".to_string(),
        target_kind: target_kind.to_string(),
        target_id: target_id.to_string(),
        sort_order,
        auto,
        outcome: outcome.map(str::to_string),
        session_mode: SESSION_MODE_NEW.to_string(),
    }
}

/// A `sequence` action node, the shape a Then node has on the canvas.
fn sequence_action(id: &str, label: &str) -> WorkflowActionInput {
    WorkflowActionInput {
        id: Some(id.to_string()),
        kind: ACTION_KIND_SEQUENCE.to_string(),
        label: Some(label.to_string()),
        config_json: "{}".to_string(),
        position_x: Some(120.0),
        position_y: Some(80.0),
    }
}

/// The document-order fixture the primary regression uses: the five default
/// stages plus `archive` (seeded last) and `worktree` (created last), reordered
/// to `backlog, research, approved, doing, done, archive, worktree`.
fn document_order(db: &Db, space: &str) {
    db.create_stage(space, "worktree", "Worktree", None)
        .expect("create worktree");
    db.reorder_stages(
        space,
        &[
            "backlog".to_string(),
            "research".to_string(),
            "approved".to_string(),
            "doing".to_string(),
            "done".to_string(),
            "archive".to_string(),
            "worktree".to_string(),
        ],
    )
    .expect("reorder to document order");
}

// ── The primary regression: whole-graph replacement preserves a configured-empty
// mirror ────────────────────────────────────────────────────────────────────

/// THE PRIMARY REGRESSION. A whole-graph replacement must not convert an
/// explicitly configured-empty `[]`/`[]` mirror into an unconfigured `NULL`
/// fallback. The fixture is built entirely through public `Db` operations —
/// `set_stage_next(space, "archive", &[], &[])` writes the `[]` state exactly
/// the way the frontend's `applyWorkflowToSpace` does — and the assertion reads
/// the stored mirror immediately after `replace_workflow_graph`.
///
/// The replacement graph carries at least one stage→stage edge (`backlog ->
/// worktree`) and a `sequence` action, so the edge-bearing stages still derive
/// their mirror from the edges while the edge-less `archive` keeps its
/// configured-empty pair and the edge-less `worktree` keeps its `auto = true`
/// flag verbatim.
#[test]
fn replacement_preserves_configured_empty_mirror() {
    let (_dir, db, space) = seeded("replace-empty");
    db.get_board(&space).expect("seed default stages");
    document_order(&db, &space);

    // The frontend's explicit-empty write: archive is configured to lead NOWHERE.
    db.set_stage_next(&space, "archive", &[], &[])
        .expect("set archive next to []");
    // An edge-less stage's `auto` flag is preserved VERBATIM by a whole-graph
    // replacement too: the approved policy keeps `next_slugs`, `next_outcomes`
    // AND `auto` as the row holds them for a stage with no outgoing edges.
    // `worktree` is created by `document_order` and never configured, so its
    // mirror is NULL; set its `auto` flag through the public verb (which also
    // mirrors the flag onto any v2 edges leaving the stage — there are none
    // here) so the fixture exercises the `auto = true` arm of that preserve
    // rule without tripping the incremental `[]`→`NULL` clearing arm.
    db.set_stage_auto(&space, "worktree", true)
        .expect("set worktree auto to true");
    // Another stage carries a non-empty legacy destination, so the lazy seed has
    // something it could resurrect if the replacement failed to stamp the flag.
    db.set_stage_next(&space, "doing", &["done".to_string()], &[None])
        .expect("set doing next to done");

    let archive_before = stage(&db, &space, "archive");
    assert_eq!(
        archive_before.next_slugs.as_deref(),
        Some(&[][..]),
        "fixture: archive starts configured-empty"
    );
    let worktree_before = stage(&db, &space, "worktree");
    assert_eq!(
        worktree_before.next_slugs, None,
        "fixture: worktree starts unconfigured (NULL mirror)"
    );
    assert!(
        worktree_before.auto,
        "fixture: worktree starts with auto = true"
    );

    let replaced = db
        .replace_workflow_graph(
            &space,
            &[sequence_action("act_then", "Then")],
            &[
                edge(
                    "edg_backlog_worktree",
                    "backlog",
                    "stage",
                    "worktree",
                    0,
                    true,
                    None,
                ),
                edge(
                    "edg_then_archive",
                    "act_then",
                    "stage",
                    "archive",
                    0,
                    true,
                    None,
                ),
            ],
        )
        .expect("replace graph");
    assert_eq!(replaced.edges.len(), 2);

    // THE ASSERTION: the configured-empty pair survives the replacement.
    let archive = stage(&db, &space, "archive");
    assert_eq!(
        archive.next_slugs.as_deref(),
        Some(&[][..]),
        "a whole-graph replacement must not convert an explicit [] into a NULL \
         fallback — [] means 'configured, leads nowhere' and NULL means 'unconfigured, \
         fall through to sort_order + 1'"
    );
    assert_eq!(
        archive.next_outcomes.as_deref(),
        Some(&[][..]),
        "the positional outcomes move with the slugs and stay []"
    );
    assert_eq!(
        graph_mirrored(&db, &space, "archive"),
        1,
        "every replaced stage is stamped so the lazy seed cannot resurrect"
    );

    // An edge-less stage's auto = true survives the replacement verbatim.
    let worktree = stage(&db, &space, "worktree");
    assert_eq!(
        worktree.next_slugs, None,
        "worktree's unconfigured NULL mirror is preserved verbatim"
    );
    assert!(
        worktree.auto,
        "an edge-less stage's auto = true survives a whole-graph replacement — \
         the preserve rule keeps the stored flag verbatim, it does not clear it"
    );
    assert_eq!(
        graph_mirrored(&db, &space, "worktree"),
        1,
        "the auto=true edge-less stage is stamped too"
    );

    // The edge-bearing stages still derive their mirror from the edges.
    let backlog = stage(&db, &space, "backlog");
    assert_eq!(
        backlog.next_slugs.as_deref(),
        Some(&["worktree".to_string()][..]),
        "a stage with outgoing v2 edges derives its mirror from those edges"
    );
    assert!(backlog.auto, "an auto edge flags the stage it leaves");

    // `done` had no legacy destination and no edges; it stays NULL, not [].
    let done = stage(&db, &space, "done");
    assert_eq!(
        done.next_slugs, None,
        "an unconfigured stage stays NULL — replacement must not write [] over NULL"
    );
    assert_eq!(
        graph_mirrored(&db, &space, "done"),
        1,
        "even an edge-less, unconfigured stage is stamped"
    );

    // The non-empty legacy destination on `doing` is preserved verbatim.
    let doing = stage(&db, &space, "doing");
    assert_eq!(
        doing.next_slugs.as_deref(),
        Some(&["done".to_string()][..]),
        "an existing non-empty legacy mirror is not cleared by replacement"
    );
}

// ── The empty-replacement case: nothing resurrects ──────────────────────────

/// A replacement with NO actions and NO edges must leave the graph empty AND
/// must not let the lazy seed resurrect a legacy destination. The fixture puts
/// a non-empty legacy destination on one stage, which arms `seed_needed_on`'s
/// `has_explicit` predicate; the `graph_mirrored = 1` stamp on every replaced
/// stage is what makes its first gate return false.
#[test]
fn empty_replacement_does_not_resurrect_legacy_destination() {
    let (_dir, db, space) = seeded("replace-empty-graph");
    db.get_board(&space).expect("seed default stages");
    document_order(&db, &space);

    // A non-empty legacy destination — this is what the lazy seed would
    // materialize into edges if the Space still looked un-mirrored.
    db.set_stage_next(&space, "research", &["approved".to_string()], &[None])
        .expect("set research next to approved");

    db.replace_workflow_graph(&space, &[], &[])
        .expect("replace with an empty graph");

    // The legacy destination survives in the stage row.
    let research = stage(&db, &space, "research");
    assert_eq!(
        research.next_slugs.as_deref(),
        Some(&["approved".to_string()][..]),
        "an empty replacement preserves a non-empty legacy mirror verbatim"
    );
    assert_eq!(
        graph_mirrored(&db, &space, "research"),
        1,
        "the stamp is what retires the lazy seed"
    );

    // AND the graph read stays empty — the destination does not come back.
    let graph = db
        .get_workflow_graph(&space)
        .expect("get graph after empty replacement");
    assert!(
        graph.edges.is_empty(),
        "the non-empty legacy destination must not be re-materialized into edges — \
         graph_mirrored = 1 is what prevents that resurrection"
    );
    assert!(graph.actions.is_empty());
}

// ── The unconfigured NULL case ──────────────────────────────────────────────

/// A stage that was never configured (`next_slugs IS NULL`) keeps its NULL
/// through a whole-graph replacement. Writing `[]` over it would turn "not
/// configured, fall through to the next column" into "configured, leads
/// nowhere" — the exact distinction the canvas draws differently.
#[test]
fn replacement_preserves_unconfigured_null_mirror() {
    let (_dir, db, space) = seeded("replace-null");
    db.get_board(&space).expect("seed default stages");
    document_order(&db, &space);

    // `approved` is never touched: its mirror is NULL.
    let before = stage(&db, &space, "approved");
    assert_eq!(
        before.next_slugs, None,
        "fixture: approved starts unconfigured"
    );

    db.replace_workflow_graph(
        &space,
        &[],
        &[edge(
            "edg_backlog_worktree",
            "backlog",
            "stage",
            "worktree",
            0,
            false,
            None,
        )],
    )
    .expect("replace graph");

    let approved = stage(&db, &space, "approved");
    assert_eq!(
        approved.next_slugs, None,
        "an unconfigured (NULL) mirror stays NULL through replacement — replacement \
         must not write [] over NULL"
    );
    assert_eq!(approved.next_outcomes, None);
    assert_eq!(
        graph_mirrored(&db, &space, "approved"),
        1,
        "the NULL stage is still stamped so the lazy seed stays retired"
    );
}

// ── The incremental-deletion guard ──────────────────────────────────────────

/// Incremental deletion keeps its OWN semantics, which are deliberately
/// different from replacement: deleting a stage's last v2 edge clears a
/// configured-empty mirror to `NULL`. The reachable order matters — the edge
/// must EXIST first (so the mirror becomes `["y"]`), then `set_stage_next`
/// writes the configured-empty pair, and only then is the edge deleted. The
/// naive order "set [] before the edge exists" never reaches the clearing arm.
#[test]
fn incremental_delete_clears_configured_empty_to_null() {
    let (_dir, db, space) = seeded("incremental-delete");
    db.get_board(&space).expect("seed default stages");

    // 1. upsert x -> y: the mirror becomes ["y"].
    let edge_row = db
        .upsert_workflow_edge(
            &space,
            None,
            "stage",
            "research",
            "out",
            "stage",
            "approved",
            false,
            None,
            SESSION_MODE_NEW,
            None,
        )
        .expect("upsert edge research -> approved");
    let research = stage(&db, &space, "research");
    assert_eq!(
        research.next_slugs.as_deref(),
        Some(&["approved".to_string()][..]),
        "the upsert mirrors the edge into the stage row"
    );

    // 2. set_stage_next(space, "research", &[], &[]): the stored pair becomes [].
    db.set_stage_next(&space, "research", &[], &[])
        .expect("set research next to []");
    let research = stage(&db, &space, "research");
    assert_eq!(
        research.next_slugs.as_deref(),
        Some(&[][..]),
        "the configured-empty pair is stored"
    );

    // 3. delete the saved edge id: the incremental empty-edge branch clears the
    //    configured-empty pair to NULL — this is the pre-existing behavior that
    //    must NOT change.
    db.delete_workflow_edge(&space, &edge_row.id)
        .expect("delete the edge");
    let research = stage(&db, &space, "research");
    assert_eq!(
        research.next_slugs, None,
        "incremental deletion of the last edge clears a configured-empty mirror to \
         NULL — this is the incremental policy, distinct from replacement"
    );
    assert_eq!(research.next_outcomes, None);
    assert_eq!(
        graph_mirrored(&db, &space, "research"),
        1,
        "the delete still stamps the flag so the seed stays retired"
    );

    // The graph is empty and a later read does not resurrect the edge.
    let graph = db
        .get_workflow_graph(&space)
        .expect("get graph after delete");
    assert!(
        graph.edges.is_empty(),
        "the deleted edge must not come back through the lazy seed"
    );
}

// ── The edge-bearing stage derives from edges during replacement ────────────

/// A stage whose outgoing edges survive a replacement derives its mirror from
/// those edges — including the `sequence`-action arm, where a stage wired to a
/// Then node mirrors the stage that sub-node leads to.
#[test]
fn replacement_derives_mirror_for_edge_bearing_stage() {
    let (_dir, db, space) = seeded("replace-derive");
    db.get_board(&space).expect("seed default stages");
    document_order(&db, &space);

    db.replace_workflow_graph(
        &space,
        &[sequence_action("act_then", "Then")],
        &[
            edge("edg_done_then", "done", "action", "act_then", 0, true, None),
            edge(
                "edg_then_archive",
                "act_then",
                "stage",
                "archive",
                0,
                true,
                None,
            ),
            edge(
                "edg_research_approved",
                "research",
                "stage",
                "approved",
                0,
                false,
                Some("escalated"),
            ),
        ],
    )
    .expect("replace graph");

    // `done` -> Then -> archive: the destination is mirrored THROUGH the action.
    let done = stage(&db, &space, "done");
    assert_eq!(
        done.next_slugs.as_deref(),
        Some(&["archive".to_string()][..]),
        "a stage wired to a sequence action mirrors the stage that sub-node leads to"
    );
    assert!(done.auto, "an auto edge flags the stage it leaves");

    // `research` -> approved with an outcome: positional outcomes travel with the
    // slugs.
    let research = stage(&db, &space, "research");
    assert_eq!(
        research.next_slugs.as_deref(),
        Some(&["approved".to_string()][..])
    );
    assert_eq!(
        research.next_outcomes.as_deref(),
        Some(&[Some("escalated".to_string())][..])
    );
    assert!(!research.auto, "a manual edge does not flag the stage");
}
