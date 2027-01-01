//! The `db` test tree — ADR 0113's MIRROR of the production split: one child per
//! production sibling, same names, and [`support`] as the only fixture child that
//! mirrors nothing.
//!
//! `mod.rs` above (`db/mod.rs`) keeps `Db::open`, `gate`, `SCHEMA` and
//! `LAST_ACTIVITY`, so [`open`] is the child that mirrors the parent; every other
//! child has a production sibling of the same name. `support` holds the fixtures
//! several subjects share — the raw-SQL probes and the legacy-schema fixtures.
//!
//! THREE PRODUCTION SIBLINGS HAVE NO SAME-NAMED TEST CHILD, measured at this HEAD.
//!
//! ONE of them is ADR 0113's own named case rather than a gap: `db/stages.rs` is
//! mirrored by a PAIR, [`stage_lifecycle`] and [`stage_setters`].
//!
//! THE OTHER TWO are `db/errors.rs` and `db/external_harness.rs`. `errors.rs` is
//! the shape of this file's own header before `4cce1441` (#262): the
//! `DbError`/`BoardError`/`HostToolError` declarations with no test child of the
//! same name, their coverage arriving through the children that exercise the
//! verbs they describe. `external_harness.rs` is the sessions harness-binding
//! subject: its round-trip pin is inline in `external_harness.rs`, while the
//! lever child covers only the dirty-marker half; `tests/sessions.rs` does not
//! cover this subject. The count of
//! unmatched production names was therefore never stable — it was `1` (`stages`)
//! until a production sibling shipped with no child, and #262 moving
//! `db/scratchpad.rs`'s tests OUT of an inline `#[cfg(test)]` module into
//! [`scratchpad`] is what closed that particular gap. So the arithmetic here is
//! a MEASUREMENT with a commit on it, not a rule: re-diff the two directories
//! rather than trusting the number.
//!
//! The unmatched TEST names are `open` (mirrors the `mod.rs` parent — the
//! documented shape above, not a deviation) and [`support`] (the fixture child,
//! which mirrors nothing by design), plus the subject-split children named below.
//!
//! A SECOND PRODUCTION SIBLING IS NOW MIRRORED BY A TRIO, on the same subject-split
//! rule and for the same reason `stages` was: `db/advise.rs` is ONE file, its test child
//! passed ADR 0112's 1,000-code-line gate at 1,042, and the sanctioned answer to that red
//! is a subject split. [`advise`] keeps the arms and their order, [`advise_cost`] the
//! settled-cost bank, [`advise_outcome`] the edge the model chose. `db/workflow_v2.rs`
//! is similarly split into TWO subject children, [`workflow_v2`] (the graph) and
//! [`workflow_v2_rules`] (the write-boundary rules and the loop run). The stage-mirror
//! child [`workflow_v2_mirror`] is NOT a third arm of that file: it mirrors its OWN
//! production sibling, `db/workflow_v2_mirror.rs` (the stage-mirror derivation and the
//! whole-graph replacement policy), under ADR 0113's same-named rule. So the
//! name-set diff now shows
//! SEVEN unmatched test names beyond the production set — [`stage_lifecycle`],
//! [`stage_setters`], [`advise_cost`], [`advise_outcome`], [`workflow_v2_rules`],
//! plus `open` and [`support`] — against the THREE unmatched production names
//! measured above, and the nine fixtures the advise trio shares live in [`support`]
//! because more than one child reads them.
//!
//! `db/stages.rs` is ONE production file, and ADR 0113 governs exactly that case —
//! "Where production is **one** file, the test children are named by subject and
//! there is nothing to mirror file-for-file", with `commands/tasks/tests/` (one
//! production file, four subject-named children) as the precedent. The split was
//! forced by ADR 0112's 1,000-code-line test gate: `db/tests/stages.rs` measured
//! 985 with 24 tests, so a 25th test anywhere in it reddened CI. The subject
//! boundary is the column's EXISTENCE and POSITION (the seed, the migration,
//! `create`/`rename`/`reorder`/`delete`) against the per-column VALUES (the five
//! `set_stage_*` verbs); both children's headers state it, name the two tests that
//! straddle it and where they landed, and carry the poisoned-mutex rationale for
//! the sites they hold or do not hold.

