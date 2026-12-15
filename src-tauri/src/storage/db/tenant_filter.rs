//! The ONE generic narrowed-tenant session exclusion.
//!
//! A narrowed tenant is a session that exists, is resumable by its own surface, and
//! must be INVISIBLE to the Spaces sidebar. It cannot be hidden in the frontend:
//! `src/lib/storedSessionRows.ts` partitions the `list_sessions` snapshot by
//! `archived` and live-ids with no `cwd` filter, so a row that reaches the frontend
//! is filed into the store whatever the frontend wants. The exclusion is therefore
//! a server-side one, and it happens in exactly two places:
//!
//!   * `agent/session/mod.rs::SessionManager::list_sessions` — the sidebar's snapshot;
//!   * `commands/history.rs::session_recency_rows_filtered` — the recency read that
//!     feeds the same list's ordering.
//!
//! Both shipped tenants (Task Assistant, Mail) solved that by hand-copying a
//! `retain` block into each site, and the two copies must agree — which
//! `db/sessions.rs` calls "the contract" and two parity tests assert. This module
//! replaces the copies with one mechanism, so a third tenant is one `TenantFilter`
//! entry rather than two remembered edits.
//!
//! ## The two call sites are NOT symmetric, and that shapes the API
//!
//! `list_sessions` filters `archimedes_codes_harness::store_rows::SessionRow`, which carries
//! `id` AND `cwd`. `session_recency_rows_filtered` filters
//! [`super::rows::SessionRecency`], whose fields are `session_id`,
//! `last_active_at`, `sort_order` — **no `cwd` at all**. So one
//! `cwd_of: impl Fn(&T) -> &str` accessor cannot serve both, and the module splits
//! accordingly: [`apply_tenant_exclusions_by_cwd`] for a row type that carries its
//! cwd, and [`fold_cwd_exclusions`] + [`apply_tenant_exclusions`] for one that does
//! not — the fold resolves each filter's `cwd_keys` into ids through the database
//! first, so the plain id-only retain left behind is complete.
//!
//! ⚠️ **That is a real behavioural difference, not only a shape difference.**
//! [`Db::session_cwds`] filters `is_subagent = 0`, while `list_sessions`' inline
//! `cwd` test sees every row `db.list_sessions()` returns. Folding through
//! `session_cwds()` can therefore resolve **fewer** ids than the inline test would
//! exclude. For the recency surface this is already true of the shipped Mail code
//! (`history.rs` builds its workspace id set from `session_cwds()` today), so this
//! module inherits the asymmetry rather than introducing it — and `db/mod.rs`'s
//! `session_recency` docblock is the reason it stays that way: the recency key set
//! is REQUIRED to equal `list_sessions(true)`'s key set, and both are `is_subagent
//! = 0`, so a Subagent row is in no set either filter is ever handed. The
//! consequence is recorded rather than papered over: the two paths agree on every
//! row either surface can return, and they are not the same computation.
//! `the_subagent_row_in_the_private_workspace_is_the_two_paths_one_difference`
//! (`db/tests/tenant_filter.rs`) pins which side a Subagent row lands on.
//!
//! ## What this module deliberately is NOT
//!
//! It builds no filters. A filter set must be **derived** at the call site, never
//! hand-maintained or cached: both call sites already run inside `spawn_blocking`
//! and already read the marker tables today, so a cached copy on `Db` would be a
//! second source of truth with a staleness window — precisely the bug class the
//! parity tests exist to catch. The builder lives with the tenants that own it.

use std::collections::HashSet;
use std::path::Path;

use super::{Db, DbError};

/// One narrowed session tenant's exclusion evidence.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TenantFilter {
    /// The marker table's ids, PLUS any ids resolved from `cwd_keys` by a caller
    /// whose row type has no `cwd` field (see [`fold_cwd_exclusions`]).
    pub session_ids: HashSet<String>,
    /// The private workspace's cwd spellings, or `None` for a tenant with no private
    /// directory (a Space-scoped tenant cannot have one — its cwd is a real Space,
    /// and excluding by cwd there would hide the user's own work).
    ///
    /// Consumed by [`apply_tenant_exclusions_by_cwd`] directly and by
    /// [`fold_cwd_exclusions`], which turns it into ids. A tenant whose workspace
    /// does not resolve on disk passes `Some(vec![])` (or `None`): both are the
    /// fail-OPEN spelling, and neither may empty the list.
    pub cwd_keys: Option<Vec<String>>,
}

