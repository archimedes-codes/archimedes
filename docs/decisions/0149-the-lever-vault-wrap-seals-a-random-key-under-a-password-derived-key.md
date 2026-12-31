---
status: accepted
date: 2026-12-17
superseded-by:
---

# The lever vault wrap seals a RANDOM vault key under a password-derived key — and it is irreversible, because the salt is never rotated and no record has ever been pushed

**Full name, for every reference:** `0149-the-lever-vault-wrap-seals-a-random-key-under-a-password-derived-key.md`.

## The decision

The wrap procedure of `PUT /v1/sync/vault` is now specified, in one sentence and in no other repository:

> A **fresh, random** 32-byte vault key `WK` is generated at enrolment by `crypto::new_vault_key()` —
> the OS CSPRNG, once per install, never re-derived. The wrap is `AES-256-GCM(key =
> `derive_vault_key(password, kdf_salt, iterations)`, nonce, AAD = `build_record_aad(user_id,
> "vault")`, plaintext = `WK`)`, framed as `nonce(12) ‖ ciphertext ‖ tag(16)` and sent base64 STANDARD
> (with padding) as `wrapped_key`.

`WK` is the key `SyncEngine` seals every record under, so it is the one secret that has to survive a
reboot, a reinstall and a forgotten window. Everything below is the shape of that one sentence and
the reasons it is not the two shapes it was almost written as.

**The key is RANDOM and NOT derived, and this is the whole decision.** `new_vault_key()` fills
`[u8; 32]` from `rand::rng()` — the same spelling `new_salt()` uses and the same source the
`provider_auth/oidc.rs` PKCE verifier comes from — and returns it as a `Result` for the one reason
`new_salt` returns one: `rand::rng()` panics when the platform entropy source is unavailable, and a
caller that proceeded with a partially-filled key would be sealing under bytes it did not get.
Nothing derives `WK`. It is 256 bits no password can be brute-forced to, because PBKDF2 is only ever
run against a blob whose **plaintext is unguessable**.

