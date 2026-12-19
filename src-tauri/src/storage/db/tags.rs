//! The **tag** subject of `db`: the `tasks.tags` column's grammar predicate,
//! its comma-joined cell encoding, and the refusing setter both doors reach.
//! A new subject sibling on ADR 0113's split-on-a-subject-boundary rule — the
//! same rule that gave `artifacts` and `stages` their own files.
//!
//! WHY THE RULE REFUSES AND NEVER CLEANNS: a tag is a KEY, and the repo states//! the rule for keys at `commands/tasks.rs` — *"a mangled key is a different
//! key, and silently renaming a document the caller asked for is the same class
//! of lie as writing a title nobody typed."* The predicate mirrored here is
//! [`Db::artifact_key_is_well_formed`] exactly in shape, and the ownership rule
//! it follows is the one `db/artifacts.rs` states: the predicate lives in
//! storage and `commands/` imports it, never the reverse.
//!
//! WHY THE GRAMMAR IS LOAD-BEARING AND NOT COSMETIC: a tag is resolved by a
//! `#` Mention token, so it must survive that tokenizer
//! (`TASK_MENTION_RE` in `src/lib/skills.ts` is the shape it has to survive),
//! and it is interpolated into the expansion block the same way an artifact key
//! is (ADR 0100's argument, one field over).
//!
//! The setter takes a RAW comma-separated `&str` and owns the split-and-trim
//! ITSELF — the Tauri command and the host verb are two doors, and two doors
//! that each normalised for themselves would write different spellings of the
//! same intent (`"a, b"` vs `"a,b"`). Neither caller trims. If you are reading
//! this because you are about to add a trim in a CALLER: do not. It is here.

use rusqlite::params;

use archimedes_codes_harness::clock::now_ms;

use crate::lever::schema::RecordKind;

use super::lever_dirty::{syncable_task_record_id, LeverMarker};
use super::{BoardError, Db};

impl Db {
    // ── Card tags (`tasks.tags`) ─────────────────────────────────────────────

    /// Does `raw` match the tag grammar `[a-z0-9][a-z0-9-]{0,39}`?
    ///
    /// A PREDICATE, not a validator: it refuses and never cleans. Mirrors
    /// [`Db::artifact_key_is_well_formed`] for the same reason (a mangled key is
    /// a DIFFERENT key) and uses the same grammar for the same reason: a tag is
    /// resolved by a `#` Mention token, so it must survive that tokenizer. The
    /// cap is BYTES, like the artifact cap — a multi-byte character is outside
    /// the alphabet before the cap is ever reached, so the two never disagree
    /// about what a 40-byte tag is.
    ///
    /// An associated function and not a free function, so both doors reach ONE
    /// spelling: `set_task_tags` below calls `Self::tag_is_well_formed`, and a
    /// caller in `commands/` or `agent/host_tools` calls the same name.
    ///
    /// THE GRAMMAR IS THE MENTION TOKENIZER'S, NOT THE ARTIFACT KEY'S, and the
    /// difference is one hyphen rule. [`Db::artifact_key_is_well_formed`] allows
    /// any run of `[a-z0-9-]` after a `[a-z0-9]` first byte, so `a--b` and
    /// `auth-` pass it; a `#` Mention token (`TASK_MENTION_RE` in
    /// `src/lib/skills.ts`: `[a-z0-9]+(?:-[a-z0-9]+)*`) does NOT — a hyphen must
    /// SEPARATE two alphanumeric runs, never lead, trail or double. The plan's
    /// own rationale ("a tag is resolved by a `#` Mention token, so it must
    /// survive that tokenizer") and its refusal table (`a--b`, `-auth`, `""`
    /// refused) both name this shape, so the table is what ships:
    /// `[a-z0-9]([a-z0-9-]*[a-z0-9])?` with every hyphen-separated segment
    /// alphanumeric.
    pub fn tag_is_well_formed(raw: &str) -> bool {
        let shape_ok = match raw.as_bytes().first() {
            Some(b'a'..=b'z' | b'0'..=b'9') => {
                raw.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    // Every hyphen-separated segment is alphanumeric — the
                    // tokenizer's `(?:-[a-z0-9]+)*` arm. This one check covers
                    // the leading hyphen (`-auth` has an empty first segment),
                    // the trailing hyphen (`auth-` has an empty last segment)
                    // and the embedded double (`a--b` has an empty middle).
                    && raw.split('-').all(|segment| {
                        !segment.is_empty()
                            && segment
                                .bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    })
            }
            // No first character at all (the empty tag), so the "first is
            // [a-z0-9]" clause cannot be satisfied.
            _ => false,
        };
        shape_ok && raw.len() <= 40
    }

