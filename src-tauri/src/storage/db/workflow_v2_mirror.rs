//! The **Stage-mirror** subject of `db`: the derivation that turns `workflow_edges`
//! back into the `stages` columns three other readers still consume —
//! `next_slugs`, `next_outcomes`, `auto` — and the lazy one-time migration that goes
//! the OTHER way, materializing edges from `next_slugs` for a Space that has never
//! had a v2 graph.
//!
//! WHY THIS IS ITS OWN SIBLING (ADR 0113, `AGENTS.md`'s rule): `storage/db/` splits on
//! a SUBJECT and not on a table. [`super::workflow_v2`] holds the graph itself — the
//! two tables' rows, the CRUD verbs, the whole-graph replacement — and this file holds
//! the MIRROR of that graph, which is a different concern with a different failure
//! mode. The graph read answers "what are this Space's edges and actions"; this file
//! answers "what do the `stages` columns say about the same thing", and every defect
//! recorded in its functions' docs is a defect of the DERIVATION rather than of the
//! graph: an implicit Stage rewritten into a dead end, an `auto` flag cleared by a
//! write that never mentioned it, a partial seed a later read could never repair.
//!
//! WHY BOTH DIRECTIONS ARE HERE. They are opposites, and both exist:
//!
//!  - **edges → stages** ([`sync_stage_mirror_on`],
//!    [`sync_stages_pointing_at_action_on`],
//!    [`sync_stage_mirrors_for_replacement_on`]): every graph write ends here, because
//!    card launch buttons, the canvas's dead-end marker and Strict-workflow drags all
//!    read `stages` and not `workflow_edges`. The replacement entry point walks the
//!    WHOLE graph: a stage with outgoing edges derives its mirror from them, and an
//!    edge-less stage's stored mirror is PRESERVED VERBATIM with only
//!    `graph_mirrored = 1` stamped — see
//!    [`sync_stage_mirrors_for_replacement_on`]'s policy.
//!  - **stages → edges** ([`ensure_workflow_edges_seeded_on`]): a lazy migration,
//!    gated on `stages.graph_mirrored`, for a Space that predates v2. It runs ONCE
//!    per Space and the first graph write retires it.
//!
//! WHAT STAYS IN THE GRAPH'S FILE: the `workflow_loop_runs` and `stages` DDL (schema
//! is created in ONE place), the row types and their mappers, and the verbs. A
//! second `CREATE TABLE`, or a second copy of a column list, for a table already
//! declared in `WORKFLOW_V2_SCHEMA` is a second source of truth for that table's
//! shape — the one thing the loop-run sibling's own header argues against.
//!
//! WHY THIS FILE HOLDS NO LOCK OF ITS OWN: every function here takes the `&Connection`
//! the caller's guard already owns, because the mutex is not reentrant (ADR 0119 §2,
//! and [`super::advise`] argues the same case at length). That is also why it has no
//! poisoned-mutex `.expect` to justify: there is nothing here that can acquire one.

use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use super::workflow_v2::{
    action_by_id_on, edges_from_source_on, load_stages_on, ACTION_KIND_SEQUENCE,
    SESSION_MODE_COMPACT, SESSION_MODE_NEW,
};
use super::workflow_v2_sync::mark_workflow_edge_dirty_in;
use super::{BoardError, Db};

use super::lever_dirty::{syncable_stage_record_id, LeverMarker};
use crate::lever::schema::RecordKind;