/// The cwd rule, in ONE place so both filter paths agree on it by construction.
///
/// Path EQUALITY, never a prefix test: a private directory `/app/chat` must not
/// hide a Space at `/app/chat-room`, and a row whose cwd merely starts with a key is
/// a different directory. It deliberately does not canonicalise `cwd` either — the
/// choice both private-workspace tenants state for themselves
/// (`agent/session/chat_workspace.rs` and `agent/session/mail_workspace.rs`), because
/// a row whose cwd needs canonicalizing to match is a row whose cwd no longer
/// resolves, and the resume path already refuses that. A tenant that has both
/// spellings of its directory (the raw configured path and the canonicalised one)
/// lists both in `cwd_keys` and this function matches either.
pub(crate) fn cwd_matches(keys: &[String], cwd: &str) -> bool {
    if keys.is_empty() {
        return false;
    }
    let cwd = Path::new(cwd);
    keys.iter().any(|key| Path::new(key) == cwd)
}

/// Excludes every row a filter claims, for a row type that CARRIES its cwd
/// (`archimedes_codes_harness::store_rows::SessionRow`).
///
/// A row survives when its id is in no filter's `session_ids` **and** its cwd
/// matches no filter's `cwd_keys`. Both empty cases are no-ops: an empty `filters`
/// slice (no tenant wired at all) and a filter whose `cwd_keys` is `None` or empty
/// each exclude nobody, because a tenant whose own store is unwired must not empty
/// the whole list.
pub fn apply_tenant_exclusions_by_cwd<T>(
    rows: &mut Vec<T>,
    filters: &[TenantFilter],
    id_of: impl Fn(&T) -> &str,
    cwd_of: impl Fn(&T) -> &str,
) {
    if filters.is_empty() {
        return;
    }
    rows.retain(|row| {
        let id = id_of(row);
        if filters.iter().any(|f| f.session_ids.contains(id)) {
            return false;
        }
        let cwd = cwd_of(row);
        !filters
            .iter()
            .any(|f| cwd_matches(f.cwd_keys.as_deref().unwrap_or_default(), cwd))
    });
}

/// Resolves each filter's `cwd_keys` into ids through the database and folds them
/// into that filter's `session_ids`, so a plain id-only retain is then complete —
/// the step a caller whose row type carries no `cwd` (`SessionRecency`) has to take
/// before [`apply_tenant_exclusions`] can be the whole filter.
///
/// A filter with `cwd_keys: None` or an empty `cwd_keys` is left exactly as it was:
/// "no private directory" and "private directory does not resolve" both mean
/// nothing to exclude, and treating either as "exclude everything" would hide every
/// ordinary coding Session.
///
/// The `session_cwds()` read is skipped entirely when no filter carries cwd keys,
/// so a set of Space-scoped tenants costs one database read, not two.
///
/// ⚠️ `session_cwds()` filters `is_subagent = 0`; see the module header for what
/// that costs this path and why it is the shipped behaviour already.
pub fn fold_cwd_exclusions(db: &Db, filters: &mut [TenantFilter]) -> Result<(), DbError> {
    if !filters
        .iter()
        .any(|f| f.cwd_keys.as_ref().is_some_and(|k| !k.is_empty()))
    {
        return Ok(());
    }
    let cwds = db.session_cwds()?;
    for filter in &mut *filters {
        let Some(keys) = filter.cwd_keys.as_deref() else {
            continue;
        };
        if keys.is_empty() {
            continue;
        }
        let resolved: Vec<String> = cwds
            .iter()
            .filter(|(_, cwd)| cwd_matches(keys, cwd))
            .map(|(id, _)| id.clone())
            .collect();
        filter.session_ids.extend(resolved);
    }
    Ok(())
}

/// Excludes every row whose id a filter claims — the id-only filter, used by the
/// recency surface AFTER [`fold_cwd_exclusions`] has folded whatever cwd evidence
/// exists into ids.
///
/// An empty `filters` slice is a no-op, for the same reason the cwd variant states:
/// an unwired tenant fails open on its own filter and excludes nobody.
pub fn apply_tenant_exclusions<T>(
    rows: &mut Vec<T>,
    filters: &[TenantFilter],
    id_of: impl Fn(&T) -> &str,
) {
    if filters.is_empty() {
        return;
    }
    rows.retain(|row| {
        let id = id_of(row);
        !filters.iter().any(|f| f.session_ids.contains(id))
    });
}