    /// Parse one raw `tasks.tags` cell into its tag list.
    ///
    /// LENIENT ON READ, on purpose: the cell is TEXT a person or a future
    /// migration can hand-edit, and a board READ must not crash on it — the
    /// same leniency `stages.next_outcomes`' JSON gets (its
    /// `lenient_next_outcomes` answers `None` on unparseable input rather than
    /// failing the read). Empty segments are DROPPED, not parsed as empty tags,
    /// so `"a,,b,"` reads as `["a", "b"]` and a stray trailing comma is invisible.
    pub fn parse_tags(raw: Option<&str>) -> Vec<String> {
        raw.unwrap_or("")
            .split(',')
            .filter(|segment| !segment.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Encode a tag list into its cell form: comma-joined, insertion order,
    /// no trailing comma, no spaces. `None` for an EMPTY slice — the empty list
    /// is NULL, never `""`, because `""` would be a WRITE of an empty tag list
    /// and the repo's rule that `""` is a WRITE and not a clear makes that
    /// distinction load-bearing.
    pub fn encode_tags(tags: &[String]) -> Option<String> {
        if tags.is_empty() {
            return None;
        }
        Some(tags.join(","))
    }

    /// Set a card's tags from a RAW comma-separated string, returning the
    /// re-read row.
    ///
    /// THE SPLIT-AND-TRIM LIVES HERE AND NOWHERE ELSE. This takes the raw text
    /// (`"a, b"` and `"a,b"` are the same intent) and owns the normalisation:
    /// split on `,`, trim each segment, drop empties, then refuse any survivor
    /// outside [`Db::tag_is_well_formed`]. Two doors reach this one setter —
    /// the Tauri command and the host verb — and if each caller normalised for
    /// itself they would write different spellings of the same intent. NEITHER
    /// CALLER TRIMS; the obvious place for the next contributor to put a trim
    /// is the caller, and it is wrong there.
    ///
    /// The refusals run BEFORE the lock and before the existence check, exactly
    /// as [`Db::write_artifact`] runs its key/size refusals before its lock, so
    /// "a rejection writes NOTHING" holds for every door, not just the one
    /// behind a command. A grammar-bad tag on a MISSING card is therefore
    /// `BadTaskTag`, not `MissingTask` — the grammar is the cheaper fact and
    /// the caller's own mistake.
    ///
    /// NOT routed through `FieldPatch`: `FieldPatch::value()` returns a single
    /// `&'a str`, and a tag LIST does not fit that type. A separate setter also
    /// keeps `edit_task`'s `touched == 0` single-reading argument intact — its
    /// `CASE` arms "cannot fail", which a JSON-encoding arm would break.
    pub fn set_task_tags(&self, task_id: &str, raw: &str) -> Result<super::TaskRow, BoardError> {
        // Split, trim, drop empties — THE normalisation, here and only here.
        let tags: Vec<String> = raw
            .split(',')
            .map(str::trim)
            .filter(|segment| !segment.is_empty())
            .map(str::to_string)
            .collect();
        // EVERY refusal runs BEFORE the lock, so a rejection touches no
        // connection at all.
        for tag in &tags {
            if !Self::tag_is_well_formed(tag) {
                return Err(BoardError::BadTaskTag {
                    tag: tag.to_string(),
                });
            }
        }
        let guard = self.conn.lock().expect("db mutex poisoned");
        // The existence check, one lock with the write below (the
        // `create_task` two-statements-one-guard rule: split them and a delete
        // could slip between).
        let exists: Option<i64> = match guard.query_row(
            "SELECT 1 FROM tasks WHERE id = ?1",
            params![task_id],
            |row| row.get::<_, i64>(0),
        ) {
            Ok(one) => Some(one),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e.into()),
        };
        if exists.is_none() {
            return Err(BoardError::MissingTask(task_id.to_string()));
        }
        // One fixed-arity UPDATE — no `CASE`, no encoding that can fail — and
        // `touched == 0` keeps its single reading (no row matched `WHERE id`).
        let touched = guard.execute(
            "UPDATE tasks SET tags = ?2, updated_at = ?3 WHERE id = ?1",
            params![task_id, Self::encode_tags(&tags), now_ms(),],
        )?;
        // THE SYNC MARKER, and this is one of the two the plan's first draft MISSED.
        // `set_task_tags` moves `updated_at` without a dirty row, which is worse than
        // merely unsynced: this task's own conflict comparison reads `updated_at`, so a
        // tag edit that never pushed lets a pulled OLDER row win a comparison against a
        // stamp nothing ever sent. Marked under the same guard, for the reason
        // `create_task`'s marker states.
        let space_path: String = guard.query_row(
            "SELECT space_path FROM tasks WHERE id = ?1",
            params![task_id],
            |row| row.get(0),
        )?;
        // Same rule as `create_task`: an unnameable row saves and does not mark.
        if let Some(record) = syncable_task_record_id(&space_path, task_id) {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Task))?;
        }
        drop(guard);
        if touched == 0 {
            return Err(BoardError::MissingTask(task_id.to_string()));
        }
        // Re-read rather than rebuild: the row that comes back IS the row that
        // is stored, so a DDL default can never drift from what the caller
        // sees — the `create_task`/`edit_task` convention.
        self.get_task(task_id)?
            .ok_or_else(|| BoardError::MissingTask(task_id.to_string()))
    }
}