/// Lazy migration: if a Space has never been given a v2 graph, materialize edges from
/// any configured `stages.next_slugs` / `next_outcomes` / `auto` / destination
/// `on_enter`. Unconfigured Stages (`next_slugs IS NULL`) stay implicit until the user
/// edits them.
///
/// ## WHY "NEVER GIVEN" IS A FLAG AND NOT A COUNT OF ROWS
///
/// The predicate used to be `zero workflow_edges rows AND zero workflow_actions rows`,
/// and that reading cannot tell a Space that was never configured from one whose graph
/// was EMPTIED — and the two need opposite answers, because the seed READS the very
/// columns it would be re-populating. Two visible consequences of the count:
///
///  - Deleting a stage's last edge did not remove the transition. The mirror went to
///    `next_slugs = NULL` (implicit, the correct mirror for an edge-less stage), the
///    next `get_workflow_graph` saw zero rows, re-seeded from that column, and the edge
///    came BACK. The delete reported success and the graph was unchanged.
///  - A v1 workflow file imported into a Space re-created the edges the import had just
///    replaced, from the mirror those very edges had written.
///
/// The flag is `stages.graph_mirrored`, and it lives on the row the seed ALREADY reads
/// for the reason above: the predicate has to be answerable from the same table it is
/// about to write, and it has to be writable by EVERY graph write and not only by
/// `replace_workflow_graph` — the first edge a Space ever gets is an `upsert`, and a
/// Space whose first graph write is an upsert must not have its edges re-seeded out
/// from under it on the next read. A Space with the flag at 0 and no configuration
/// still seeds, which is the migration this has always been.
///
/// ## ONE TRANSACTION, AND IT IS THE SECOND HALF OF THE SAME DEFECT
///
/// The INSERTs used to run one statement at a time against a plain `&Connection`, so a
/// crash between them left a PARTIAL seed — and because the flag is stamped by the seed
/// itself, that partial set became PERMANENT: every later read saw a nonzero edge count
/// and skipped the rest, so the remaining legacy transitions were never migrated and
/// never could be. `replace_workflow_graph` has always taken its loop in
/// `guard.transaction()` for the same reason; this is that shape applied here.
///
/// The `tx` argument is the caller's `&Transaction`, not a `&Connection`, and that is
/// deliberate rather than incidental: taking the connection made it POSSIBLE to commit
/// one row at a time, and a signature that cannot express the wrong thing is worth
/// more than a comment saying not to. The callers all hold `Db`'s one mutex guard and
/// have NOT opened a transaction, so each opens one around the call.
pub(super) fn ensure_workflow_edges_seeded_on(
    conn: &Connection,
    space_path: &str,
) -> Result<(), BoardError> {
    if !seed_needed_on(conn, space_path)? {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    seed_edges_from_stages_on(&tx, space_path)?;
    tx.commit()?;
    Ok(())
}

/// Whether the lazy seed has anything to do for this Space — the three predicates,
/// read-only, in the order they get cheaper to answer.
fn seed_needed_on(conn: &Connection, space_path: &str) -> Result<bool, BoardError> {
    let built: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(graph_mirrored), 0) FROM stages WHERE space_path = ?1",
            params![space_path],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if built != 0 {
        return Ok(false);
    }
    let existing_edges: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workflow_edges WHERE space_path = ?1",
        params![space_path],
        |r| r.get(0),
    )?;
    let existing_actions: i64 = conn.query_row(
        "SELECT COUNT(*) FROM workflow_actions WHERE space_path = ?1",
        params![space_path],
        |r| r.get(0),
    )?;
    if existing_edges > 0 || existing_actions > 0 {
        return Ok(false);
    }
    let stages = load_stages_on(conn, space_path)?;
    let has_explicit = stages
        .iter()
        .any(|s| s.next_slugs.as_ref().is_some_and(|v| !v.is_empty()));
    Ok(has_explicit)
}

/// The seed's write half, on a transaction the CALLER owns and commits. Split from
/// [`ensure_workflow_edges_seeded_on`] because the loop is the part that must be
/// atomic and the predicate is the part that must not write at all.
pub(super) fn seed_edges_from_stages_on(
    conn: &Connection,
    space_path: &str,
) -> Result<(), BoardError> {
    let stages = load_stages_on(conn, space_path)?;
    for stage in &stages {
        let Some(nexts) = &stage.next_slugs else {
            continue;
        };
        for (idx, dest_slug) in nexts.iter().enumerate() {
            let outcome = stage
                .next_outcomes
                .as_ref()
                .and_then(|o| o.get(idx))
                .and_then(|v| v.clone());
            let dest_compact = stages
                .iter()
                .find(|s| s.slug == *dest_slug)
                .is_some_and(|s| s.on_enter == "compact");
            let session_mode = if dest_compact {
                SESSION_MODE_COMPACT
            } else {
                SESSION_MODE_NEW
            };
            let id = format!("edg_{}", Uuid::new_v4());
            // THE FLAG IS STAMPED BY THE SEED ITSELF, AND THAT IS THE WHOLE FIX FOR A
            // SEED THAT RE-RAN. The materialized edge is the mirror of this Stage's
            // `next_slugs`, so the Stage is now mirrored and the predicate above must
            // not answer again for it. Without this the seed re-ran on every read that
            // found the graph empty — it re-inserted the SAME edge from the SAME column,
            // so a delete could never stick and an empty replacement graph came back
            // full.
            conn.execute(
                "UPDATE stages SET graph_mirrored = 1 WHERE space_path = ?1 AND slug = ?2",
                params![space_path, stage.slug],
            )?;
            conn.execute(
                "INSERT INTO workflow_edges \
                 (id, space_path, source_kind, source_id, source_port, target_kind, target_id, \
                  sort_order, auto, outcome, session_mode) \
                 VALUES (?1, ?2, 'stage', ?3, 'out', 'stage', ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    space_path,
                    stage.slug,
                    dest_slug,
                    idx as i64,
                    i64::from(stage.auto),
                    outcome,
                    session_mode,
                ],
            )?;
            // The lazy migration is a local graph write too: every materialized edge
            // must reach the dirty queue, not only the edge that triggered the migration.
            mark_workflow_edge_dirty_in(conn, &id, space_path)?;
        }
    }
    Ok(())
}