// ONE TEST CHILD CARRIES A TEST NAMED FOR ANOTHER SUBJECT'S PAYLOAD, and it is a
// placement correction rather than a new exception to the mirror rule:
// `the_task_card_view_wire_keys_are_frozen` used to live in [`board`]. It never read
// a board — it hand-builds a `TaskCardView` and asks `serde_json` what keys come out,
// which is a shape question about three types declared in `db/rows.rs`, the exact
// subject of [`rows`]. It moved when `board.rs` passed its size ratchet, because the
// sanctioned answer to that red is a subject split and not a threshold bump.
//
// `support` is declared FIRST, and the `#[macro_use]` attribute is what makes the
// order matter. It is NOT needed by anything inside `support.rs`: the
// `SCHEMA_WITHOUT_*` / `SCHEMA_PRE_TASK_BOARD_CONFIG` fixtures are built by
// `legacy_batch!` INSIDE that file, below the macro, and a `macro_rules!` is already
// visible to the rest of the module that declares it without any attribute. What the
// attribute is load-bearing for is the CHILDREN: it puts `support`'s macros into the
// textual macro scope of the `mod` list that follows, so a child may spell
// `legacy_batch!` / `legacy_*!` in its own fixture. Measured: moving the declaration
// below the `mod` list breaks a child that uses a macro — the compiler prints
// `error: cannot find macro `legacy_sessions_complete` in this scope`, with NO error
// code attached (an earlier version of this comment quoted `E0658`, which this
// toolchain never emits for it — the message is bare `error:`), and every failure lands
// in the CHILD (`tests/stage_lifecycle.rs`, which spells
// `SCHEMA_PRE_TASK_BOARD_CONFIG` from these macros; it was `tests/stages.rs` until the
// subject split named in the header above), never in `support.rs` itself. Keep it first.
#[macro_use]
mod support;

