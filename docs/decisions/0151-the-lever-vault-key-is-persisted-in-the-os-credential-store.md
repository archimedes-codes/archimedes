---
status: accepted
date: 2026-12-31
superseded-by:
---

# The lever vault key is persisted in the OS credential store, behind a synchronous seam with a vendored Linux D-Bus transport

**Full name, for every reference:** `0151-the-lever-vault-key-is-persisted-in-the-os-credential-store.md`.

## The decision

The random 32-byte vault key `WK` defined by ADR 0149 may be persisted locally only in the operating system's credential store. It is never written to SQLite, the device JSON, the settings document, a log line, or an IPC outcome. The password is used to unwrap the server-held wrap and is never persisted by this feature.

`src-tauri/src/lever/vault_keyring.rs` defines the synchronous `VaultKeyring` seam with `save`, `load`, and `delete` operations. `OsVaultKeyring` is the production implementation; tests use in-memory, no-op, or failing doubles and therefore do not need a desktop credential service.

## Platform backends and native requirements

The `keyring` dependency is pinned to `=3.6.3` with default features disabled and these features enabled:

- Linux: `sync-secret-service` with `crypto-rust` selects the Secret Service protocol and Rust cryptography. This is **not** a pure-Rust or native-library-free backend: its synchronous transport uses `dbus-secret-service` → `dbus` → `libdbus-sys`, and therefore native libdbus.
- macOS: `apple-native` selects the native Keychain through `security-framework`.
- Windows: `windows-native` selects the native Credential Manager through `windows-sys`.
- All platforms: `vendored` forwards to the selected backend's vendored support. On Linux it forwards through `dbus-secret-service` and `dbus` to `libdbus-sys/vendored`, so the native libdbus library is built from the crate sources rather than discovered through the host's `pkg-config` metadata. This keeps Linux builds self-contained; it does not remove the runtime need for a working Secret Service and D-Bus session when persistence is used.

No async Secret Service backend, OpenSSL cryptography backend, or Linux keyutils backend is selected. The vault-key operations remain synchronous and run on blocking threads.

## Account identity and failure semantics

The keyring account name is SHA-256 over the normalized Lever base URL (trailing slashes stripped) and the owner hint, encoded as unpadded base64url. The token and pairing timestamp are deliberately excluded so token rotation and re-pairing retain the same account identity. Different owners on one host have different entries.

- Loading an absent entry answers `Ok(None)`, mapped from `keyring::Error::NoEntry`.
- A present value whose length is not exactly 32 bytes is `Err(VaultKeyringError::Invalid)`; it is refused rather than truncated or padded.
- Deletion is idempotent: deleting an absent entry is `Ok(())`.
- Keyring failures are logged without key bytes and do not fail enrolment, unlock, or application startup. The in-memory key remains authoritative for the current process.

## Restore and Lock serialization

Each owner has a generation and a restore-blocked state in the process-global vault-key store. A restore captures the generation before its blocking keyring load. Insertion revalidates the generation and restore permission under the store lock, and the missing-key check and insertion share that critical section.

Lock and re-pair cleanup invalidate the owner and clear memory **before** deleting the persistent entry. This prevents both an already-blocked restore and a restore started during deletion from reinserting an old key. A successful unlock or enrolment write advances the generation, clears the restore block, and writes the new key under the same serialization. The startup restore and the sync-loop fallback both use this guarded restore path; the fallback remains available when the startup restore has not completed.

## What this decision does not change

ADR 0149's random-key generation, password-derived wrapping key, AES-GCM framing, AAD layout, marker, and irreversible-wrap limits are unchanged. This ADR decides only local persistence, backend packaging, and restore/Lock serialization; it adds no wire format and no server route.

## Considered options

- **Use a pure-Rust Secret Service without native libdbus (rejected).** The selected `sync-secret-service` backend uses native `dbus`/`libdbus-sys` for its synchronous transport. Choosing a different backend would change the approved cross-platform credential-store design and would not satisfy the requirement to prefer `vendored`.
- **Require system libdbus development packages (rejected).** The `vendored` feature builds libdbus from the dependency sources and avoids adding CI or distribution packages for this dependency.
- **Store the key in SQLite or the device JSON (rejected).** That would create a cleartext local copy outside the OS credential store and broaden the threat model from access to the server wrap to access to this machine's disk.
- **Edit ADR 0149 to add this persistence decision (rejected).** ADR 0140 authorizes its archive fold, not a new decision added to an accepted ADR. ADR 0149 is restored byte-identical to `main`; this separate ADR records the new persistence decision.

## Consequences

- Linux builds no longer require a host `libdbus-1` development package for this keyring backend, but still require a usable D-Bus Secret Service at runtime when the user enables remembered keys.
- The native vendored libdbus requirement is explicit in `src-tauri/Cargo.toml`, `src-tauri/src/lever/vault_keyring.rs`, and this ADR; no comment describes the backend as pure Rust or native-library-free.
- A delayed keyring restore cannot undo Lock, unlock, enrolment, or re-pair cleanup because generation and restore permission are revalidated at insertion.
- ADR 0149 remains byte-identical to `main`; ADR 0151 is the sole record of the OS-keyring persistence addendum and the vendored D-Bus requirement.
- ADR number 0151 was checked against `docs/decisions/` before creation: no file with that number existed, and the pre-existing duplicate numbers 0086, 0121, and 0131 were not duplicated by this change.
