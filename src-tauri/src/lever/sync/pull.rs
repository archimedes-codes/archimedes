//! THE PULL-ONLY PASS — `SyncEngine::pull_once`, the engine's third pass.
//!
//! This is a subject sibling of [`super::engine`], not more lines inside it: the pull
//! half of a cycle and the standalone pull share ONE composition — capture the dirty
//! queue as versioned acknowledgements BEFORE any write, drain the park through the
//! existing path, then apply every page as it lands — and the pull-only pass is the one
//! place that composition runs with NO push at all.
//!
//! ⚠ **PULL IS NOT A CYCLE WITH THE PUSH REMOVED.** It is a separate engine path with
//! its own composition, and the absence of a push is structural, not a flag:
//!
//! 1. **A DIRTY SNAPSHOT IS CAPTURED BEFORE ANY WRITES.** `take_dirty_snapshot` reads
//!    the whole queue as versioned acknowledgements, so pull write-back cannot clear a
//!    local edit or delete that arrived after the pass began — the same rule
//!    [`SyncEngine::sync_once`] states for its own snapshot.
//! 2. **THE PARK DRAINS FIRST**, through `drain_park_tracked` — the same path a cycle
//!    uses. A record parked for a missing parent is never re-requested by the server
//!    (the pull is forward-only), so the drain is its only re-entry path.
//! 3. **EVERY PAGE IS APPLIED** through `apply_pulled_version_checked`, with the
//!    existing task/artifact conflict behaviour, local-only columns, event flags and
//!    the forward-only cursor CAS — identical to a cycle's pull half.
//!
//! ⚠ **THERE IS NO `take_dirty_entries`, NO SEAL/PUSH AND NO `push_records` PATH
//! HERE.** Pre-existing dirty rows stay on the queue unpushed and unacknowledged; the
//! next cycle pushes them. The caller reports `pushed = 0` and the existing
//! `applied`/`cursor`/`pages` fields — the five-key public outcome contract is
//! unchanged and no deleted/skipped/refused/conflict/parked field is added to it.
//!
//! Pull is INCREMENTAL, not remote-wins: it starts at the stored cursor, applies remote
//! updates/tombstones through the normal apply path, preserves local-only rows and the
//! existing conflict rules, and does not overwrite every local edit.

use super::apply::{apply_pulled_version_checked, apply_pulled_version_checked_protected};
use super::cursor::{Page, DEFAULT_PULL_LIMIT_BYTES};
use super::engine::{SyncCycle, SyncEngine};
use super::SyncError;

impl<'a> SyncEngine<'a> {
    /// One pull-only pass: the park, then every page APPLIED — and NOTHING pushed.
    ///
    /// The composition and its WHYs are this module's header; the method body is the
    /// same three steps a cycle runs, minus the dirty-push step.
    pub async fn pull_once(&self) -> Result<SyncCycle, SyncError> {
        // Capture this before the park and pull awaits, exactly as `sync_once` does:
        // pull acknowledgement must not clear a local edit or delete that arrived
        // after the pass began.
        let pull_queue_snapshot = self.db.take_dirty_snapshot()?;
        let mut cycle = SyncCycle::default();
        // (1) THE PARK, FIRST — the same drain a cycle runs.
        let drained = self.drain_park_tracked().await?;
        cycle.parked_drained += drained.applied;
        cycle.deleted += drained.deleted;
        if let Some(event) = drained.applied_event {
            cycle.merge_applied_event(event);
        }
        // (2) NO DIRTY SET, NO PUSH. ⚠ THIS IS THE WHOLE DIFFERENCE FROM `sync_once`:
        // the queue is read only as a snapshot for acknowledgement and is otherwise
        // left alone. No record or tombstone is sealed or sent.
        // (3) THE PULL, and every page is APPLIED inside the callback — the same
        // hand-over → persist-on-`Ok` → advance-the-local-cursor ordering
        // `pull_pages` guarantees.
        let summary = self
            .pull_pages(DEFAULT_PULL_LIMIT_BYTES, |page| {
                self.apply_page_into_cycle(&mut cycle, page, &pull_queue_snapshot, true)
            })
            .await?;
        cycle.cursor = summary.cursor;
        cycle.pages = summary.pages;
        Ok(cycle)
    }

    /// Apply one pulled page into the cycle accumulator — the callback `pull_pages`
    /// runs per page, shared by the cycle's pull half and this pass so the two can
    /// never drift apart.
    pub(super) fn apply_page_into_cycle(
        &self,
        cycle: &mut SyncCycle,
        page: Page<'_>,
        pull_queue_snapshot: &[crate::storage::LeverDirtyEntry],
        protect_pending: bool,
    ) -> Result<usize, SyncError> {
        let outcome = if protect_pending {
            apply_pulled_version_checked_protected(
                self.db,
                self.user_id,
                &self.vault_key,
                page.records,
                pull_queue_snapshot,
            )?
        } else {
            apply_pulled_version_checked(
                self.db,
                self.user_id,
                &self.vault_key,
                page.records,
                pull_queue_snapshot,
            )?
        };
        cycle.applied += outcome.applied;
        cycle.deleted += outcome.deleted;
        cycle.skipped += outcome.skipped;
        cycle.refused += outcome.refused;
        if let Some(event) = outcome.applied_event() {
            cycle.merge_applied_event(event);
        }
        for space in outcome.affected_spaces {
            if !cycle.affected_spaces.contains(&space) {
                cycle.affected_spaces.push(space);
            }
        }
        cycle.tasks_changed |= outcome.tasks_changed;
        cycle.workflows_changed |= outcome.workflows_changed;
        cycle.conflicts.extend(outcome.conflicts);
        Ok(outcome.applied)
    }
}