/// Syncs `stages.next_slugs`, `stages.next_outcomes`, and `stages.auto` from
/// `workflow_edges` for one stage so existing board reads, Strict-workflow drag
/// checks, and Task card launch buttons stay in lockstep with v2 edges.
///
/// `mark_dirty` is `true` for a LOCAL graph write and `false` for a pull-time
/// resync ([`Db::resync_stage_mirrors_for_space`]): a local write has to leave the
/// mirrored `stages` row on the dirty queue so a second device receives it, while a
/// pull that already landed must NOT re-mark the stage — re-marking would push the
/// same graph back out under the stage ids and echo the receiver's own records.
///
/// TWO RULES THIS FUNCTION OWNS ALONE, both because the mirror is the only thing three
/// other readers can see:
///
///  1. **An implicit stage is never rewritten.** A stage saved with no explicit v2
///     edges keeps its next-column fallback (`next_slugs = NULL`, ADR 0099's
///     `sort_order + 1`). Writing `[]` over it — which is what a plain rewrite does
///     for a stage with no outgoing edges — turns "not configured, fall through to the
///     next column" into "configured, leads nowhere", and the canvas draws the two
///     differently (the inferred edge is dashed and the `[]` case draws NOTHING). That
///     is what a `replace_workflow_graph` over a MIXED graph used to do: every
///     implicit stage in the Space lost its fallback on import.
///  2. **`auto` is recomputed from the edges the stage HAS.** `stages.auto` is the
///     derived "does this stage continue by itself" and the edges are its source, so a
///     stage whose edges are all gone has no basis for the flag and the mirror clears
///     it. What must NOT happen is the flag being cleared by a write that never
///     mentioned it: `update_workflow_edge` re-syncs the mirror to publish a changed
///     `outcome`, and an `auto: false` there means "this field was not supplied", not
///     "turn it off" — the same collapse `FieldPatch` exists to remove on the columns
///     that can express it.
pub(super) fn sync_stage_mirror_on(
    conn: &Connection,
    space_path: &str,
    stage_slug: &str,
    mark_dirty: bool,
) -> Result<(), BoardError> {
    let edges = edges_from_source_on(conn, space_path, "stage", stage_slug)?;
    // RULE 1's read: the stored mirror, so "was this stage explicit?" is answered from
    // the row rather than inferred from the edge list.
    //
    // THE READ IS TAKEN EVEN WHEN THERE ARE NO EDGES, and not only to answer that
    // question: `stages.auto`'s provenance is one rule below, and that rule needs the
    // stored flag whether or not anything is being mirrored.
    let stored: Option<(Option<String>, Option<String>, bool)> = conn
        .query_row(
            "SELECT next_slugs, next_outcomes, auto FROM stages \
             WHERE space_path = ?1 AND slug = ?2",
            params![space_path, stage_slug],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)),
        )
        .optional()?;

    // ── RULE 1, and it has TWO halves because the two states are different writes ──
    //
    // A stage with no outgoing edges has two possible stored mirrors, and only one of
    // them is "unconfigured":
    //
    //  - `next_slugs IS NULL` — never configured, or already reset. Leave it. This is
    //    the all-`Keep` case and the whole reason a delete does not resurrect itself
    //    through the seed.
    //  - `next_slugs = '[]'` — CONFIGURED AND EMPTY, which is a real state: a stage
    //    that has v2 edges elsewhere and deliberately none of its own, or one whose
    //    last edge was removed through a payload that wrote `[]` directly. It has to
    //    be CLEARED, or the stage stays a dead end forever and `advise.rs` keeps
    //    answering `no_next_stage` for a column the graph now says nothing about.
    //
    // So the reset is conditional on the column actually holding `[]`, which is exactly
    // the state the old unconditional rewrite produced and the state that must not
    // survive an edge removal.
    if edges.is_empty() {
        // "Configured empty" is a JSON array of ZERO strings, and the test for it is
        // the parse and not a string compare: `Some("[]")` is the state, `None` is
        // unconfigured, and `Some("[\"x\"]")` is configured WITH a destination. A
        // `raw == "[]"` compare would read the third as the first and delete a real
        // transition — which is the same class of mistake as reading `[]` as
        // "unconfigured" in the first place.
        let configured_empty = stored
            .as_ref()
            .and_then(|(slugs, _, _)| slugs.as_deref())
            .is_some_and(|raw| {
                serde_json::from_str::<Vec<String>>(raw).is_ok_and(|v| v.is_empty())
            });
        conn.execute(
            "UPDATE stages SET \
             next_slugs = CASE WHEN ?3 THEN NULL ELSE next_slugs END, \
             next_outcomes = CASE WHEN ?3 THEN NULL ELSE next_outcomes END, \
             graph_mirrored = 1 \
             WHERE space_path = ?1 AND slug = ?2",
            params![space_path, stage_slug, configured_empty],
        )?;
        // The `auto` flag is untouched in BOTH arms: it is the person's "Continue when
        // finished", and removing an edge is not a request to switch it off.
        if mark_dirty {
            mark_stage_dirty_in(conn, space_path, stage_slug)?;
        }
        return Ok(());
    }

    let mut next_slugs: Vec<String> = Vec::new();
    let mut next_outcomes: Vec<Option<String>> = Vec::new();
    let mut any_auto = false;
    for edge in &edges {
        if edge.auto {
            any_auto = true;
        }
        if edge.target_kind == "stage" {
            next_slugs.push(edge.target_id.clone());
            next_outcomes.push(edge.outcome.clone());
        } else if edge.target_kind == "action" {
            // If this stage points to a `sequence` action whose first stage port moves
            // the card (e.g. Done -> Then -> 1: Archive), mirror that destination slug
            // so Strict-workflow drags and card primary-next-step stay consistent.
            if let Some(action) = action_by_id_on(conn, space_path, &edge.target_id)? {
                if action.kind == ACTION_KIND_SEQUENCE {
                    let sub_edges = edges_from_source_on(conn, space_path, "action", &action.id)?;
                    if let Some(first_stage) =
                        sub_edges.into_iter().find(|e| e.target_kind == "stage")
                    {
                        next_slugs.push(first_stage.target_id);
                        next_outcomes.push(edge.outcome.clone());
                    }
                }
            }
        }
    }
    let slugs_json = serde_json::to_string(&next_slugs).unwrap_or_else(|_| "[]".to_string());
    let outcomes_json = if next_outcomes.iter().any(Option::is_some) {
        Some(serde_json::to_string(&next_outcomes).unwrap_or_else(|_| "[]".to_string()))
    } else {
        None
    };
    // `graph_mirrored = 1` rides on this one statement, and that is what retires the
    // lazy seed for the Space: the mirror has now been written FROM edges, so
    // `ensure_workflow_edges_seeded_on` must never read `stages.next_slugs` as
    // configuration again. It is stamped here rather than in `replace_workflow_graph`
    // because the FIRST graph write a Space can receive is an `upsert_workflow_edge`,
    // and a Space whose first write is an upsert must not have its edges re-seeded on
    // the next read.
    conn.execute(
        "UPDATE stages SET next_slugs = ?1, next_outcomes = ?2, auto = ?3, \
         graph_mirrored = 1 \
         WHERE space_path = ?4 AND slug = ?5",
        params![
            slugs_json,
            outcomes_json,
            i64::from(any_auto),
            space_path,
            stage_slug
        ],
    )?;
    if mark_dirty {
        mark_stage_dirty_in(conn, space_path, stage_slug)?;
    }
    Ok(())
}

