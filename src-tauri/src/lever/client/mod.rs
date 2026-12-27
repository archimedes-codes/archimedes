//! The typed HTTP edge over lever v1, and the pairing claim.
//!
//! ONE METHOD PER ROUTE THIS INTEGRATION CALLS, and one [`LeverError`] variant per
//! STATUS A CALLER MUST BRANCH ON. Every route is real: lever's `ARCHITECTURE.md:422`
//! records that nothing under `/v1` is a seam any more, and
//! `grep -rn StatusNotImplemented --include='*.go' . | grep -v _test.go` returns
//! nothing, so there is no 501 to anticipate — a route answers what it answers.
//!
//! EVERY FACT HERE IS READ FROM THE LEVER CHECKOUT at `cdc2e46`, and the table below
//! names the file and line each one came from, because the alternative is a prose
//! table somebody had to transcribe:
//!
//! | rule | lever source (`cdc2e46`) |
//! |---|---|
//! | branch on the STATUS, never the message text | `docs/api-v1.md:118-123` ("There is no machine-readable error code anywhere in v1") |
//! | every failure body is `{"error":"…"}` | `internal/server/respond.go:126-131` (`errorBody`) |
//! | `Authorization: Bearer` and nothing else | `internal/auth/pairing.go:354-368` (`bearerToken`, `strings.EqualFold(scheme, "Bearer")`) |
//! | never a trailing slash | `internal/server/routes.go:141-212` (measured: `POST /v1/notifications/` answers **503** to a VALID credential) |
//! | the claim's four arm statuses | `internal/server/handlers_pairing.go:236-283` |
//! | the settings ETag and `If-Match` CAS | `internal/server/handlers_settings.go:299-329`, `settings_service.go:216-314` |
//! | the sync wire types | `sync_records_wire.go`, `sync_pull_wire.go` |
//! | the vault route's 200-miss and 204-write | `internal/server/handlers_sync_vault.go:294-303`, `:345-350` |
//! | the notification 202 / 204 pair | `internal/server/handlers_notifications.go:542`, doc at `:447` |
//! | `last_used_at` is stamped on every authenticated request | `internal/store/store_device_lookup.go:34-38` |
//! | the pairing code's prefix and alphabet | `internal/auth/pairing.go:45`, `:234-241` (`mint`) |
//!
//! # THE UNIT IS SPLIT BY SUBJECT
//!
//! This file held all three subjects until it broke the 800-code-line ratchet at
//! 1,567 (600 production + 967 inline tests). It is now the barrel, and the three
//! subjects are the siblings named after them:
//!
//! * [`types`] — the wire types and every [`LeverError`] variant with its doc. The
//!   part every other task imports, declarations only, one screen.
//! * [`http`] — the `LeverClient` impl: one method per route, the `reqwest`
//!   builder, the redirect policy, the status→variant mapping, and the route-path
//!   constants those methods spend.
//! * [`tests`] — the status taxonomy, driven through a real socket, mirrored one
//!   child per production sibling the way `storage/db/tests/` mirrors
//!   `storage/db/`.
//!
//! `pub mod client;` in [`super`] is satisfied by this file unchanged — a
//! `client/mod.rs` is the module — so the split widened no path and no caller had
//! to move.
//!
//! The re-exports below are the whole of this file's job as production code: the
//! module's own doc is the ONE place the lever source table is written, and a
//! caller who wants a type does not have to know which sibling declares it.

pub mod control;
pub mod http;
pub mod types;

// The test tree is declared here and not in `http.rs`: a child module may not
// declare a sibling's module, and `tests/` is the mirror of this whole `client/`
// unit rather than of either production sibling alone. `#[cfg(test)]` keeps it out
// of every non-test build, so `http.rs` reaches into it only from its own tests.
#[cfg(test)]
mod tests;

pub use control::{
    ControlBeatRequest, ControlBeatResponse, ControlCommand, ControlTarget, RecentCommand,
};
pub use types::{
    CurrentDevice, LeverError, Manifest, NotificationKind, NotificationOutcome, PullPage,
    PushRecord, PushResult, SettingsRead, SettingsWrite, SnapshotCreate, SnapshotPage,
    VaultKeyRead, VaultPut, VaultRead, PAIRING_CODE_LEN, PAIRING_CODE_PREFIX,
};