mod artifacts;
// The single decider's arm order is this file's central subject, so it mirrors its
// own production sibling. TWO siblings join it by SUBJECT, not by file: ADR 0112's
// 1,000-code-line test gate reddened `advise.rs` at 1,042, and `advise.rs` split the
// way `stages.rs` once did into `stage_lifecycle` + `stage_setters` — `advise_cost`
// owns the settled-cost bank and the ceiling's accumulation, `advise_outcome` owns the
// edge the model chose and the two doors' agreement on it. Each header states its own
// boundary and which tests straddle it.
mod advise;
mod advise_cost;
mod advise_outcome;
// The Archive is its own production sibling (`db/archive.rs`), so it gets its own same-named
// child — the mirror rule names the file, not the verb. Its subject is the ONE slug a slug may
// name (ADR 0124): the fixture column the seed inserts on every board read, the derived `archived`
// read, and the two storage-side refusals that keep the fixture standing.
mod archive;
mod auto_guards;
mod board;
// The Chat tenant's MEMORY store is its own production sibling
// (`db/chat_memories.rs`), so it gets its own same-named child — ADR 0113's mirror
// rule names the file, not the verb. Its subject is the workspace scope (the
// tenant boundary), the caps at the write, and the deliberate absence of the
// cascade its neighbour's child asserts the PRESENCE of.
mod chat_memories;
// The Chat tenant's marker table is its own production sibling
// (`db/chat_sessions.rs`), so it gets its own same-named child (ADR 0113's mirror
// rule names the file, not the verb).
mod chat_sessions;
// The forward-reachability BFS (D8/D15) has its own child because its production
// sibling is its own file — the mirror rule names the file, not the verb.
mod edges;
// The execution-directory side table's own production sibling
// (`db/execution_dirs.rs`), so it gets its own same-named child — ADR 0113's
// mirror rule names the file, not the verb. Its subject is the SEPARATION of
// space identity (`sessions.cwd`) from execution directory: the side table, the
// canonicalizing write, the verbatim read and the identity fallback.
mod execution_dirs;
// The context-directory side table's own production sibling
// (`db/context_dirs.rs`) — the metadata-only Git/Sidebar context directory,
// deliberately separate from the execution directory side table.
mod context_dirs;
// The Lever sync cursor's marker table is its own production sibling
// (`db/lever_sync.rs`), so it gets its own same-named child — ADR 0113's mirror
// rule names the file, not the verb.
mod lever_apply;
mod lever_dirty;
mod lever_replace;
// Replace's review fixes are split by subject rather than accumulated in one test
// file. `lever_replace` owns the core transaction; the scope, reconciliation, and
// dependent-guard siblings own their respective review findings. Shared fixtures are
// isolated in `lever_replace_support` so each subject child stays below the test
// file-size gate without duplicating fixture code.
mod lever_replace_guards;
mod lever_replace_paths;
mod lever_replace_reconcile;
mod lever_replace_review2;
mod lever_replace_review3;
mod lever_replace_review4;
mod lever_replace_scope;
mod lever_replace_support;
mod lever_sync;
mod messages;
mod migrations;
mod open;
mod parent_link;
mod remote_task_sessions;
mod retention;
mod rows;
mod seams;
mod space_sync;
// The desktop-owned Search-provider key store is its own production sibling
// (`db/search_providers.rs`), so it gets its own same-named child (ADR 0113's
// mirror rule names the file, not the verb).
mod search_providers;
// The session→card read (D16) is its own child because its production sibling is
// its own file — the mirror rule names the file, not the verb.
mod session_card;
mod sessions;
// The Scratchpad tenant's marker table is its own production sibling
// (`db/scratchpad.rs`), so it gets its own same-named child (ADR 0113's mirror
// rule names the file, not the verb). Its subject is the TWO reads the re-attach
// and the cap need — the per-Session Space lookup and the per-Space id list.
mod scratchpad;
mod spaces;
// The two SUBJECT children that replaced `stages.rs` — see the header above for
// why they carry subject names and not the production file's name.
mod stage_lifecycle;
mod stage_setters;
// The card-tag subject (the `tags` column's predicate + setter) is its own
// production sibling (`db/tags.rs`), so it gets its own same-named child — the
// mirror rule names the file, not the verb.
mod tags;
mod task_assistant;
mod tasks;
// The generic narrowed-tenant exclusion is its own production sibling
// (`db/tenant_filter.rs`), so it gets its own same-named child. Its filters are
// hand-built in the child — the mechanism names no tenant, so it needs no engine
// to test.
mod tenant_filter;
mod workflow_runs;
mod workflow_v2;
// The STAGE-MIRROR subject child of `db/workflow_v2_mirror.rs` (ADR 0113's same-named
// mirror rule): the edges→stages derivation and the lazy stages→edges seed, plus the
// whole-graph replacement's preserve-and-stamp policy, which is deliberately different
// from the incremental verbs' clearing arm.
mod workflow_v2_mirror;
// The RULES and the loop RUN — the second subject child of `db/workflow_v2.rs`, split
// when this child crossed the test class's 1,000-code-line gate. ADR 0113's mirror rule.
mod workflow_v2_rules;
// The THIRD subject child, mirroring `db/workflow_v2_loop.rs` by name: the loop run's
// COST COUNTER. It exists as its own child because the path it pins — a step carrying a
// card identity — is the one both siblings above left unexercised, which is how a read
// that could not execute shipped green. See that file's header.
mod workflow_v2_loop;
// The Workflows v2 SYNC subject child of `db/workflow_v2_sync.rs` (ADR 0113's
// same-named mirror rule): the paged read-alls, the direct point reads, the pull
// writers with the cross-Space collision guard, the dirty-mark helpers, and the
// pull-time mirror resync that does NOT re-mark `stages` dirty.
mod workflow_v2_sync;