/// Whole-graph replacement's mirror pass: for every stage in board order, either
/// derive the mirror from the stage's outgoing v2 edges (the incremental derivation,
/// unchanged) or — when the stage has no outgoing edges — PRESERVE the stored
/// `next_slugs` / `next_outcomes` / `auto` verbatim and stamp only `graph_mirrored = 1`.
///
/// ## WHY THIS IS A SEPARATE ENTRY POINT AND NOT A FLAG ON `sync_stage_mirror_on`
///
/// `replace_workflow_graph` is a WHOLE-document write: it deletes every edge and
/// action and writes the caller's set back. For a stage the new graph does not
/// describe, the incremental policy — "an edge-less stage's configured-empty `[]`
/// pair is cleared to `NULL` so the stage is not a dead end" — would be WRONG here,
/// because the replacement is not an edit to that stage's transitions; it is a
/// whole-document statement that the graph now says nothing about the stage. The
/// stage's own configured mirror is the owner's intent, and a graph import must not
/// erase it. Three states, three answers:
///
///  - `next_slugs = '[]'` (configured-empty): STAYS `[]`. Converting it to `NULL`
///    turns "configured, leads nowhere" into "unconfigured, fall through to
///    `sort_order + 1`" — the positional fallback the canvas draws as a dashed
///    implicit edge, which is exactly the transition the import was meant to
///    replace away.
///  - `next_slugs IS NULL` (unconfigured): STAYS `NULL`. Writing `[]` over it would
///    turn "not configured" into "configured, leads nowhere", manufacturing a dead
///    end the user never asked for.
///  - a non-empty legacy destination: STAYS verbatim. The replacement graph did not
///    mention this stage, so its configured transitions are not the graph's business.
///
/// In ALL THREE cases the only write is `graph_mirrored = 1`, which retires the
/// lazy seed for the Space: `ensure_workflow_edges_seeded_on` reads
/// `stages.next_slugs` as configuration only while the flag is 0, and a replacement
/// that left the flag unset would let a later graph read re-materialize the very
/// transitions the replacement deleted. The stamp is what makes an empty
/// replacement stay empty.
///
/// A stage WITH outgoing edges delegates to [`sync_stage_mirror_on`], so the
/// derivation — positional outcomes, the `sequence`-action arm, the `auto` flag —
/// is byte-for-byte the incremental one. The policy difference lives ONLY in the
/// empty-edge branch, which is why this function exists instead of a parameter on
/// the shared one: the incremental callers (upsert, update, delete) must keep
/// clearing a configured-empty pair to `NULL`.
pub(super) fn sync_stage_mirrors_for_replacement_on(
    conn: &Connection,
    space_path: &str,
    mark_dirty: bool,
) -> Result<(), BoardError> {
    let stages = load_stages_on(conn, space_path)?;
    for stage in &stages {
        let edges = edges_from_source_on(conn, space_path, "stage", &stage.slug)?;
        if edges.is_empty() {
            preserve_stage_mirror_for_replacement_on(conn, space_path, &stage.slug, mark_dirty)?;
        } else {
            sync_stage_mirror_on(conn, space_path, &stage.slug, mark_dirty)?;
        }
    }
    Ok(())
}

