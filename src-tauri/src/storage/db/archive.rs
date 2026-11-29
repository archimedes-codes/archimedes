//! The **Archive** subject of `db`: the one **Stage** slug a slug may name, the fixture column the
//! seed inserts on every board read, and the predicate every other module asks instead of
//! re-spelling a comparison (ADR 0124).
//!
//! THREE ITEMS, small on purpose — AGENTS.md's rule is to put the seam in a small file, and this is
//! the seam for a fact that must have exactly one owner. A fourth item would mean the Archive has
//! started doing something rather than simply being a column.
//!
//! WHY A FILE AND NOT A SIXTH `DEFAULT_STAGES` ENTRY, or a constant beside each use. A sixth seed
//! entry would make the column reachable only on a FRESH Space — the exact failure ADR 0124's
//! "Existing Spaces gain the column on their next board read, with no migration" exists to prevent,
//! because `seed_default_stages`'s `count > 0` early return has never healed an existing Space. And
//! a bare `slug == "archive"` at each call site is a fact with as many owners as there are call
//! sites, which is how a slug constant silently acquires a fifth spelling.
//!
//! WHY THE SLUG IS LOAD-BEARING AT ALL. This repo's glossary says the five defaults "are only the
//! SEED a Space gets on first read — which is why nothing may key off a slug as though it were a
//! constant". ADR 0124 qualifies that for this ONE slug and nothing else: a **Stage**'s launch Skill
//! stays owned by `on_enter_skill`, its routing by `next_slugs`, its position by `sort_order` and
//! its readiness by `auto`, all four read from the row and none from a name. The danger the rule
//! guards against — a slug moving under a `tasks.stage_slug` reference that has no foreign key —
//! cannot reach this slug, because `rename_stage` writes `label` alone: the slug is FROZEN, so a
//! Space that calls its column `Graveyard` still keys on `archive`. Adding a second load-bearing
//! slug is a new ADR, not an extension of this one.

use rusqlite::{params, Connection};

use super::BoardError;

/// The one **Stage** slug a slug may name (ADR 0124). Every other board concept reads its launch
/// Skill from `on_enter_skill`, its routing from `next_slugs`, its position from `sort_order` and
/// its readiness from `auto`; this is the single exception, and adding a second is a new ADR.
/// The TS mirror is `ARCHIVE_STAGE_SLUG` in `src/lib/archiveStage.ts`. There is deliberately NO
/// cross-language source-text pin between the two: `src/lib/ipc/events.test.ts:16-24` records that
/// shape as retired. Each side pins its own literal against the same string instead.
pub const ARCHIVE_SLUG: &str = "archive";

/// Is this slug THE Archive? The one owner of the comparison, so a call site names the question
/// rather than re-deriving it from the const.
///
/// A function and not `slug == ARCHIVE_SLUG` at each site for the same reason `space_key` exists in
/// `seams.rs`: the moment the fact has two spellings, one of them can be edited. It is `pub(crate)`
/// and not `pub` because it is an internal discriminator, not crate API — and `storage` never names
/// `crate::agent`, so nothing above `storage/` needs to ask this question of a slug today
/// (`db/advise.rs`'s header records that edge as measured).
pub(crate) fn is_archive_slug(slug: &str) -> bool {
    slug == ARCHIVE_SLUG
}

/// Insert the Archive column for one Space if it is not there, and nothing else.
///
/// SEED, NOT MIGRATION: no `gate()` call, no `ALTER`, no `TRIGGER`. ADR 0124 measured both spellings
/// that would *store* archived-ness and refused both (a `STORED` generated column cannot be added to
/// an existing table at all; a trigger-backed mirror would be this repo's first `TRIGGER` among 22
/// column-add `gate()`s, bought for a fact the read can compute). The Archive is therefore one row
/// of `stages` that the seed guarantees, and archived-ness is a value the `SELECT` derives — see
/// [`TASK_COLUMNS`](super::rows::TASK_COLUMNS).
///
/// IDEMPOTENCE comes from the schema, not from a flag or a marker column: `stages` is keyed
/// `PRIMARY KEY (space_path, slug)`, so `INSERT OR IGNORE` is a no-op on every read after the
/// first. That is what lets this run on EVERY board read rather than exactly once, which is in turn
/// what makes [`delete_stage`](super::Db::delete_stage) have to refuse this slug — a permitted
/// delete would revive the column on the next read, and a column that returns after you delete it is
/// a bug report.
///
/// WHY RE-READING `MAX(sort_order)` IS HARMLESS HERE, even though this runs on every read: the read
/// happens BEFORE the insert, so on a Space that already has the Archive the `MAX` includes that
/// row's own `sort_order`, the computed `next` is one past the bottom, and the `OR IGNORE` discards
/// the row that would have carried it. The cost is one indexed aggregate on the Space's own rows —
/// a handful of rows, on a read that already runs four statements — and the alternative (probing
/// for the slug first, then reading `MAX` only when it is missing) is a second round trip to save an
/// aggregate SQLite is not going to notice.
///
/// `on_enter` is absent from the column list so the DDL's `DEFAULT 'none'` stays the single source
/// of that value — exactly what `seed_default_stages`' loop does for the five — and `auto` is absent
/// so the DDL's `DEFAULT 0` governs. Both absences are load-bearing rather than tidy: the column
/// ships with no boost and NOT auto-advancing, so an upgrade archives nothing on its own.
pub(super) fn seed_archive_stage(
    conn: &mut Connection,
    space_path: &str,
) -> Result<(), BoardError> {
    // `sort_order` is the bottom-join idiom `create_stage` uses, so at the MOMENT it is
    // seeded the Archive lands BELOW every column the Space already has — and it is not
    // pinned there: `create_stage` takes the same `MAX + 1`, so a column added later
    // lands below it, and `reorder_stages` writes any order the board editor is handed.
    // A Space that made its own "Archive" keeps its own row.
    let next: i64 = conn.query_row(
        "SELECT COALESCE((SELECT MAX(sort_order) FROM stages WHERE space_path = ?1), -1) + 1",
        params![space_path],
        |row| row.get(0),
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO stages (space_path, slug, label, sort_order, on_enter_skill) \
         VALUES (?1, ?2, ?3, ?4, NULL)",
        params![space_path, ARCHIVE_SLUG, "Archive", next],
    )?;
    Ok(())
}
