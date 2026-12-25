//! The **Stage** subject of `db`: the eight Stage verbs, the seed and the slug
//! helpers, lifted verbatim out of the unit that was `storage/db.rs` (ADR 0113).
//!
//! The helpers here are the ones the board read and the task verbs also call, so
//! they are `pub(super)` — the split is a navigation change, not a visibility
//! widening beyond what sibling→sibling calls require.

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.
// They moved here with the methods that hold them; the rule and the in-repo
// worked example (`record_messages_batch`) are documented on that method.

use rusqlite::{params, Connection};

use crate::lever::schema::RecordKind;

use super::archive::{is_archive_slug, seed_archive_stage};
use super::lever_dirty::{syncable_stage_record_id, syncable_task_record_id, LeverMarker};
use super::rows::{stage_row_from, StageRow, STAGE_COLUMNS};
use super::workflow_v2_mirror::set_stage_auto_mirrored_on;
use super::{BoardError, Db, DbError};

impl Db {
    // ── The configurable Stage (issue #179, spec §4/§4.1/§5, ADRs 0098 + 0099) ──
    //
    // Six Stage verbs from #179, the two workflow columns' pair, plus the
    // Strict-workflow pair. Every WRITE here refuses
    // BEFORE it writes and names what it refused (ADR 0090), and every one that
    // returns a `StageRow` reads it back through the SAME
    // [`stage_row_by_slug`]/`stage_row_from` path the board read uses — so a
    // command's reply can never disagree with what a later `get_board` shows.