/// The empty-edge half of the replacement policy: leave `next_slugs`,
/// `next_outcomes` and `auto` exactly as the row holds them and stamp only
/// `graph_mirrored = 1`. No read of the stored values is needed — the UPDATE
/// touches nothing but the flag, which is what makes "preserve verbatim" a
/// statement about the SQL rather than a convention.
fn preserve_stage_mirror_for_replacement_on(
    conn: &Connection,
    space_path: &str,
    stage_slug: &str,
    mark_dirty: bool,
) -> Result<(), BoardError> {
    conn.execute(
        "UPDATE stages SET graph_mirrored = 1 WHERE space_path = ?1 AND slug = ?2",
        params![space_path, stage_slug],
    )?;
    if mark_dirty {
        mark_stage_dirty_in(conn, space_path, stage_slug)?;
    }
    Ok(())
}

/// Re-syncs the mirror of every stage an ACTION's edges touch.
///
/// WHY AN ACTION'S OUTPUTS MOVE A STAGE'S MIRROR: a stage wired to a `Then` node has
/// its destination mirrored THROUGH that node (`sync_stage_mirror_on`'s `sequence`
/// arm), so adding or removing one of the action's outputs changes what the stage
/// points at — and nothing used to re-run the mirror, leaving `next_slugs = []`
/// behind an edge the canvas and the advice both resolve. Card buttons and
/// Strict-workflow drags read the MIRROR, so they refused a move the picture clearly
/// allowed.
///
/// `pub(super)` because the graph verbs in [`super::workflow_v2`] call it from three
/// places (upsert, update, delete) and the loop-run sibling's callers read the mirror
/// through the same readers.
pub(super) fn sync_stages_pointing_at_action_on(
    conn: &Connection,
    space_path: &str,
    action_id: &str,
    mark_dirty: bool,
) -> Result<(), BoardError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT source_id FROM workflow_edges \
         WHERE space_path = ?1 AND source_kind = 'stage' \
         AND target_kind = 'action' AND target_id = ?2",
    )?;
    let stages = stmt
        .query_map(params![space_path, action_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for slug in stages {
        sync_stage_mirror_on(conn, space_path, &slug, mark_dirty)?;
    }
    Ok(())
}

/// Writes `auto` to a Stage AND to every v2 edge that leaves it — or, read the other
/// way: the flag is a MIRROR of those edges, and this verb is how the panel writes it.
///
/// WHY THE TWO WRITE TOGETHER. `advise.rs` reads `workflow_edges` whenever a stage HAS
/// v2 edges and only falls back to `stages.auto` for a stage that has none, so
/// `set_stage_auto` on its own moves a column the runtime does not read: the switch
/// flipped, the mirror moved with it, and the card kept taking the transition it
/// already had. [`super::super::tasks`] has already written `stages.auto` by the time
/// this runs (it is the optimistic paint's authority and the rollback source), so this
/// verb is the OTHER HALF of one user gesture — the edges — and not a second write of
/// the same column.
///
/// WHICH EDGE SET: every v2 edge whose source is this stage, whatever its kind. A
/// stage's `auto` is one question — "does this column continue by itself?" — and the
/// edges are the routes it can continue along, so an edge to a `Then` node answers it
/// exactly as much as an edge to another column does. Narrowing it to the Stage→Stage
/// edges would leave a Stage whose only v2 output is an action switched off in
/// runtime and on in the panel, which is the same divergence by a different route.
///
/// THE VALUE IS READ BACK OFF THE ROW and not taken as a parameter: the column is the
/// authority this verb mirrors, and a second copy of "what the caller meant" is the
/// two-sources-of-truth shape the whole mirror exists to remove.
pub(super) fn set_stage_auto_mirrored_on(
    conn: &Connection,
    space_path: &str,
    stage_slug: &str,
) -> Result<(), BoardError> {
    let auto: bool = conn
        .query_row(
            "SELECT auto <> 0 FROM stages WHERE space_path = ?1 AND slug = ?2",
            params![space_path, stage_slug],
            |r| r.get(0),
        )
        .unwrap_or(false);
    // THE EDGE IDS ARE READ BEFORE THE UPDATE, so every edge whose `auto` column this
    // statement rewrites can be marked dirty afterwards: `set_stage_auto` is a LOCAL
    // write, and the edges it flips are as much a user gesture as the stage column is.
    let edge_ids: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT id FROM workflow_edges \
             WHERE space_path = ?1 AND source_kind = 'stage' AND source_id = ?2",
        )?;
        let ids = stmt
            .query_map(params![space_path, stage_slug], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        ids
    };
    // ONE statement for the whole set rather than a loop of them: the edges are one
    // fact about this stage and a per-row write is a loop that can be interrupted.
    conn.execute(
        "UPDATE workflow_edges SET auto = ?1 \
         WHERE space_path = ?2 AND source_kind = 'stage' AND source_id = ?3",
        params![i64::from(auto), space_path, stage_slug],
    )?;
    // Every edge whose `auto` column was just rewritten is a LOCAL write and goes on
    // the dirty queue, so a second device receives the flag change.
    for edge_id in &edge_ids {
        mark_workflow_edge_dirty_in(conn, edge_id, space_path)?;
    }
    // The mirror is recomputed from the edges that were just written, so the two halves
    // agree by construction rather than by convention — and `graph_mirrored` is stamped
    // on the same pass, which is what retires the lazy seed for a Stage whose FIRST
    // write is this switch. The mirrored stage is marked dirty too: `set_stage_auto`
    // already marks the stage itself, and this pass is what keeps the pair in agreement.
    sync_stage_mirror_on(conn, space_path, stage_slug, true)?;
    Ok(())
}

/// Mark one mirrored `stages` row dirty, under the connection the caller already
/// holds. An over-bound id is not a local failure — the mirror write SAVED.
fn mark_stage_dirty_in(conn: &Connection, space_path: &str, slug: &str) -> Result<(), BoardError> {
    if let Some(record) = syncable_stage_record_id(space_path, slug) {
        Db::mark_dirty_in(conn, &LeverMarker::of(&record, RecordKind::Stage))?;
    }
    Ok(())
}
