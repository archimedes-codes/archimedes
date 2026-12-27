//! THE SYNC-PASS GATE — one async mutex per `Db` that serialises every corpus pass.
//!
//! Seed, Cycle, Pull and Replace all go through this ONE gate: [`lever::sync::run_once`]
//! acquires it for the complete Seed/Cycle/Pull operation, and Replace's separate command
//! acquires the same gate before its fetch/stage/apply sequence. Two passes on the same
//! managed `Arc<Db>` therefore cannot overlap, which is exactly the serialization the
//! stale-pass cursor rewind needed.
//!
//! ⚠ **WHY A GATE ON THE `Db` AND NOT A MODULE-LEVEL ONE.** Production shares a single
//! managed `Arc<Db>` through the command, the loop, the HTTP driver and the pre-dispatch
//! path, so a gate stored on the `Db` is shared by every caller. Fresh test-only `Db`
//! instances have independent gates and must not be used to simulate shared production
//! state.
//!
//! ⚠ **THE GATE IS `tokio::sync::Mutex`, NOT THE CONNECTION'S `StdMutex`.** The SQLite
//! connection mutex is held only for the duration of each synchronous statement and is
//! NEVER held across a network `.await` — holding it across an await would make the
//! future non-`Send` and stall every other writer. The pass gate is a separate, async
//! lock held for the whole pass. The guard is a `tokio::sync::MutexGuard`, which IS
//! `Send` — safe to hold across the pass's network awaits.

use tokio::sync::Mutex as TokioMutex;

/// The per-`Db` sync-pass gate: a `tokio::sync::Mutex<()>` newtype.
///
/// Acquire it with `.lock().await` at the start of a corpus pass and hold the guard for
/// the complete fetch/stage/apply sequence. `Db::sync_pass_gate()` hands out the one
/// gate this `Db` owns.
pub struct SyncPassGate {
    inner: TokioMutex<()>,
}

impl SyncPassGate {
    /// A fresh, uncontended gate.
    pub(super) fn new() -> Self {
        Self {
            inner: TokioMutex::new(()),
        }
    }

    /// Lock the gate, holding the guard for the whole pass.
    pub async fn lock(&self) -> TokioMutexGuard<'_> {
        self.inner.lock().await
    }

    /// Try to lock the gate without waiting — the pin's probe for "another pass holds
    /// it".
    pub fn try_lock(&self) -> Result<TokioMutexGuard<'_>, tokio::sync::TryLockError> {
        self.inner.try_lock()
    }
}

/// The guard `SyncPassGate::lock` / `try_lock` return: `Send`, so it may be held across
/// the pass's network awaits.
pub type TokioMutexGuard<'a> = tokio::sync::MutexGuard<'a, ()>;