    /// Add a column to one Space's board.
    ///
    /// The slug arrives PRE-DERIVED from the command layer (spec §5 makes the
    /// label→slug mangling a WIRE rule, the `require_title` precedent — storage
    /// has no business importing the agent layer to munge text), but the rules are
    /// enforced HERE too because this is the last writer: an empty slug is refused,
    /// and a `(space_path, slug)` collision is refused rather than suffixed (a
    /// silent `spike-2` is a slug nobody typed).
    ///
    /// A new column joins at the BOTTOM (`MAX + 1`), the same `+1` join
    /// `upsert_space` uses — a new thing a person created goes where they can see
    /// it last, and never renumbers anything they already arranged.
    ///
    /// Does NOT seed. `create_stage` is reachable only from the board's editor,
    /// which is reading a board (`get_board`, which seeds) at the time; matching
    /// `list_stages`'s deliberate no-seed contract, a Stage verb never writes
    /// columns for a Space nobody has opened.
    pub fn create_stage(
        &self,
        space_path: &str,
        slug: &str,
        label: &str,
        skill: Option<&str>,
    ) -> Result<StageRow, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        if slug.trim().is_empty() {
            return Err(BoardError::EmptyStageSlug);
        }
        if stage_slug_exists(&guard, space_path, slug)? {
            return Err(BoardError::StageSlugTaken {
                slug: slug.to_string(),
                available: available_slugs(&guard, space_path)?,
            });
        }
        let next: i64 = guard.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM stages WHERE space_path = ?1",
            params![space_path],
            |row| row.get(0),
        )?;
        guard.execute(
            "INSERT INTO stages (space_path, slug, label, sort_order, on_enter_skill) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![space_path, slug, label, next, skill],
        )?;
        // THE SYNC MARKER, under the same guard as the INSERT. A column a second device
        // never hears about is a column its cards then point at a stage that is not
        // there — and `create_task` ERRORS on an absent `stage_slug`, so the failure
        // would land on the OTHER device as a refusal.
        // ⚠ An over-bound id is NOT a local failure (see `syncable_stage_record_id`):
        // the row SAVED and the queue gets no marker for it.
        if let Some(record) = syncable_stage_record_id(space_path, slug) {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Stage))?;
        }
        stage_row_by_slug(&guard, space_path, slug)
    }

    /// Rename a column's LABEL. The slug is FROZEN (spec §5): `stages` is keyed
    /// `(space_path, slug)` and `tasks.stage_slug` references that key by STRING
    /// with no foreign key, so writing the slug would orphan every card in the
    /// column exactly the way deleting it would — and a card's
    /// `<task stage="…">` block and `move_task`'s error both report the slug, so a
    /// renamed Stage keeps reporting its original one. That is why the editor shows
    /// the slug instead of hiding it.
    pub fn rename_stage(
        &self,
        space_path: &str,
        slug: &str,
        label: &str,
    ) -> Result<StageRow, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        if !stage_slug_exists(&guard, space_path, slug)? {
            return Err(missing_stage(&guard, space_path, slug));
        }
        guard.execute(
            "UPDATE stages SET label = ?3 WHERE space_path = ?1 AND slug = ?2",
            params![space_path, slug, label],
        )?;
        // THE SYNC MARKER. The slug is FROZEN (the doc above), so the record id is
        // stable across a rename — which is what makes a rename a MARK and not a delete
        // plus an insert.
        // ⚠ An over-bound id is NOT a local failure (see `syncable_stage_record_id`):
        // the row SAVED and the queue gets no marker for it.
        if let Some(record) = syncable_stage_record_id(space_path, slug) {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Stage))?;
        }
        stage_row_by_slug(&guard, space_path, slug)
    }

    /// Set or clear the Skill a Session started from this column loads
    /// (`None` → NULL, ADR 0098). Orthogonal to `on_enter`, which is untouched:
    /// a column can compact AND carry a Skill.
    pub fn set_stage_skill(
        &self,
        space_path: &str,
        slug: &str,
        skill: Option<&str>,
    ) -> Result<StageRow, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        // Refuse before the write: an `UPDATE` matching zero rows is a silent 0,
        // and "which slug did I mistype" is the question the caller is asking.
        if !stage_slug_exists(&guard, space_path, slug)? {
            return Err(missing_stage(&guard, space_path, slug));
        }
        guard.execute(
            "UPDATE stages SET on_enter_skill = ?3 WHERE space_path = ?1 AND slug = ?2",
            params![space_path, slug, skill],
        )?;
        // THE SYNC MARKER, under the same guard as the UPDATE: `on_enter_skill` is a
        // column `apply_stage` writes back, so a Skill a second device never hears
        // about leaves its Sessions launching from the WRONG column configuration —
        // the failure shape `create_stage`'s marker exists to prevent. The pre-check
        // above already refused an absent slug, so the row being marked exists.
        // ⚠ An over-bound id is NOT a local failure (see `syncable_stage_record_id`):
        // the row SAVED and the queue gets no marker for it.
        if let Some(record) = syncable_stage_record_id(space_path, slug) {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Stage))?;
        }
        stage_row_by_slug(&guard, space_path, slug)
    }

    /// Set one column's outgoing transitions (ADR 0099) AND their edge labels
    /// (D6/D13), JSON-at-rest after the `sessions.todos_json` precedent.
    ///
    /// Every element is validated against THIS Space's own stages and an unknown
    /// one is a REJECTION naming the valid slugs — a silently dropped destination
    /// is a workflow that shrank, which is the failure mode ADR 0099 refuses twice.
    /// A slug equal to `slug` is refused too (a self-loop is a button that moves a
    /// card to the column it is already in).
    ///
    /// `[]` is a legal, meaningful configuration: it round-trips as
    /// `Some(vec![])`, NOT as NULL, because NULL means "unconfigured,
    /// unconstrained" and an explicit empty graph means "nothing may follow this
    /// column". Collapsing the two is the silent-green shape ADR 0099 rejects.
    ///
    /// `outcomes` is POSITIONAL to `slugs`: `outcomes[i]` labels the edge
    /// `slugs[i]`, and `None` at index `i` means that edge carries no label. It
    /// MUST be the same length — including both being empty — and a mismatch is
    /// [`BoardError::EdgeOutcomeCount`], refused before any write: a shifted label
    /// is a card that moves on the wrong claim, invisibly. Padding or truncating
    /// would invent a graph, which is the standing refusal for a half-set
    /// ([`require_position_pair`](crate::commands::tasks::require_position_pair)'s
    /// argument, one layer down).
    ///
    /// BOTH columns are written in ONE `UPDATE`, and that is what makes the
    /// positional invariant hold at rest: two statements would leave a window (and,
    /// after a crash between them, a permanent state) where the label list describes
    /// the graph that USED to be there. A caller with no labels to write passes
    /// `&[]` alongside an empty `slugs`, or all-`None` alongside a real one — there
    /// is no "leave the labels alone" spelling here on purpose, because a verb that
    /// sets the edges and not their labels is exactly the half-set this refuses.
    pub fn set_stage_next(
        &self,
        space_path: &str,
        slug: &str,
        slugs: &[String],
        outcomes: &[Option<String>],
    ) -> Result<StageRow, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        if !stage_slug_exists(&guard, space_path, slug)? {
            return Err(missing_stage(&guard, space_path, slug));
        }
        // The arity check runs BEFORE the slug checks and long before the write, so
        // a call that gets both wrong reports the arity — the one number the caller
        // cannot see from its own argument list — and neither column moves.
        if outcomes.len() != slugs.len() {
            return Err(BoardError::EdgeOutcomeCount {
                slug: slug.to_string(),
                slugs: slugs.len(),
                outcomes: outcomes.len(),
            });
        }
        for wanted in slugs {
            if wanted == slug {
                return Err(BoardError::SelfLoop {
                    slug: slug.to_string(),
                });
            }
            if !stage_slug_exists(&guard, space_path, wanted)? {
                return Err(missing_stage(&guard, space_path, wanted));
            }
        }
        // Serialising a `&[String]` to JSON cannot fail: serde_json's failure modes
        // are a NaN/inf float, a map key that is not a string, or a `Serialize` impl
        // that errors, and none of the three is reachable from a list of `String`s.
        // `expect` states that rather than inventing an error arm `BoardError` has no
        // business carrying — and the worst case is a panic inside `spawn_blocking`,
        // which the command layer already flattens to `TasksError::Other`. The SAME
        // argument covers `&[Option<String>]`: `Option<&str>`/`Option<String>` adds
        // only `null`, which is a value JSON exists to spell.
        let encoded = serde_json::to_string(slugs)
            .expect("a list of strings always serialises to a JSON array");
        let encoded_outcomes = serde_json::to_string(outcomes)
            .expect("a list of optional strings always serialises to a JSON array");
        // ONE statement for the PAIR — see the doc above. Positional data written in
        // two statements is positional data that can disagree.
        guard.execute(
            "UPDATE stages SET next_slugs = ?3, next_outcomes = ?4 \
             WHERE space_path = ?1 AND slug = ?2",
            params![space_path, slug, encoded, encoded_outcomes],
        )?;
        // THE SYNC MARKER, under the same guard as the UPDATE: `next_slugs` and
        // `next_outcomes` are a POSITIONAL PAIR and `apply_stage` writes both back —
        // a graph a second device never hears about is a workflow that silently shrank
        // there, the failure ADR 0099 refuses twice.
        // ⚠ An over-bound id is NOT a local failure (see `syncable_stage_record_id`):
        // the row SAVED and the queue gets no marker for it.
        if let Some(record) = syncable_stage_record_id(space_path, slug) {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Stage))?;
        }
        stage_row_by_slug(&guard, space_path, slug)
    }

    /// Turn this column's auto-advance flag on or off (the workflow-graph work).
    ///
    /// ON means a card LAUNCHED on this column advances itself when its Session
    /// settles, instead of waiting for a person to drag it — the per-column
    /// decision the board's configuration is made of. The flag is DATA on the
    /// `stages` row and nothing here acts on it: the runtime that reads it is
    /// `advanceWorkflowChainOnSettle` in `src/store/workflowChain.ts`, which tests
    /// the flag on the column its Session settled in before it moves anything, and
    /// storage's job stops at "the flag is stored, and the reply
    /// agrees with what a later `get_board` will show".
    ///
    /// A `bool` and not an `Option`: the column is `NOT NULL DEFAULT 0`, so there
    /// is no third state to write and no "clear" to support — `false` IS the off
    /// state. Contrast [`set_stage_prompt_prefix`] directly below, whose parameter
    /// IS an `Option` because absence there is a real, distinct state.
    ///
    /// `auto` is a plain INTEGER, not JSON: no `serde_json` and no lenient parser
    /// on this path, unlike `next_slugs`.
    pub fn set_stage_auto(
        &self,
        space_path: &str,
        slug: &str,
        auto: bool,
    ) -> Result<StageRow, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        // Refuse before the write: an `UPDATE` matching zero rows is a silent 0,
        // and "which slug did I mistype" is the question the caller is asking.
        if !stage_slug_exists(&guard, space_path, slug)? {
            return Err(missing_stage(&guard, space_path, slug));
        }
        guard.execute(
            "UPDATE stages SET auto = ?3 WHERE space_path = ?1 AND slug = ?2",
            params![space_path, slug, auto],
        )?;
        // THE EDGES LEAVE WITH IT, and this is the half that makes the switch mean
        // anything once a Space has a v2 graph. `advise.rs` reads `workflow_edges`
        // whenever the stage HAS edges and only falls back to this column for a stage
        // that has none, so writing `stages.auto` alone moves a value the runtime does
        // not read: "Continue when finished" flips in the panel and the card keeps
        // taking the transition it already had. Mirroring the flag onto every v2 edge
        // that leaves this stage is what closes that gap, and recomputing the mirror
        // afterwards is what keeps the pair in agreement.
        //
        // `graph_mirrored` is stamped by the same pass, so a Stage whose FIRST write is
        // this switch does not get its edges re-seeded from the column on the next
        // read — the retirement the seed's own predicate depends on.
        set_stage_auto_mirrored_on(&guard, space_path, slug)?;

        // THE SYNC MARKER, under the same guard as the UPDATE: `auto` is a column
        // `apply_stage` writes back, so a flag a second device never hears about
        // leaves its cards advancing by hand where this board advances itself.
        // ⚠ An over-bound id is NOT a local failure (see `syncable_stage_record_id`):
        // the row SAVED and the queue gets no marker for it.
        if let Some(record) = syncable_stage_record_id(space_path, slug) {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Stage))?;
        }
        stage_row_by_slug(&guard, space_path, slug)
    }

    /// Set or clear this column's extra prompt (the workflow-graph work): the
    /// text prepended BEFORE the Skill launch, the per-column half of what a
    /// column says when it starts a Session. `None` → NULL (the `set_stage_skill`
    /// precedent, which exists so a Skill can be un-assigned).
    ///
    /// The `Option` is load-bearing and it is the deliberate difference from
    /// [`set_stage_next`]: that verb takes a plain slice, so a configured graph
    /// can never be un-configured — a recorded known gap. A prefix a person typed
    /// by mistake has to be removable, so this takes `Option` and writes NULL.
    ///
    /// `None` is the ONLY spelling of "no extra prompt": an empty string is a
    /// VALUE that round-trips as `Some("")`, so a clear and a typed-empty are
    /// never collapsed into one state (the same NULL-is-one-state argument the
    /// column's missing `DEFAULT` makes at the DDL).
    ///
    /// Stored RAW — no trim, no template, no interpretation. Whether the text is
    /// well-formed as a prompt is the editor's and the launch path's question,
    /// not storage's; refusing a length here would be storage inventing a rule
    /// the wire does not state.
    pub fn set_stage_prompt_prefix(
        &self,
        space_path: &str,
        slug: &str,
        prefix: Option<&str>,
    ) -> Result<StageRow, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        // Refuse before the write — the same reason `set_stage_skill` gives: a
        // zero-row UPDATE is silent, and the caller wants the slug list.
        if !stage_slug_exists(&guard, space_path, slug)? {
            return Err(missing_stage(&guard, space_path, slug));
        }
        guard.execute(
            "UPDATE stages SET prompt_prefix = ?3 WHERE space_path = ?1 AND slug = ?2",
            params![space_path, slug, prefix],
        )?;
        // THE SYNC MARKER, under the same guard as the UPDATE: `prompt_prefix` is a
        // column `apply_stage` writes back, so a prefix a second device never hears
        // about leaves its Sessions launching WITHOUT the text this column says.
        // ⚠ An over-bound id is NOT a local failure (see `syncable_stage_record_id`):
        // the row SAVED and the queue gets no marker for it.
        if let Some(record) = syncable_stage_record_id(space_path, slug) {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Stage))?;
        }
        stage_row_by_slug(&guard, space_path, slug)
    }

    /// Set or clear this column's position on the Workflows canvas (the
    /// hand-arranged layout): the pair of canvas coordinates a person dragged the
    /// node to. `None` → both columns NULL (the `set_stage_skill` /
    /// `set_stage_prompt_prefix` precedent — an arrangement a person made by
    /// mistake has to be removable, and clearing is what hands the node back to
    /// dagre).
    ///
    /// THE PARAMETER IS ONE `Option<(f64, f64)>` AND NOT TWO `Option<f64>`s, and
    /// that single choice is the half-set rule. A node is a BOX, so half a
    /// coordinate is a lie about where a box is: `(x, NULL)` has no honest reading,
    /// because the canvas would have to invent the Y it does not have — the
    /// invented-state move `stages.prompt_prefix`'s and `spaces.auto_max_steps`'s
    /// missing `DEFAULT`s each refuse. Taking the pair as a tuple means a
    /// half-positioned row has NO SPELLING at this layer: the type admits three
    /// states (both set, both NULL) and the other two do not exist. The wire, which
    /// has no tuple type, is where a half-pair CAN arrive, and
    /// `commands/tasks.rs`'s `require_position_pair` refuses it there before this
    /// verb is reached.
    ///
    /// One statement, both columns, one lock — `Db::set_auto_guards`'s shape one
    /// table over — so a caller cannot lose one coordinate by omitting a statement.
    ///
    /// NO range rule and NO sanity check: whether a coordinate is sensible is the
    /// canvas's question, not storage's. Negative values are legitimate (a node
    /// dragged left of the dagre origin has one) and refusing a number the wire
    /// does not forbid is storage inventing a rule — the
    /// `set_stage_prompt_prefix` / `auto_guards` argument verbatim.
    ///
    /// `Some(0.0)` is a stored coordinate and `None` is not: the two are never
    /// collapsed here, which is the same discipline the columns' missing SQL
    /// `DEFAULT` states at the DDL.
    pub fn set_stage_position(
        &self,
        space_path: &str,
        slug: &str,
        position: Option<(f64, f64)>,
    ) -> Result<StageRow, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        // NEW panic-on-poison site (AGENTS.md's rule): it guards `Db`'s ONE shared
        // `rusqlite::Connection`, a single resource a panic mid-transaction can
        // leave genuinely unusable — so it panics rather than recovering, the same
        // discriminator every sibling verb in this file applies.
        // Refuse before the write — the reason `set_stage_skill` and
        // `set_stage_auto` give: a zero-row `UPDATE` is a silent 0, and "which
        // slug did I mistype" is the question the canvas is asking when its drag
        // lands on a column that has since been deleted.
        if !stage_slug_exists(&guard, space_path, slug)? {
            return Err(missing_stage(&guard, space_path, slug));
        }
        // The tuple is destructured into the two bound parameters HERE, which is
        // the one place the pair is ever split — after this line they are two
        // columns of one row again, and they were written together.
        let (x, y) = match position {
            Some((x, y)) => (Some(x), Some(y)),
            None => (None, None),
        };
        guard.execute(
            "UPDATE stages SET position_x = ?3, position_y = ?4 \
             WHERE space_path = ?1 AND slug = ?2",
            params![space_path, slug, x, y],
        )?;
        // THE SYNC MARKER, under the same guard as the UPDATE: `position_x` /
        // `position_y` are columns `apply_stage` writes back, so a canvas drag a
        // second device never hears about leaves its node layout stale. An
        // over-bound id is NOT a local failure — the row SAVED and the queue gets
        // no marker for it.
        if let Some(record) = syncable_stage_record_id(space_path, slug) {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Stage))?;
        }
        stage_row_by_slug(&guard, space_path, slug)
    }

    /// Rewrite the manual order of one Space's columns in ONE transaction.
    ///
    /// The FOURTH instance of this verb — `reorder_spaces`, `reorder_sessions`,
    /// `reorder_tasks`, and this — and it deliberately follows `reorder_spaces`,
    /// NOT `reorder_tasks`: the WHOLE slice the caller passes becomes the order,
    /// the index becomes `sort_order`, the numbers are dense from 0, and an id that
    /// matches no row is a SILENT NO-OP. `reorder_tasks` refuses an id outside its
    /// scope because a card id is global and a caller can hand back one from another
    /// column; a Stage slug cannot be "from another Space" in the same way, and the
    /// board's editor passes every Stage it shows, so refusing here would fail a
    /// legitimate drag over a row that raced it.
    pub fn reorder_stages(&self, space_path: &str, slugs: &[String]) -> Result<(), BoardError> {
        let mut guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.transaction()?;
        for (index, slug) in slugs.iter().enumerate() {
            tx.execute(
                "UPDATE stages SET sort_order = ?3 WHERE space_path = ?1 AND slug = ?2",
                params![space_path, slug, index as i64],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Delete a column: FOUR refusals, then one relocation and one `DELETE`.
    ///
    /// 0. **It is the Archive.** `seed_default_stages` re-inserts that row on every board read, so a
    ///    delete that succeeded would revive the column silently on the next read — the person sees a
    ///    column they just deleted, and nothing explains it. A column that cannot be deleted is
    ///    honest; one that returns after you delete it is a bug report (ADR 0124). This is the FIRST
    ///    check after the slug exists, before the destination and before the card count, so a refused
    ///    Archive delete neither relocates a card nor removes a row.
    /// 1. **It holds cards and the caller named nowhere to put them.** A Task whose
    ///    `stage_slug` names no row is invisible to `get_board` (which groups by
    ///    Stage) yet keeps costing money through its Sessions — so the cards would
    ///    survive the delete unreachable. `tasks.stage_slug` is `NOT NULL` with NO
    ///    foreign key (ADR 0090, by design), so SQLite will not catch it; the
    ///    refusal names the count and the slugs they could go to. Supply
    ///    `relocate_to` and the refusal becomes the relocation below — which is the
    ///    whole point of the parameter, and why the count check reads it first.
    /// 2. **Another column's graph points here.** Deleting it would silently shrink
    ///    someone's workflow — the alternative (filter dangling slugs at read time)
    ///    is rejected in ADR 0099 precisely because the shrink is invisible.
    /// 3. **It is the last column.** `create_task`'s "no explicit stage lands in the
    ///    first stage" fallback and `get_board`'s payload both assume ≥ 1 row.
    ///
    /// The relocation, when a destination is supplied, is ONE bulk `UPDATE` and
    /// never a `move_task` call — see the comment at the statement.
    ///
    /// THE RETURN VALUE IS THE RELOCATED CARD IDS, and the reason it is a `Vec` and not `()` is the
    /// sentence above it: the command layer cannot know which cards moved, because the verb that
    /// moved them is deliberately a bulk `UPDATE` rather than N per-card calls (the five-compactions
    /// bug), and only the statement's own `WHERE` knows the set. The caller needs that list to act on
    /// the cards that moved — ADR 0124's cascade flags each moved card's linked Sessions — and cannot
    /// derive it after the fact, because by then the rows no longer name the column they came from.
    /// Read BEFORE the `UPDATE` for exactly that reason. Empty on every other success arm: a delete
    /// that relocated nothing has nothing to hand back, and an empty `Vec` is the honest answer rather
    /// than a `None` that would make "nothing moved" and "I did not look" the same value.
    pub fn delete_stage(
        &self,
        space_path: &str,
        slug: &str,
        relocate_to: Option<&str>,
    ) -> Result<Vec<String>, BoardError> {
        let mut guard = self.conn.lock().expect("db mutex poisoned");
        if !stage_slug_exists(&guard, space_path, slug)? {
            return Err(missing_stage(&guard, space_path, slug));
        }
        // Refusal 0, ahead of every other check: the Archive is a fixture the seed puts back, so
        // deleting it is not a thing this verb can honestly do. It runs BEFORE the destination check
        // so a call that supplied a destination relocates nothing on its way to being refused.
        if is_archive_slug(slug) {
            return Err(BoardError::ArchiveUndeletable {
                slug: slug.to_string(),
            });
        }
        // A destination must be a column of THIS Space — checked FIRST among the
        // writes' preconditions, so a refused delete neither deletes nor
        // relocates anything. It also comes before the cards refusal on purpose: a
        // caller who supplied a destination clearly intends to relocate the cards,
        // so "that destination is not one of this Space's columns" is the answer
        // they need, not "you have cards in here".
        if let Some(destination) = relocate_to {
            if !stage_slug_exists(&guard, space_path, destination)? {
                return Err(missing_stage(&guard, space_path, destination));
            }
        }
        // Refusal 1, before any other work: the count is the evidence. Supplied a
        // destination, the caller has said where the cards go and the relocation
        // below is exactly the answer; supplied none, the cards would be stranded,
        // so this is where the refusal lives.
        let cards: i64 = guard.query_row(
            "SELECT COUNT(*) FROM tasks WHERE space_path = ?1 AND stage_slug = ?2",
            params![space_path, slug],
            |row| row.get(0),
        )?;
        if cards > 0 && relocate_to.is_none() {
            return Err(BoardError::StageNotEmpty {
                slug: slug.to_string(),
                count: cards,
                available: available_slugs(&guard, space_path)?,
            });
        }
        // Refusal 2. The candidates come back as raw JSON and the match happens in
        // Rust through the SAME lenient parser the reader uses, rather than via
        // `json_each`: a cell SQLite cannot parse would error inside the SQL, and a
        // cell this file reads as "unconfigured" must not be able to BLOCK a delete
        // — it cannot be pointing anywhere, because nothing reads it as an edge.
        let referrers: Vec<String> = {
            let mut stmt = guard.prepare(
                "SELECT slug, next_slugs FROM stages \
                 WHERE space_path = ?1 AND slug != ?2 AND next_slugs IS NOT NULL",
            )?;
            let rows = stmt
                .query_map(params![space_path, slug], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows.into_iter()
                .filter(|(_, raw)| {
                    lenient_next_slugs(raw.clone())
                        .is_some_and(|edges| edges.iter().any(|e| e == slug))
                })
                .map(|(pointing, _)| pointing)
                .collect()
        };
        if !referrers.is_empty() {
            return Err(BoardError::StageReferenced {
                slug: slug.to_string(),
                referrers: referrers.join(", "),
            });
        }
        // Refusal 3.
        let columns: i64 = guard.query_row(
            "SELECT COUNT(*) FROM stages WHERE space_path = ?1",
            params![space_path],
            |row| row.get(0),
        )?;
        if columns <= 1 {
            return Err(BoardError::LastStage {
                slug: slug.to_string(),
            });
        }

        let tx = guard.transaction()?;
        // The ids the caller needs, read BEFORE the write that erases the evidence. Read inside the
        // transaction, so the list and the `UPDATE` cannot be separated by a concurrent write: the
        // same one-lock discipline every other verb in this file keeps. Only a relocation INTO the
        // Archive has a consumer today (ADR 0124's cascade), so only that arm pays for the read —
        // every other relocation hands back an empty list rather than a set nobody asked for.
        let mut relocated: Vec<String> = Vec::new();
        // ⚠ THE CASCADE IS A `tasks` EDIT WEARING A `stages` COSTUME, and the markers
        // below are marked as [`RecordKind::Task`] for every card the bulk `UPDATE`
        // rewrites — NOT as `RecordKind::Stage`. The stage row being deleted has no
        // record to push (lever has no delete verb and ADR 0147 §4 makes a Board delete
        // local-only), but the CARDS do: their `stage_slug` changed, and a card whose
        // new slug the other device never hears about points at a column that device
        // still has.
        //
        // READ BEFORE the `UPDATE` that erases the evidence, for the same reason
        // `relocated` is: after the statement no row names the column it came from.
        let mut touched_tasks: Vec<String> = Vec::new();
        if relocate_to.is_some() {
            let mut stmt = tx.prepare(
                "SELECT id FROM tasks WHERE space_path = ?1 AND stage_slug = ?2 ORDER BY rowid ASC",
            )?;
            touched_tasks = stmt
                .query_map(params![space_path, slug], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
        }
        if let Some(destination) = relocate_to {
            if is_archive_slug(destination) {
                let mut stmt = tx.prepare(
                    "SELECT id FROM tasks WHERE space_path = ?1 AND stage_slug = ?2 \
                     ORDER BY rowid ASC",
                )?;
                relocated = stmt
                    .query_map(params![space_path, slug], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
            }
            // MUST NOT become a `move_task` call per card. `move_task` reads the
            // destination's `on_enter` and the COMMAND layer fires its boost, so
            // "empty this column first" would attempt one compaction per card as a
            // side effect of bookkeeping (spec §4.1, ADR 0099's Consequence). It
            // reads like good deduplication; it is the five-compactions bug.
            //
            // `updated_at` is deliberately UNTOUCHED for the reason `reorder_tasks`
            // gives: a relocation a delete forced is not an edit, and recency that
            // a person did not cause should not reorder their card list.
            tx.execute(
                "UPDATE tasks SET stage_slug = ?3 WHERE space_path = ?1 AND stage_slug = ?2",
                params![space_path, slug, destination],
            )?;
        }
        tx.execute(
            "DELETE FROM stages WHERE space_path = ?1 AND slug = ?2",
            params![space_path, slug],
        )?;
        // THE MARKERS, inside the same transaction as the cascade: a delete that
        // committed and markers that did not would leave every relocated card silently
        // unsynced, which is the loss this whole marker set exists to prevent.
        // ⚠ PER-ROW, not whole-batch: an over-bound id skips its OWN row's marker
        // (logged by the helper) and must not fail the markers of the rows that CAN
        // be named — one unaddressable card in a deep Space is not a reason to leave
        // every relocated card unsynced. (The collect-and-mark shape stays; only the
        // id build degrades per row.)
        let task_records: Vec<String> = touched_tasks
            .iter()
            .filter_map(|task_id| syncable_task_record_id(space_path, task_id))
            .collect();
        let markers: Vec<LeverMarker<'_>> = task_records
            .iter()
            .map(|record| LeverMarker::of(record, RecordKind::Task))
            .collect();
        Db::mark_dirty_many_on(&tx, &markers)?;
        // THE STAGE'S OWN TOMBSTONE MARKER, in the same transaction: the row is
        // DELETED, so the engine pushes an ADR 0150 tombstone under the stage's own
        // record id on the next cycle — without it the far side keeps the column and
        // its next push resurrects it. An over-bound id skips its OWN marker (logged
        // by the helper) and must not fail the relocated cards' markers.
        if let Some(record) = syncable_stage_record_id(space_path, slug) {
            Db::mark_tombstone_many_on(&tx, &[LeverMarker::of(&record, RecordKind::Stage)])?;
        }
        tx.commit()?;
        Ok(relocated)
    }
}

/// Parse a `next_slugs` cell, never failing: a value that is NULL, malformed, or
/// simply not a JSON array reads as "unconfigured" (`None`).
///
/// The board must never blank because ONE cell holds something a foreign writer
/// left behind (spec §3), and a `StageRow` mapper cannot return anything but a
/// row-reading error. The strictness lives in the WRITER — `set_stage_next`
/// validates every slug and serialises with `serde_json` — so the reader only
/// has to survive data older or foreigner than itself. Note `None` is
/// "unconfigured, unconstrained" (ADR 0099), so this fallback is the SAFE
/// reading: a corrupt cell loosens nothing the user configured correctly.
pub(super) fn lenient_next_slugs(raw: Option<String>) -> Option<Vec<String>> {
    raw.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
}

/// Parse a `next_outcomes` cell, never failing: a value that is NULL, malformed, or
/// simply not a JSON array reads as "no edge is labelled" (`None`).
///
/// A SIBLING of [`lenient_next_slugs`] and NOT a generalisation of it, which is the
/// point rather than a duplication. The two functions answer two different
/// questions, and their `None`s mean different things: `None` from
/// [`lenient_next_slugs`] is "unconfigured, unconstrained" (ADR 0099 — the Strict
/// move gate reads it and steps aside), while `None` here is "unlabelled" (edge
/// selection reads it and takes the head). One function returning one `None` for
/// both is precisely how those two meanings merge, and the merged meaning is a
/// fail-open on every board.
///
/// The element type is `Option<String>` and that is load-bearing: the list is
/// POSITIONAL to `next_slugs`, so `[null, "ok"]` is a real configuration — "the
/// first edge carries no name, the second is `ok`". Decoding into `Vec<String>`
/// would fail the whole cell on that `null` and lose `"ok"` with it, turning a
/// partially-labelled graph into an unlabelled one — a silently-shrunk workflow,
/// which is the failure this repo keeps documenting. Same reason as above: the
/// strictness lives in the WRITER (`set_stage_next` validates the length against
/// `slugs` and serialises with `serde_json`), so the reader only has to survive
/// data older or foreigner than itself.
pub(super) fn lenient_next_outcomes(raw: Option<String>) -> Option<Vec<Option<String>>> {
    raw.and_then(|s| serde_json::from_str::<Vec<Option<String>>>(&s).ok())
}

/// The ONE place a single `stages` row is read back after a write, through the
/// same [`STAGE_COLUMNS`] list and [`stage_row_from`] mapper the board read uses.
///
/// A Stage command returns the row it just wrote so the frontend can update that
/// column without a second round trip — which is only honest if the reply is built
/// by the same mapper the next `get_board` will use. A missing row is
/// `missing_stage` (with the valid slugs), not `Ok(None)`: every caller refused a
/// missing slug before writing, so reaching here means the row went away under us.
fn stage_row_by_slug(
    conn: &Connection,
    space_path: &str,
    slug: &str,
) -> Result<StageRow, BoardError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {} FROM stages WHERE space_path = ?1 AND slug = ?2",
        STAGE_COLUMNS.join(", ")
    ))?;
    match stmt.query_row(params![space_path, slug], stage_row_from) {
        Ok(row) => Ok(row),
        Err(rusqlite::Error::QueryReturnedNoRows) => Err(missing_stage(conn, space_path, slug)),
        Err(e) => Err(e.into()),
    }
}

/// Insert the five default stages when this Space has none, and the Archive column ALWAYS if that
/// Space does not already have a row for its slug.
///
/// Idempotence is NOT the property being claimed here — being called under the CALLER's lock is.
/// Every caller already holds `self.conn.lock()` and passes the guard down, because a seed that took
/// a lock of its own would put a second lock between `create_task`'s `MAX(number)` read and its
/// `INSERT`, which is precisely the interleave ADR 0090 forbids.
///
/// Called from `get_board` (spec §2's lazy seed) AND from `create_task`: a card cannot live in a
/// Space with no columns, and `create_task` is reachable without the board ever having been opened
/// (a Task-creating command makes the card and its Session together). The laziness the spec asks for
/// is laziness per SPACE — a Space nobody touches still gets no rows — and
/// `seeding_one_space_leaves_another_space_unseeded` pins that.
///
/// ADR 0124 CHANGES WHAT THE EARLY RETURN SKIPS, and that is the half a reader must not smooth over:
/// the `count > 0` guard used to `return`, so the seed had never healed a Space that already had
/// rows — which is exactly why ADR 0107's retired `discuss` column and every other roster change
/// since have only ever reached FRESH Spaces (known-gaps §5). It now skips only the five-row loop,
/// and [`seed_archive_stage`] runs on BOTH paths. That is the first time the lazy seed heals an
/// existing Space, and it is bounded deliberately: ONE insert-if-missing row, the one this ADR makes
/// a fixture, against a `PRIMARY KEY (space_path, slug)` that makes the insert a no-op after the
/// first read. Anything wider (a roster that grew, a column that reappeared) would be the same
/// early return's bug wearing this change's clothes, and it is [`delete_stage`]'s refusal of the
/// Archive slug that keeps the bounded version bounded — a seed that re-inserts and a delete that
/// permits is a column that comes back after you delete it.
///
/// [`seed_archive_stage`]: archive::seed_archive_stage
/// [`delete_stage`]: Db::delete_stage
pub(super) fn seed_default_stages(
    conn: &mut Connection,
    space_path: &str,
) -> Result<(), BoardError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM stages WHERE space_path = ?1",
        params![space_path],
        |row| row.get(0),
    )?;
    // The guard skips the FIVE-ROW LOOP and not the function. A Space with rows is a Space whose
    // owner may have arranged them, so re-inserting the five would collide with what they deleted
    // and rename nothing about it; the Archive is the one row whose absence is a bug rather than a
    // choice, so it is the one row that gets healed.
    if count == 0 {
        // The five defaults, spec §2 + §3.1. `label` is the slug capitalised and
        // `sort_order` is the index; `on_enter` is left OUT of the column list so
        // the DDL's `DEFAULT 'none'` stays the single source of that value instead
        // of a second copy of it spelled here. `on_enter_skill` IS spelled here,
        // because a fresh Space must launch the same button an upgraded one
        // gets from the migration (ADR 0098, as amended by ADR 0107 — one launch
        // Skill survives, not two) — and `next_slugs` is deliberately
        // absent, so a seeded graph stays NULL = unconfigured (ADR 0099).
        for (index, (slug, label, skill)) in DEFAULT_STAGES.iter().enumerate() {
            conn.execute(
                "INSERT INTO stages (space_path, slug, label, sort_order, on_enter_skill) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![space_path, slug, label, index as i64, skill],
            )?;
        }
    }
    // AFTER the loop and AFTER the guard, on every path: the Archive is a fixture column and not a
    // sixth default, because a sixth entry would only ever reach a FRESH Space (see this function's
    // doc). It reads `MAX(sort_order)` itself, so it lands last whether the five above were inserted
    // by this call or have been in the Space for a year.
    seed_archive_stage(conn, space_path)
}

