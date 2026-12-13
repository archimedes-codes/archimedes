---
status: accepted
date: 2026-12-13
superseded-by:
---

# External ACP harnesses are supervised alongside Fulcrum and driven by the unified model picker

ADR 0022 retired the first-generation `pi --mode rpc` integration so the desktop could standardize on the in-process `fulcrum-harness` engine (later isolated into Worker processes by ADR 0025). Users now want to drive external coding-agent harnesses — starting with Google Antigravity (`agy acp`) and extending to any Agent Client Protocol (ACP) CLI — without duplicating model catalogs, adding a separate harness-selection flow, or coupling `fulcrum-harness` to external runtimes.

**Decision:** Add a desktop-side ACP Supervisor subsystem (`src-tauri/src/agent/acp/` + `src-tauri/src/agent/session/external.rs`) alongside `WorkerManager`, driven entirely through Archimedes' existing unified model picker (`<harnessId>/<modelId>`):

1. **Zero changes to `fulcrum-harness` or the UI transcript contract.** `AcpSessionManager` speaks ACP JSON-RPC 2.0 (`protocolVersion: 1`) over stdio and translates `session/update` notifications directly into Archimedes' frozen `session-update` (`AcpSessionUpdate`) frames, SQLite `messages` display-transcript rows, and `permission-request` events.
2. **Model-driven routing.** Enabled entries in `Settings.external_harnesses` (`externalHarnesses` in `settings.json`) probe their ACP binary (`initialize` + `session/new`) and contribute `Model` entries tagged `api: Some("acp")` into `EffectiveCatalog`. Selecting a model in the picker selects both the harness and the model.
3. **Same-harness live switches + cross-harness mid-session handoff.**
   - Switching models within the same ACP harness forwards `session/set_config_option` live.
   - Switching across harnesses mid-session (Fulcrum ↔ ACP, or ACP A ↔ ACP B) cleanly closes the previous backend while preserving the Archimedes session row and SQLite `messages`, updates `sessions.harness_id`, and injects a bounded context-handoff preamble (`agent/acp/handoff.rs`) on the next user prompt while keeping the persisted user bubble clean.
4. **Additive, backwards-compatible schema.** `sessions` gains two nullable columns (`harness_id TEXT`, `external_session_id TEXT`); existing sessions stay `NULL` (native Fulcrum).

## Consequences

- **ADR 0022 is amended, not reverted:** `fulcrum-harness` remains the default native harness and the `pi-archimedes` bridge/seeding stays dead; external harnesses enter only via the standard ACP stdio protocol and explicit user configuration in Settings.
- **No startup subprocess overhead:** when `externalHarnesses` is empty (the default), zero ACP processes are spawned during boot or `list_models`.
- **Cross-harness context is display-transcript fidelity:** ACP has no standard API to import/export raw provider tool state across harnesses, so mid-session cross-harness switches rely on the Supervisor's persisted `messages` transcript (`DEFAULT_HANDOFF_MAX_CHARS = 24_000`).