**The sealing key is the password-derived one.** `derive_vault_key(password, &inputs.salt,
inputs.iterations)` — PBKDF2-HMAC-SHA256, 32 bytes out, the round count READ OUT of the row's own
`kdf_params` and never defaulted (`docs/api-v1.md:764-770`: "read it out of here; do not hardcode
one"). The password is typed once, at enrolment, and it never leaves the command that seals: no log
line, no error string and no field of `VaultPut` carries it (`VaultError`'s four variants carry no
payload at all, so none can).

**The plaintext is `WK`, verbatim.** `crypto::seal(derived, &nonce, &aad, vault_key)` — the function
takes the nonce as an argument and generates nothing, so `fresh_nonce()` is called once per wrap and
becomes the blob's own first twelve bytes.

**The AAD is `build_record_aad(user_id, "vault")`.** This REUSES the layout lever and the browser
already implement — `0x01 ‖ uint32-be(len(user)) ‖ user ‖ uint32-be(len(record)) ‖ record`, both
prefixes in BYTES (`crypto.rs::build_record_aad`, `internal/sync/vault.go:511-519`,
`internal/web/static/sync.js:205-220`) — with the record slot carrying a FIXED MARKER instead of a
record id. One builder, `build_vault_aad(user_id)`, so the two cannot drift; a drift is not a
readable diagnostic, it is an authentication failure on every wrap this install has ever written.

**THE MARKER CANNOT ALIAS A REAL RECORD ID, and the length prefixes are why.** The marker occupies
the record slot, and the record slot is length-prefixed in the layout (`crypto.rs::build_record_aad`,
both halves), so the two halves are separated by their own counts and the split is unrecoverable by
construction: no record id can be read as the marker or the marker as a record id unless the two
strings are EQUAL. And no record id this client emits IS `vault` — every one is
`<kind> ␁ …` over the six kinds (`ids::record_id`: `session`, `message`, `native_message`, `task`,
`task_artifact`, `stage`), the shortest possible being `task ␁` at seven bytes against the marker's
five. That matters because both roles are sealed under the SAME key: if they could collide, opening
one would authenticate the other.

**The framing is `nonce(12) ‖ ciphertext ‖ tag(16)`, standard base64 WITH padding.** The 12-byte
nonce prefix is this side's job (`Aead::encrypt` returns `ciphertext ‖ tag` with no nonce in it), and
the alphabet is the one `b64_decode` decodes: `STANDARD` rejects unpadded input and URL-safe
characters, which would otherwise be a silent difference between two readers of the same row. The
blob `crypto::seal` returns is handed to `vault_put_request` **verbatim** — no re-framing, no second
encoding — and `vault_put_request` already always emits `kdf_params`, so the wrap carries
`{"iterations":<n>}` beside its salt without a new code path. `kdf_version` is left `None`, which
omits the KEY (`VaultPut::kdf_version`'s `skip_serializing_if`); serde's default would send `null`,
which lever decodes into a `*int16` ZERO and answers 400.

**⚠ `vault_unwrap` DOES NOT GENERATE A NONCE, and the spelling matters more than it looks.**
`crypto::open` takes the nonce as a separate `&[u8; NONCE_SIZE]`, so the obvious
`open(derived, fresh_nonce(), …)` compiles, runs, and fails with `Unopenable` — an error that reads
exactly like a wrong password and would send a human to change a password that was never wrong. The
steps are spelled out instead: base64-decode → length floor (`MIN_BLOB_LENGTH`, 28) → split the head
at `NONCE_SIZE` → `try_into()` → `crypto::open(derived, &nonce, &aad, &blob)` → `try_into()` a
`[u8; VAULT_KEY_SIZE]`. `VaultError` has **no** key-length arm (four variants, fixed by plan), so the
final `try_into()` failure is mapped by hand onto `SealError::UnknownSchemaVersion(u8::MAX)` — the
arm this enum already uses for "the shape is not the shape it claims" (`iterations_of`, and
`text_cell`'s missing-column refusal).

**⚠ `new_vault_key()`'s output MUST REACH THE SESSION STORE IN THE SAME COMMAND THAT SEALS IT.**
This is a requirement on the CALLER, not on this module, and it is stated here because the failure it
prevents has no symptom until a human hits it. The enrolment command that calls
`vault_wrap_request` must pass the `vault_key` it generated into the session store (Task 5's),
beside `credential.owner_hint`. `new_vault_key` is called **exactly once per install** and its
output is **never re-derived**: the sealed row is the only durable copy, no lever route returns a
wrapped key (`VaultRead`'s four fields are `kdf_params`, `kdf_version`, `kdf_salt`,
`has_vault_key`), and `vault_unwrap` needs the very password whose whole point is that the machine
did not keep it. An enrolment that seals `WK`, returns, and keeps no local copy leaves the
enrol-then-enable path deadlocked on a password prompt it cannot satisfy.

**Irreversible, and the window for choosing is open right now.** `kdf_salt` must never be rotated
(lever `docs/decisions/0007-total-sync-e2ee.md:160`, `:576` — rotating it orphans every key derived
with the old one, which under that schema is the corpus), so a wrap written under the wrong shape is
a wrap that has to be re-written by a client that can read it. No record has ever been pushed and no
device has ever written a vault row, so the procedure is free to specify now and is not free to
change later.

## Rejected alternatives

| Option | Verdict | Reason |
| --- | --- | --- |
| **Seal the password-DERIVED key** (the earlier draft's shape) | REJECTED | `wrapped_key` becomes a deterministic function of `(password, salt, iterations, user_id)`: it carries no information the reader does not already have, `vault_unwrap` never reads it, and an attacker holding the server row gains a **second** offline password oracle on top of the PBKDF2 one — strictly worse than the browser's current behaviour, which at least keeps the derived key in the tab it derived it in. Sealing RANDOM bytes removes the oracle, because PBKDF2 is then only ever run against a blob whose plaintext is unguessable. It is also the structure lever ADR 0007's recovery claim depends on (`0007:454-472`): a recovery key that survives a forgotten password has to be a secret the password does not determine. |
| **An admin / server-side re-key path** | REJECTED | lever rejected it and the reason is structural, not budgetary: *"lever has no admin path, no second credential and no operator runbook"* (`0007:132`, restated at `docs/api-v1.md:790` and `docs/research/total-sync-design.md:383`). Its honest-costs section goes further — "server-side re-wrap is GONE… the server cannot re-wrap what it cannot read, so **rotation is N online unlocked clients re-wrapping**, not a server loop." A re-key route here would be a second credential with its own lifetime and revocation story, the conflation lever's `CONTEXT.md` exists to prevent. |
| **A memory-hard KDF (Argon2 / scrypt) instead of PBKDF2** | REJECTED for this card | Not in the Rust standard library, so it is a **fifth direct dependency** against the settled four — a board decision, not an implementation detail, and lever deferred the same question for the same reason. `kdf_params` exists precisely so a v2 KDF can coexist with a v1 row, and the round count does not carry across a change of parameter set. |
| **Re-derive `WK` from the password instead of generating it** | REJECTED | It is the derived-key shape by another name, and it additionally makes `WK`'s lifetime equal to the password's: a password change would silently orphan every sealed record, and there is no delete verb on the server to clean up after. |
| **Rotate `kdf_salt` when a wrap is first written** | REJECTED | A first write has a salt already (`GET /v1/sync/vault` returns it, and `kdf_salt` is NOT NULL from the row's creation). Regenerating it here would orphan every derivation keyed on the old one, which is exactly what `0007` forbids. |

## The three limits, stated plainly

All three are true of this build, none is a defect of the shape, and all three are the kind of sentence
that gets forgotten by the next reader. The count was **two** until a re-enrolment was refused
after this ADR's first implementation; the third item arrived with that decision and the heading
was never moved, so it read "two" over a list numbered 1, 3, 2. Corrected here, no other file
cites these by number.

1. **The wrapped key is UNREADABLE BY ANY CLIENT TODAY.** `VaultRead` has four fields —
   `kdf_params`, `kdf_version`, `kdf_salt`, `has_vault_key` — and **none of them is the blob**. lever
   stores `wrapped_key` verbatim and never returns it (`handlers_sync_vault.go`'s absence contract,
   pinned by `TestVaultGetNeverReturnsTheWrappedKey`), so a device that writes a wrap has no route
   back to it from this client. A **delivery route is a follow-up card**, not part of this one:
   until it exists, `vault_unwrap` is exercised by this repo's own tests and by whatever the follow-up
   wires up, and a second device cannot restore the vault key from lever.
2. **THE SHIPPED BROWSER PAGE STILL CANNOT OPEN A WRAP.** `internal/web/static/sync.js` never reads
   `wrapped_key` — verified at lever `577e911`: `grep -c wrapped_key internal/web/static/sync.js`
   returns **0**, so the file contains the identifier *nowhere*, not even in a comment (an earlier
   draft of this paragraph claimed the matches "match only comments", which is a weaker claim that
   happens to be true of a file which has none at all).
   `unlock()` (`:279-419`) derives the record key from the password and goes straight to opening
   records. The file's own prose at `:276` says what it is — "so what this derives is the key a
   DEVICE already wrapped, from the password the" — and a human with no wrapped key has nothing to
   unlock. The browser half of this needs its own card; this ADR specifies the PROCEDURE, not the
   browser's ability to perform it.

3. **A RE-ENROLMENT IS REFUSED, NOT A PASSWORD CHANGE** — decided after this ADR's first
   implementation, and recorded here because it is a fact about the PROCEDURE rather than about the
   code that performs it. Sealing is one-way and `kdf_salt` is never rotated, so minting a fresh
   vault key over an existing wrap would orphan every record sealed under the old one: lever never
   returns `wrapped_key` (limit 1 above), and lever has no delete verb and no GC. A second enrolment
   against a row answering `has_vault_key: true` therefore returns
   `LeverEnrolError::AlreadyEnrolled` (`kind()` = `lever_already_enrolled`) BEFORE the CSPRNG or a
   PUT, and `LeverEnrolOutcome` lost its `replaced` field — it could no longer be true. A real
   password CHANGE needs the OLD password to unwrap the existing blob and re-seal the SAME key under
   the new one, and it needs limit 1's delivery route before any OTHER device could read either wrap.
   Until both exist, refusing keeps the corpus.

## Consequences

- `crypto.rs` gains three symbols: `VAULT_AAD_MARKER`, `build_vault_aad(user_id)` and
  `new_vault_key()`. One AAD builder for both roles is deliberate — the marker and the record id go
  through the same length-prefixed layout, so they cannot drift apart.
- `sync/seal.rs` gains `vault_wrap_request(user_id, password, vault_key, inputs)`,
  `vault_unwrap(user_id, salt, iterations, password, wrapped_key_b64)` and
  `vault_unwrap_inputs(read)`. **The unwrap takes the row's salt and round count as
  arguments** — the plan's sketch gave three and omitted them, and the omission is the
  defect class this repo has been burned by twice: PBKDF2 answers a key for EVERY
  `(password, salt, count)` triple, so a signature that cannot carry the row's two values
  either hardcodes the shipped count (forbidden: `docs/api-v1.md:764-770`) or derives at
  zero rounds against an empty salt (refused outright, and if it were not, every install's
  wrap would open under the same key). `vault_unwrap_inputs` is the reader that produces
  both from a `VaultRead`, so the call is one line at the site that has the row. The
  former composes the existing `vault_put_request` rather than growing a second request
  builder, so the required-keys rule (`kdf_salt` beside the wrap, `kdf_params` carrying the
  row's own count, `kdf_version` omitted) stays written down once.
- **Nothing sends the request.** `vault_wrap_request` builds a body; the `PUT` is a caller's, and
  this card adds no caller. The enrolment command is Task 4's, and the sentence above about the
  session store is the constraint it inherits.
- No dependency changes, no `Settings` field, no `VaultRead` field, no new `VaultError` variant.
- The barrel `lever::sync` re-exports all three, so a caller names `lever::sync::vault_unwrap`
  rather than the path that happens to declare it.

## Considered Options

The three substantive rejections are the table above; the ones a reader is most likely to reach for
are named here so the absence is a decision rather than an oversight.

- **One nonce per wrap rather than one per install.** Yes, per wrap, and for the GCM reason
  `seal.rs`'s header gives for records: two messages under one key and one nonce leak the
  authentication key. The nonce is cheap; the failure is not recoverable.
- **Storing `WK` locally in clear, as a fallback.** REJECTED. It would move the threat from
  "somebody holds the server row" to "somebody reads this machine's disk", which is the boundary
  E2EE moved in the first place, and lever `0007`'s answer to a forgotten password is a *recovery
  key*, not a second copy of the vault key on the same hardware.
- **Binding the marker into the USER slot as well, or adding a third slot.** REJECTED. The layout is
  a wire format two other implementations produce; adding a slot here would mean a wrap no browser
  and no Go client could ever read.

## What each test proves

`src-tauri/src/lever/sync/tests/seal.rs`, all six non-vacuous by construction — each negative case
mutates exactly ONE input of a wrap that otherwise works:

| Test | It proves |
| --- | --- |
| `the_vault_wrap_round_trips_under_the_same_password_and_user` | A wrap `vault_wrap_request` writes opens under `vault_unwrap` and yields the SAME 32 bytes back; the request body carries the row's own count and its salt; the blob is `crypto::seal`'s output verbatim, rebuilt from the blob's OWN nonce (48 bytes: 12 + 32 + 16); the ciphertext slot is `WK` and NOT the derived key; a wrap of the derived key OPENS and answers the derived key, which is why the shape has to be specified rather than left to the implementer; and `vault_unwrap_inputs` reads the same two derivation inputs out of a `VaultRead`. |
| `a_one_bit_changed_password_does_not_open_the_wrap` | One flipped bit of the password is `Err`, and the two passwords really differ — so the failure is the password and not a fixture that never matched. |
| `a_one_bit_changed_user_id_does_not_open_the_wrap` | One flipped bit of the `user_id` is `Err`: the AAD's user half is doing work, which is the claim `SyncEngine`'s field doc makes about it. |
| `a_corrupt_wrap_blob_does_not_open_and_does_not_panic` | One flipped ciphertext byte is `Err`, and so is a blob under the 28-byte floor at three lengths including the two that would slice out of range — the length refusal happens BEFORE any slicing, per `crypto::open`'s own argument. A string that is not base64 at all is refused by the decode. |
| `new_vault_key_yields_a_hundred_distinct_keys` | 100 calls give 100 distinct keys and none is all-zero: the generator reads entropy rather than returning a constant. |
| `the_vault_aad_is_the_record_aad_with_the_marker` | `build_vault_aad(user_id)` is byte-identical to `build_record_aad(user_id, "vault")`, no record id of any of the six kinds is the marker, and one builder is why the two cannot drift. |

**And the limit inside this table, because a test cannot cover it.** The oracle reason for
rejecting the derived-key shape is NOT observable from a client: `vault_unwrap` opens a wrap
of the derived key and answers the derived key, because AES-GCM authenticates the AAD and the
key and never asks what the plaintext was. The only thing that separates the two shapes is
the plaintext slot's CONTENT, which is why the round-trip test asserts it by reading the blob
rather than by trusting the round trip — and why ADR 0149 states the procedure instead of
leaving it to the implementer.

---

## Addendum: the local copy of `WK` lives in the OS keyring, not in SQLite or the device JSON

**Added with Task 1 of the Lever vault keyring plan.** This addendum records WHERE the random
32-byte `WK` is kept on this machine, because the decision above specifies the wrap procedure
but not the local persistence of `WK` itself. The answer is: **the OS credential store**, behind
a testable seam — and never the password, never a cleartext copy in SQLite or
`lever-device.json`.

### The seam

`src-tauri/src/lever/vault_keyring.rs` defines a `VaultKeyring` trait with three synchronous
operations — `save`, `load`, `delete` — and two implementations:

- **`OsVaultKeyring`** (production): backed by the `keyring` crate at `=3.6.3`, with
  `default-features = false` and exactly three backends — `sync-secret-service` + `crypto-rust`
  on Linux (pure-Rust Secret Service over D-Bus, no OpenSSL, no async runtime), `apple-native`
  on macOS (the native Keychain), `windows-native` on Windows (the native Credential Manager).
  The secret is stored as RAW BYTES via `set_secret`/`get_secret` — no base64 encoding, because
  none of the selected backends requires it.
- **Test doubles** (`MemoryVaultKeyring`, `FailingVaultKeyring`, `NoopVaultKeyring`): in-memory
  or always-failing, so no test needs a real D-Bus secret service, keychain or credential
  manager.

### Account identity is stable across token rotation

The keyring account name is SHA-256 over the **normalized** Lever base URL (trailing slashes
stripped) and the **owner hint**, base64url-encoded without padding. The token and `paired_at`
are deliberately NOT inputs: a re-pair that rotates the token must find the SAME entry, or the
vault key appears lost. Two different owners on the same host get different entries.

### Failure semantics

- `load` of an absent entry is `Ok(None)` — the ordinary first-run state, mapped from
  `keyring::Error::NoEntry`.
- A present entry whose length is NOT exactly 32 bytes is `Err(VaultKeyringError::Invalid)` —
  refused, never truncated or padded into a valid key.
- `delete` is **idempotent**: deleting an absent entry is `Ok(())`.
- No `Debug`/`Display` implementation anywhere in the module can print key bytes: keys travel
  as `&[u8; VAULT_KEY_SIZE]` and are never formatted, and error messages are built only from
  the keyring crate's error `Display`, which never includes secret material.

### What this addendum does NOT change

The wrap procedure, the AAD layout, the marker, the framing and the three limits above are all
UNCHANGED. This addendum only decides where the local copy of `WK` lives and under what account
name — it adds no new wire format and no new server route.