/// The five default stages, in order: `(slug, label, on_enter_skill)`.
///
/// `approved` stays in the seed — deleting a column is the editor's job, not the
/// seed's (spec §3.1). `on_enter` stays out of the tuple so the DDL's
/// `DEFAULT 'none'` remains the single source of that value.
///
/// FIVE and not six, and that is the design rather than an oversight: the Archive is not a default,
/// it is a FIXTURE — a row the seed guarantees on every read (ADR 0124) rather than one a Space gets
/// once on first sight. A sixth entry here would be inserted only when `count == 0`, so every
/// existing Space would keep living without the column, which is the failure ADR 0124 was written to
/// prevent. See [`seed_default_stages`]'s doc for the pair.
///
/// [`seed_default_stages`]: seed_default_stages()
const DEFAULT_STAGES: [(&str, &str, Option<&str>); 5] = [
    ("backlog", "Backlog", None),
    ("research", "Research", Some("research")),
    ("approved", "Approved", None),
    ("doing", "Doing", None),
    ("done", "Done", None),
];

/// Resolve the stored Space key for a stage whose slug exists in this Space.
/// A Task may retain a raw path while its stage was created through the
/// canonical key, so move validation must not require one SQL spelling.
pub(super) fn stage_space_key(
    conn: &Connection,
    space_path: &str,
    slug: &str,
) -> Result<Option<String>, BoardError> {
    let mut stmt = conn.prepare("SELECT space_path FROM stages WHERE slug = ?1")?;
    let mut stored = stmt
        .query_map([slug], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    stored.sort();
    if let Some(exact) = stored.iter().find(|stored| *stored == space_path) {
        return Ok(Some(exact.clone()));
    }
    Ok(stored
        .into_iter()
        .find(|stored| super::seams::space_paths_match(stored, space_path)))
}

/// Does this Space have a stage with this slug?
pub(super) fn stage_slug_exists(
    conn: &Connection,
    space_path: &str,
    slug: &str,
) -> Result<bool, BoardError> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM stages WHERE space_path = ?1 AND slug = ?2",
        params![space_path, slug],
        |row| row.get(0),
    )?;
    Ok(n > 0)
}

/// This Space's stage slugs, comma-joined in `sort_order` — the list ADR 0090
/// requires an invalid-slug rejection to carry, so the caller (a model, most
/// often) self-corrects without a schema-discovery round trip.
pub(super) fn available_slugs(conn: &Connection, space_path: &str) -> Result<String, BoardError> {
    let mut stmt = conn.prepare(
        "SELECT slug FROM stages WHERE space_path = ?1 ORDER BY sort_order ASC, slug ASC",
    )?;
    let slugs = stmt
        .query_map(params![space_path], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(slugs.join(", "))
}

/// The `MissingStage` for a slug this Space does not have, carrying the slugs it
/// does have.
pub(super) fn missing_stage(conn: &Connection, space_path: &str, wanted: &str) -> BoardError {
    BoardError::MissingStage {
        wanted: wanted.to_string(),
        available: available_slugs(conn, space_path).unwrap_or_default(),
    }
}

impl Db {
    /// EVERY column of every `stages` row past `(space_path, slug)`, paged — the
    /// Lever total-sync read for the `stage` kind.
    ///
    /// This method lives HERE and not in `board.rs`, which holds `list_stages`: the
    /// `stages` TABLE's reads belong to the file named for it, and `board.rs`'s
    /// `list_stages` is a board VIEW's read (one Space, the display order, the seed
    /// contract). Two reads over one table with different subjects is the reason this
    /// subject split exists, and a third reader of the same table joins the same
    /// rule.
    ///
    /// ⚠ RAW COLUMNS, and the pair that proves it: [`STAGE_COLUMNS`] and
    /// [`stage_row_from`] carry all twelve columns today, so a struct read would drop
    /// nothing — but `StageRow` DECODES `next_slugs` and `next_outcomes` into
    /// `Vec<String>` / `Vec<Option<String>>` through the two lenient decoders this
    /// file also holds, and a lenient decode is a LOSSY one by construction (a cell a
    /// foreign writer left mismatched survives as a shortened list). Syncing the
    /// decoded form would ship a repair as if it were the user's data; the raw cell
    /// ships what is stored. That is the sharpest instance in this corpus of why the
    /// read is raw, and it is the reason the test below asserts on a raw cell.
    ///
    /// THE COMPOSITE KEY IS THE CURSOR: `(space_path, slug)` is the primary key, so
    /// the keyset is `space_path > ?1 OR (space_path = ?1 AND slug > ?2)` and
    /// `ORDER BY space_path, slug` walks the primary key's own order. NOT
    /// `sort_order`/`slug`, which is `list_stages`' display order — a display order
    /// is not total across Spaces and cannot page.
    ///
    /// `position_x` / `position_y` TRAVEL as raw cells. lever's design lists the stage
    /// canvas coordinates under "client's boundary" (Machine-local settings: lever
    /// "cannot enforce this and must not imply it does"), and that is a statement about
    /// what the SERVER may enforce, not about what this read may carry — a raw read of
    /// a table is the whole table, and dropping two columns here would make this the
    /// one reader in the corpus that can silently lose one. Whether the engine seals
    /// them is 6b's decision, taken with that citation in hand.
    ///
    /// The exclusions are the two every read-all in this unit states: no
    /// `is_subagent` column lives here, and `mail.db` is not in `archimedes.db` at
    /// all — MEASURED, there is no `mail_sidecar` and no `mail.db` code path in this
    /// repo — so the exclusion is a no-op today and a guard for later: lever's v1
    /// defers it (card #37).
    pub fn stages_page_for_sync(
        &self,
        after_space_path: &str,
        after_slug: &str,
        limit: i64,
    ) -> Result<Vec<super::lever_sync::SyncRow<(String, String)>>, DbError> {
        let page = super::lever_sync::clamp_page_rows(limit);
        let sql = format!(
            "SELECT {} FROM stages
             WHERE space_path > ?1 OR (space_path = ?1 AND slug > ?2)
             ORDER BY space_path ASC, slug ASC LIMIT ?3",
            STAGE_RAW_COLUMNS.join(", ")
        );
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&sql)?;
        let rows = stmt.query_and_then(params![after_space_path, after_slug, page], |row| {
            let space_path = row.get::<_, String>(0)?;
            let slug = row.get::<_, String>(1)?;
            let mut cells: Vec<(String, serde_json::Value)> =
                Vec::with_capacity(STAGE_RAW_COLUMNS.len());
            for (index, name) in STAGE_RAW_COLUMNS.iter().enumerate() {
                let value = super::lever_sync::cell(row, index)?;
                cells.push(((*name).to_string(), value));
            }
            Ok(((space_path, slug), cells))
        })?;
        rows.collect()
    }
}

/// The `stages` table's THIRTEEN columns IN DDL ORDER — the raw twin of
/// [`STAGE_COLUMNS`], same names in the same order plus the one column this list exists
/// to carry and [`STAGE_COLUMNS`] does not, and a different CONTRACT: this list is the
/// table's columns as STORED, so `next_slugs` and `next_outcomes` arrive as the raw JSON
/// cells rather than as the leniently decoded `Vec`s `StageRow` holds. See
/// [`Db::stages_page_for_sync`] for why that difference is the point.
///
/// `graph_mirrored` is the THIRTEENTH and it is here for the same reason every other
/// column is: `the_stage_read_all_returns_every_raw_column` asserts this list is
/// SET-EQUAL to `pragma_table_info('stages')`, so a gated column that is not in the sync
/// payload is a column the sync silently drops. It is NOT in [`STAGE_COLUMNS`] because
/// `StageRow` is the board/wire shape and this flag is read and written by SQL alone —
/// the same reason `sessions.is_subagent` has no field on `SessionRow`.
pub(super) const STAGE_RAW_COLUMNS: [&str; 13] = [
    "space_path",
    "slug",
    "label",
    "sort_order",
    "on_enter",
    "on_enter_skill",
    "next_slugs",
    "auto",
    "prompt_prefix",
    "position_x",
    "position_y",
    "next_outcomes",
    "graph_mirrored",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// EVERY column `stages` holds, RAW — including the two JSON columns as the cells
    /// that are STORED rather than as the leniently decoded `Vec`s `StageRow` holds.
    ///
    /// This is the sharpest instance in the corpus of why the read is raw: the decode
    /// is LOSSY by construction (a mismatched cell survives as a shortened list), so
    /// syncing the decoded form would ship a repair as if it were the user's data.
    /// The assertion below is on a cell that a lenient decode would have SHORTENED.
    #[test]
    fn the_stage_read_all_returns_every_raw_column() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("test.db");
        let db = Db::open(&path).expect("db opens");
        let space = "/board-space/sync";
        db.create_stage(space, "todo", "To do", None)
            .expect("create_stage");
        // A second column, because `set_stage_next` refuses an edge that names a stage
        // this Space does not have (`MissingStage`) — the transition has to point at a
        // real column.
        db.create_stage(space, "doing", "Doing", None)
            .expect("create_stage");
        let next: Vec<String> = vec!["doing".to_string()];
        // `outcomes` must be INDEX-FOR-INDEX with `next_slugs` — the setter refuses a
        // short list (`EdgeOutcomeCount`), so an empty slice is not the "no edge is
        // labelled" spelling. One unlabelled edge is: `None` inside the slice, which is
        // why the column's inner `Option` exists and why a `Vec<String>` could not
        // spell it.
        let outcomes: Vec<Option<String>> = vec![None];
        db.set_stage_next(space, "todo", &next, &outcomes)
            .expect("set_stage_next");

        // TWO stages exist at this point (`todo` and the `doing` column the edge names)
        // and both belong to `space`, so the first page carries both and the columns
        // are read off `todo` by key rather than off index 0.
        let page = db
            .stages_page_for_sync("", "", 10)
            .expect("stages_page_for_sync");
        assert_eq!(page.len(), 2, "both of this Space's stages");
        let todo = page
            .iter()
            .find(|(key, _)| key.1 == "todo")
            .expect("the `todo` stage");
        assert_eq!(
            todo.0,
            (space.to_string(), "todo".to_string()),
            "the key is the `(space_path, slug)` pair"
        );

        let probe = rusqlite::Connection::open(&path).unwrap();
        let mut stmt = probe
            .prepare("SELECT name FROM pragma_table_info('stages')")
            .unwrap();
        let mut table_columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|name| name.unwrap())
            .collect();
        table_columns.sort();
        let mut read_columns: Vec<String> = todo.1.iter().map(|(name, _)| name.clone()).collect();
        read_columns.sort();
        assert_eq!(
            read_columns, table_columns,
            "the read must carry EVERY column `stages` holds — including the two canvas \
             coordinates, which lever's design puts under \"client's boundary\" for what \
             the SERVER may enforce and which are still this table's columns"
        );

        // The two JSON columns as STORED cells. A `StageRow` would hand back
        // `Vec<String>` / `Vec<Option<String>>` and a mismatched cell would arrive
        // shortened; the raw cell arrives exactly as written.
        let cell = |name: &str| {
            todo.1
                .iter()
                .find(|(cell_name, _)| cell_name == name)
                .map(|(_, value)| value.clone())
        };
        // Both JSON columns are TEXT cells, so the raw read hands back the JSON as a
        // STRING and the value is parsed by whoever needs it — which is the honest
        // shape: a decode here would be a second copy of `lenient_next_slugs`, and a
        // LOSSY one (that decoder shortens a mismatched list by design).
        assert_eq!(
            cell("next_slugs"),
            Some(serde_json::json!("[\"doing\"]")),
            "`next_slugs` travels as the STORED cell, text and all"
        );
        assert_eq!(
            cell("next_outcomes"),
            Some(serde_json::json!("[null]")),
            "`next_outcomes` travels as the stored cell too, `null` INCLUDED — the inner \
             `None` is \"this edge is unlabelled\", and a `Vec<String>` could not spell \
             it, which is exactly the lossiness a struct read would ship as data"
        );
        assert_eq!(
            cell("position_x"),
            Some(serde_json::Value::Null),
            "the canvas coordinates are carried, unset and NULL"
        );

        // Paged on the composite keyset, which is NOT `sort_order`/`slug` (a display
        // order is not total across Spaces and cannot page). THREE rows at this point:
        // `/board-space/other`'s `todo`, and `/board-space/sync`'s `todo` and `doing`.
        db.create_stage("/board-space/other", "todo", "To do", None)
            .expect("create_stage");
        let all = db
            .stages_page_for_sync("", "", 10)
            .expect("stages_page_for_sync");
        assert_eq!(
            all.len(),
            3,
            "all three stages, across both Spaces, in primary-key order"
        );
        assert_eq!(
            all[0].0 .0, "/board-space/other",
            "the Space sorts first — `/board-space/o` < `/board-space/s`"
        );
        let tail = db
            .stages_page_for_sync("/board-space/other", "todo", 10)
            .expect("stages_page_for_sync");
        assert_eq!(
            tail.iter()
                .map(|(key, _)| format!("{}:{}", key.0, key.1))
                .collect::<Vec<String>>(),
            vec![
                "/board-space/sync:doing".to_string(),
                "/board-space/sync:todo".to_string()
            ],
            "the `(space_path, slug)` keyset resumes across Spaces, in slug order"
        );
        assert_eq!(
            super::super::lever_sync::clamp_page_rows(-1),
            1,
            "`-1` is clamped, because SQLite reads `LIMIT -1` as \"no limit\""
        );
    }
}
