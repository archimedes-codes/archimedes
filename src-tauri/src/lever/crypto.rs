//! The vault crypto for lever total sync — AES-256-GCM under a PBKDF2-HMAC-SHA256
//! key, with the user id and record id bound into the AAD — reproducing
//! `lever:internal/sync/vault.go` at commit `cdc2e46` BYTE FOR BYTE.
//!
//! WHY THIS FILE IS A REPRODUCTION AND NOT AN IMPLEMENTATION. There is nothing
//! here to interoperate with on the server side. lever's total sync is
//! client-side encrypted: `internal/sync` "moves opaque bytes and never calls
//! `Seal` or `Open`", and — verified mechanically with `go list -deps` —
//! `internal/sync` is not imported by any production binary at all;
//! `buildRecordAAD` is called only from its own tests. So there is NO server-side
//! AAD for this code to drift from, and no server will ever reject a client that
//! builds it wrong. The checked-in wire vector in
//! `internal/sync/wire_vector_test.go` is the ONLY cross-check that exists
//! between lever's Go reference and a Rust one, and [`crate::lever::crypto::tests`]
//! pinning against it is therefore not hygiene — it is the whole proof.
//!
//! EVERY CONSTANT IS READ FROM LEVER'S SOURCE, and each one below names the
//! line it came from, because the alternative is a prose table somebody had to
//! transcribe:
//!
//! | fact | value | lever source (`cdc2e46`) |
//! |---|---|---|
//! | KDF | PBKDF2-HMAC-SHA256, 32 bytes out | `vault.go:317` |
//! | iterations | READ FROM `kdf_params`, never hardcoded | `vault.go:151`, `docs/api-v1.md:764-770` |
//! | cipher | AES-256-GCM, 96-bit nonce, 128-bit tag | `vault.go:531,537` |
//! | blob | `nonce(12) ‖ ciphertext ‖ tag(16)` | `vault.go:97` |
//! | nonce | CALLER-SUPPLIED, never random | `vault.go:90-93` |
//! | AAD | `0x01 ‖ uint32-be(len(user)) ‖ user ‖ uint32-be(len(record)) ‖ record` | `vault.go:511-519` |
//! | AAD lengths | BYTES, not runes | `wire_vector_test.go:293-296` |
//! | password floor | 8 RUNES, not bytes | `vault.go:205-206` |
//! | salt | 16 bytes (the generator's; the vector's is 22) | `vault.go:215` |
//! | failures | wrong key / wrong AAD / corrupt blob are ONE error | `vault.go:243-253` |
//!
//! # THE FRAMING ASYMMETRY, AND WHY THE 12-BYTE PREFIX IS THIS FILE'S JOB
//!
//! Go's `cipher.AEAD.Seal` returns `ciphertext ‖ tag` — lever's own doc says so at
//! `vault.go:375-380` ("`cipher.AEAD.Seal` returns ciphertext ‖ tag(16) — it does
//! NOT prepend the nonce") — and so does Rust's `aes_gcm` and so does WebCrypto.
//! Go's *blob* carries the nonce only because `Seal` appends it by hand. The same
//! split is why lever's test says `sync.js` "re-attaches the IV by hand"
//! (`wire_vector_test.go:180-186`). So the wire format is
//! `nonce(12) ‖ ciphertext ‖ tag(16)`, and the nonce prefix is assembled HERE on
//! the seal path and stripped HERE on the open path.
//!
//! A symmetric omission is the failure this file is most exposed to, and it is
//! nearly silent: drop the prefix on seal and every blob is 12 bytes short of the
//! vector; drop it on open and `blob[12..]` authenticates thirteen bytes of
//! nonce-and-ciphertext as if they were the payload. `open`'s length guard catches
//! only the SHORTEST cases, which is why the vector test asserts the blob's
//! LENGTH as `12 + 58 + 16` and not merely its base64.
//!
//! # WHAT IS DELIBERATELY NOT HERE
//!
//! - **No hardcoded iteration count on any read path.** `docs/api-v1.md:764-770`
//!   is explicit: "Read it out of here; do not hardcode one." A wrong count is
//!   indistinguishable from a wrong password — there is no error that says so —
//!   so the count comes from the row's `kdf_params` (Task 6). The only place
//!   `DEFAULT_ITERATIONS` is read is [`derive_with_default`], which exists for
//!   exactly one test; that test is the pin, not a default anybody derives with.
//! - **No random nonce.** [`seal`] takes it as an argument because WebCrypto's
//!   AES-GCM takes an explicit IV and never generates one (lever, `vault.go:90-93`).
//!   A nonce that is generated here describes a wire format the browser cannot
//!   produce. The two generators here are [`new_salt`] and [`new_vault_key`], and
//!   neither is a nonce — a nonce is made by `sync::seal::fresh_nonce`, per record.
//! - **No key type.** A derived key is a `Vec<u8>` and nothing more, for the reason
//!   lever states at `vault.go:107-118`: a type with a field is a thing a logger
//!   can render, and there is no logger here that may hold a password or a key.
//! - **No plaintext or key material in any error.** Every message below is a fixed
//!   sentence, the same rule as lever's `vault.go:120-133`.

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rand::Rng;
use sha2::Sha256;

/// The derived key's length: AES-256. Lever's `VaultKeySize` (`vault.go:173`).
///
/// It is also the length the cipher is handed, so a change here is a change to the
/// cipher as well as to the KDF; `sync.js` asks for `SYNC_VAULT_KEY_BITS` (256) of
/// them.
pub const VAULT_KEY_SIZE: usize = 32;

/// The GCM nonce's length in bytes — 96 bits. Lever's `nonceSize` (`vault.go:192`).
///
/// Not a free parameter: `Aes256Gcm` is defined over `U12` and there is no other
/// nonce size in the wire format.
pub const NONCE_SIZE: usize = 12;

/// The authentication tag's length in bytes — 128 bits. Lever's `tagSize`
/// (`vault.go:193`). WebCrypto spells this `tagLength: SYNC_TAG_BYTES * 8`.
pub const TAG_SIZE: usize = 16;

/// The shortest blob this module can produce: a nonce and a tag, an empty payload.
/// Lever's `minBlobLength` (`vault.go:198`).
pub const MIN_BLOB_LENGTH: usize = NONCE_SIZE + TAG_SIZE;

/// The AAD's first byte, the layout's version. Lever's `formatVersion`
/// (`vault.go:187`), `sync.js`'s `SYNC_AAD_FORMAT_VERSION`.
///
/// Bump it only with a change to the AAD layout: a ciphertext sealed under the
/// previous layout does not open under the new one, and because the AAD is
/// authenticated the result is a failure that reads like a wrong password.
const AAD_FORMAT_VERSION: u8 = 1;

/// The floor on the encryption password, in RUNES and not bytes. Lever's
/// `minPasswordRunes` (`vault.go:211`).
///
/// A floor against the shortest plausible typo, and NOT an entropy claim: PBKDF2
/// raises the cost of a search and does not supply the entropy the password was
/// missing. Counted in runes because eight non-ASCII characters are eight
/// characters, and counting bytes would make the floor longer than what the user
/// typed.
pub const MIN_PASSWORD_RUNES: usize = 8;

/// `new_salt`'s output length. Lever's `saltSize` (`vault.go:215`) — 16 bytes of
/// the OS CSPRNG, against the 8 bytes RFC 8018 recommends as a minimum.
pub const SALT_SIZE: usize = 16;

/// The shipped PBKDF2 round count: 600 000. Lever's `PBKDF2Iterations`
/// (`vault.go:173`), the number ADR 0007 recorded out of a measured candidate set
/// of 200k / 400k / 600k / 800k / 1M.
///
/// ⚠ THIS IS NOT A DEFAULT ANY READ PATH SHOULD USE. `docs/api-v1.md:764-770`
/// says the count's home is the row's `kdf_params` JSON and a client must "read it
/// out of here; do not hardcode one" — a wrapped key is only recoverable at the
/// count it was wrapped at, and a count that disagrees is an unopenable ciphertext
/// with no diagnostic. [`derive_with_default`] exists so this constant has a
/// caller and a test can pin it; the production path passes `iterations` through.
pub const DEFAULT_ITERATIONS: u32 = 600_000;

/// The five ways this module refuses work, and the reason there are four of them
/// rather than eight.
///
/// [`VaultError::Unopenable`] is ONE variant on purpose, mirroring lever's single
/// `ErrUnopenable` (`vault.go:239-246`): a wrong key, a wrong AAD and a corrupt
/// blob are deliberately NOT told apart, because "a distinct error per cause would
/// answer *is this someone else's record?* or *how many bytes of this are right?*
/// for anybody who can present a blob" (`vault_test.go:370-380`, and
/// `sync.js:227-232` says the same of its own side). Splitting this variant into
/// `WrongKey` / `WrongAad` / `Corrupt` would be a friendlier API and a worse
/// protocol.
///
/// The other four are caller-contract violations with no oracle value in
/// distinguishing them, which is why they may be separate: they are raised before
/// any ciphertext exists, so nothing an attacker presents can select between them.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum VaultError {
    /// Wrong key, wrong AAD, or a corrupt blob — deliberately ONE variant. See
    /// lever's `vault.go:243-253`: a distinct error per cause would answer "is
    /// this someone else's record?" for anybody who can present a blob.
    #[error("the record cannot be opened with this key")]
    Unopenable,

    /// The encryption password is under [`MIN_PASSWORD_RUNES`] runes. Refused
    /// BEFORE the KDF runs, so a typo fails cheaply and identically everywhere
    /// rather than at 600 000 rounds (`vault.go:308-312`).
    #[error("the encryption password is too short to derive a vault key")]
    ShortPassword,

    /// The salt is empty, so there is no derivation input and deriving anyway would
    /// give every such user the same key (`vault.go:261-263`, `316-320`).
    #[error("the salt is empty")]
    EmptySalt,

    /// A length or range rule the caller broke: the iteration count was 0, or — on
    /// the paths where the type cannot express it — a nonce that is not exactly
    /// [`NONCE_SIZE`] bytes was supplied. Refused before the library sees either,
    /// for reasons given at each site.
    ///
    /// THE NAME IS NARROWER THAN THE USE, and that is the plan's doing rather than
    /// an oversight: the plan fixes these four variants and adds none, so the
    /// zero-iteration refusal rides here as the same class of caller-contract
    /// violation. [`seal`] and [`open`] take `&[u8; NONCE_SIZE]`, so on those two
    /// paths a wrong-length nonce is unrepresentable and this variant is reachable
    /// ONLY through `iterations == 0`.
    ///
    /// Lever names this error `errBadNonceLength` too (`vault.go:266`) but never
    /// routes a zero iteration count through it — Go's `pbkdf2.Key` refuses the
    /// count and `DeriveVaultKey` wraps that library error. The Rust enum has no
    /// fifth variant to wrap into, so this is the one place the two taxonomies
    /// deliberately diverge; `derive_vault_key` records the trade at length.
    #[error("bad argument length")]
    BadNonceLength,
}

/// Derives the vault key from an encryption password, a per-user salt and an
/// iteration count: PBKDF2-HMAC-SHA256, [`VAULT_KEY_SIZE`] bytes out.
///
/// THE ITERATION COUNT IS AN ARGUMENT AND IS NEVER DEFAULTED HERE. Read it from
/// the row's `kdf_params` (`{"iterations": …}`, a JSON number) and pass it in —
/// `docs/api-v1.md:764-770`. The only caller that may pass
/// [`DEFAULT_ITERATIONS`] is [`derive_with_default`], whose job is to be pinned.
///
/// The two refusals are ordered as lever orders them (`vault.go:308-320`): the
/// password floor first, then the salt. The floor is counted in RUNES.
pub fn derive_vault_key(
    password: &str,
    salt: &[u8],
    iterations: u32,
) -> Result<Vec<u8>, VaultError> {
    if password.chars().count() < MIN_PASSWORD_RUNES {
        return Err(VaultError::ShortPassword);
    }
    if salt.is_empty() {
        return Err(VaultError::EmptySalt);
    }
    // ZERO IS REFUSED HERE RATHER THAN AT THE LIBRARY. `pbkdf2::pbkdf2_hmac` takes
    // the count as a `u32` and would run zero rounds rather than complain, which
    // returns a key derived from nothing for every row carrying `{"iterations": 0}`
    // — a key that "works" and is worth nothing. Go's `crypto/pbkdf2` refuses the
    // same input (`vault.go:318` names "an iteration count below 1") and
    // `sync.js:368` already refuses it on the browser side with `iterations <= 0`,
    // so a row carrying 0 is unreadable everywhere rather than openable exactly
    // once.
    //
    // IT IS A LENGTH-RULE VARIANT RATHER THAN A NEW ONE, and that is a deliberate
    // deviation from the shape lever itself uses, recorded here so a reader does not
    // take it for an oversight.
    //
    // Lever does NOT ride this refusal on its nonce variant: `pbkdf2.Key` returns an
    // error for a count below 1 and `DeriveVaultKey` WRAPS THAT ERROR at
    // `vault.go:320-327`, so Go's zero-iteration failure surfaces as a library
    // error and never as `errBadNonceLength` — which `vault.go:264-266` declares for
    // exactly one meaning, "a nonce of the wrong length was supplied", used only at
    // the two length guards in `Seal` (`:403`) and `Open` (`:451`). The Rust four-
    // variant enum has no fifth variant to wrap into, so `pbkdf2_hmac`'s zero-round
    // key has to be refused against something that already exists.
    //
    // WHAT IS LOST BY CHOOSING THIS, stated rather than hidden: the sentence is
    // "bad argument length", which does not describe an iteration count, and on the
    // `seal`/`open` paths this variant is unreachable (both take
    // `&[u8; NONCE_SIZE]`), so the message can only ever be reached from a caller
    // that passed `iterations: 0`. A dedicated `ZeroIterations` variant would be the
    // honest name. It was not added because the plan fixes this enum's four
    // variants, and renaming a wire-adjacent error taxonomy is a protocol decision
    // that belongs in the plan rather than in a fix round. The behaviour is what
    // matters and it is unaffected: 0 is REFUSED, never silently accepted, and 1 is
    // accepted.
    if iterations == 0 {
        return Err(VaultError::BadNonceLength);
    }
    let mut key = vec![0u8; VAULT_KEY_SIZE];
    // The PRF is SHA-256 on both sides: lever's `sha256.New` (`vault.go:317`) and
    // WebCrypto's `hash: "SHA-256"`. `pbkdf2_hmac` wraps HMAC internally, which is
    // why `hmac` arrives as a `pbkdf2` feature and not as a third dependency line.
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, iterations, &mut key);
    Ok(key)
}

/// Derives the vault key at [`DEFAULT_ITERATIONS`].
///
/// THIS IS THE PIN, NOT A CONVENIENCE. Its only caller in this crate is the test
/// that holds 600 000 to a literal, which is the sole thing keeping the shipped
/// number from drifting: the wire vector deliberately derives at 1 000 rounds
/// ("at the shipped count the whole package's test binary would spend its wall
/// clock on one derivation", `wire_vector_test.go:93-96`), so nothing else in this
/// file would notice. Do NOT use it on a read path — see the constant.
pub fn derive_with_default(password: &str, salt: &[u8]) -> Result<Vec<u8>, VaultError> {
    derive_vault_key(password, salt, DEFAULT_ITERATIONS)
}

/// A fresh random salt: [`SALT_SIZE`] bytes from the OS CSPRNG.
///
/// A salt generator, and one of the TWO generators in this file ([`new_vault_key`]
/// being the other) — a salt is the input that must never repeat across users, while
/// the record nonce is supplied by the caller and never generated here. The salt is not
/// a secret (it is stored in the clear beside the wrapped key) and it is still never
/// logged, being the input
/// a derivation is keyed on.
///
/// `rand::rng()` panics when the platform entropy source is unavailable, which is
/// Go's own `crypto/rand` behaviour and the right one: a caller that proceeded with
/// a partially-filled salt would derive a key two users collide on.
///
/// `Rng::fill` is the 0.9 spelling for "fill this byte buffer from the CSPRNG",
/// and it is what the repo already uses — `provider_auth/oidc.rs` fills a 32-byte
/// PKCE verifier and a 16-byte state the same way. The pre-0.9 spelling
/// (`fill(Standard.sequence(&mut buf))`) went away with `rand::distributions` in
/// 0.9: a byte buffer no longer needs a `Distribution` wrapper, because `fill` takes
/// the buffer itself. The salt's BYTES are unchanged by any of this — `fill` writes
/// `SALT_SIZE` random bytes — so the wire's salt encoding is untouched.
pub fn new_salt() -> Result<[u8; SALT_SIZE], VaultError> {
    let mut salt = [0u8; SALT_SIZE];
    rand::rng().fill(&mut salt);
    Ok(salt)
}

/// A fresh random vault key `WK`: [`VAULT_KEY_SIZE`] bytes from the OS CSPRNG.
///
/// ⚠ **THIS IS THE SECOND GENERATOR IN THIS FILE AND THE ONLY TWO.** The record nonce
/// is still the caller's — [`crate::lever::sync::seal::fresh_nonce`] makes it there, not
/// here — because a nonce is a per-message value WebCrypto takes as an explicit IV, while a
/// vault key is a per-install SECRET. The two are different lifetimes and only one of them
/// has to be durable.
///
/// [`VAULT_KEY_SIZE`] bytes from the OS CSPRNG.
///
/// **`WK` IS RANDOM AND NEVER DERIVED** (ADR 0149). It is generated ONCE per install,
/// sealed under a password-derived key by
/// [`crate::lever::sync::seal::vault_wrap_request`], and never re-derived: the sealed row
/// is the only durable copy, no lever route returns a wrapped key, and re-deriving it
/// from the password would make it a deterministic function of the password with no
/// content of its own — which is the shape ADR 0149 rejected.
///
/// ⚠ **AND THE CALLER MUST KEEP IT, IN THE SAME COMMAND THAT SEALS IT.** The enrolment
/// command is required to store the `vault_key` it generated into the session store
/// beside `credential.owner_hint`. An enrolment that seals `WK` and returns leaves the
/// only copy as ciphertext this client cannot read back, and the enrol-then-enable path
/// deadlocks on a password prompt it cannot satisfy.
///
/// The `Result` and the panic-on-no-entropy are [`new_salt`]'s, for the same reason: a
/// caller that proceeded with a partially-filled key would be sealing a corpus under
/// bytes it did not get.
pub fn new_vault_key() -> Result<[u8; VAULT_KEY_SIZE], VaultError> {
    let mut key = [0u8; VAULT_KEY_SIZE];
    rand::rng().fill(&mut key);
    Ok(key)
}

/// Encrypts one record's payload, returning the WHOLE blob:
/// `nonce(12) ‖ ciphertext ‖ tag(16)`.
///
/// THE 12-BYTE PREFIX IS BUILT HERE, and it is this file's own job rather than the
/// library's: `Aead::encrypt` returns `ciphertext ‖ tag` with no nonce in it. See
/// the module header's framing section — this is the byte count a symmetric
/// mistake gets wrong.
///
/// `aad` is what [`build_record_aad`] builds, so a blob sealed for one user or one
/// record does not open for another. Only immutable values go in: a mutable field
/// would make a legitimate edit a permanent decrypt failure.
pub fn seal(
    vault_key: &[u8; VAULT_KEY_SIZE],
    nonce: &[u8; NONCE_SIZE],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, VaultError> {
    // The fixed-size arguments make the length rule unrepresentable: a wrong-length
    // nonce is a `&[u8; 12]` the caller cannot build without an explicit cast, so
    // the `BadNonceLength` arm lever needs at `vault.go:402-404` cannot be reached
    // from this signature. The `Aes256Gcm::new_from_slice` error below is the same
    // class of thing and is unreachable for the same reason — the key is a
    // `&[u8; 32]` and `Aes256Gcm` wants exactly 32 bytes.
    let cipher = Aes256Gcm::new_from_slice(vault_key).map_err(|_| VaultError::BadNonceLength)?;
    let ct = cipher
        .encrypt(
            nonce.into(),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| VaultError::Unopenable)?;

    // Hand-assembled, never handed to `encrypt` as a destination buffer: lever
    // measured that Go's FIPS 140 GCM path writes into `dst` BEFORE the nonce, so a
    // destination buffer other than exactly `nonceSize` bytes returns the nonce
    // DROPPED entirely (`vault.go:382-392`). Rust's API cannot do that — `encrypt`
    // returns a fresh `Vec` — but the assembly is written out the same way so the
    // two read as the same framing.
    let mut blob = Vec::with_capacity(MIN_BLOB_LENGTH + plaintext.len());
    blob.extend_from_slice(nonce);
    blob.extend_from_slice(&ct);
    debug_assert_eq!(
        blob.len(),
        MIN_BLOB_LENGTH + plaintext.len(),
        "the blob must be nonce(12) ‖ ciphertext ‖ tag(16)"
    );
    Ok(blob)
}

/// Decrypts a blob produced by [`seal`], returning the plaintext.
///
/// `blob` IS THE WHOLE BLOB, nonce and all, and `nonce` is the caller's own
/// [`NONCE_SIZE`] bytes: the tail is authenticated under the nonce argument, so a
/// caller that reassembled a blob from a row's columns and a browser holding one
/// stored string agree. A nonce that disagrees with the blob's own head is an
/// authentication failure like every other cause below.
///
/// Every failure is [`VaultError::Unopenable`] — wrong key, wrong AAD, corrupt
/// blob, and a blob too short to hold a nonce and a tag. The plaintext is never
/// partial.
pub fn open(
    vault_key: &[u8; VAULT_KEY_SIZE],
    nonce: &[u8; NONCE_SIZE],
    aad: &[u8],
    blob: &[u8],
) -> Result<Vec<u8>, VaultError> {
    // THE LENGTH GUARD, BEFORE ANY SLICING, AND IT IS LOAD-BEARING. lever makes the
    // same argument at `vault.go:460-470`: a blob of 16 to 27 bytes is long enough
    // to reach the cipher while the framing is already a lie — `blob[12..]` of a
    // 20-byte blob is 8 bytes, which GCM would read as a negative ciphertext. Rust
    // cannot slice out of range here the way Go can, but the 28-byte floor is what
    // makes "the value is at least a nonce and a tag" a property of THIS module
    // rather than an accident of the library's tag length, and a 0-byte or 12-byte
    // blob must be a refusal and not a panic. Do not "simplify" it away.
    if blob.len() < MIN_BLOB_LENGTH {
        return Err(VaultError::Unopenable);
    }

    let cipher = Aes256Gcm::new_from_slice(vault_key).map_err(|_| VaultError::BadNonceLength)?;
    // `blob[NONCE_SIZE..]` IS ciphertext ‖ tag. The nonce goes in as its own
    // argument and the blob's head comes off here: handing the whole blob over
    // would authenticate the nonce as ciphertext and fail every call, which is what
    // a first reading of this framing gets wrong.
    cipher
        .decrypt(
            nonce.into(),
            Payload {
                msg: &blob[NONCE_SIZE..],
                aad,
            },
        )
        .map_err(|_| VaultError::Unopenable)
}

/// Builds the AAD: `0x01 ‖ uint32-be(len(userID)) ‖ userID ‖ uint32-be(len(recordID))
/// ‖ recordID` — lever's `buildRecordAAD` (`vault.go:511-519`) and `sync.js`'s
/// `buildRecordAAD` (`sync.js:205-221`), field for field.
///
/// BOTH LENGTH PREFIXES ARE MANDATORY. This binds TWO client-chosen strings, so
/// the ambiguity is live here: without the prefixes `("ab", "c")` and `("a", "bc")`
/// concatenate to the same bytes and two different records authenticate under one
/// AAD. The prefixes make the split unrecoverable, because a reader of the bytes
/// cannot tell where the user id ends without the count.
///
/// THE PREFIXES COUNT **BYTES**, NOT RUNES — `wire_vector_test.go:293-296` pins
/// this, and `sync.js:206-207` reaches the same value through `TextEncoder`, which
/// is what Go's `len()` counts too. A rune count would be a different AAD for any
/// non-ASCII id, which is an authentication failure and not a readable diagnostic.
///
/// ONLY IMMUTABLE DATA GOES IN — never `updated_at`, never a size, never a version,
/// never a device id. `userID` is immutable and `recordID` is immutable by
/// construction, being the Archimedes row's natural key.
pub fn build_record_aad(user_id: &str, record_id: &str) -> Vec<u8> {
    let user_bytes = user_id.as_bytes();
    let record_bytes = record_id.as_bytes();
    let mut aad = Vec::with_capacity(1 + 4 + user_bytes.len() + 4 + record_bytes.len());
    aad.push(AAD_FORMAT_VERSION);
    aad.extend_from_slice(&(user_bytes.len() as u32).to_be_bytes());
    aad.extend_from_slice(user_bytes);
    aad.extend_from_slice(&(record_bytes.len() as u32).to_be_bytes());
    aad.extend_from_slice(record_bytes);
    aad
}

/// The AAD's record-slot value for the VAULT's own blob: the fixed marker `vault`.
///
/// A wrap is sealed under the SAME key as every record, so it needs its own record-slot
/// value or a wrap and a record could share an AAD (ADR 0149). This constant IS that
/// value, and it is a constant rather than a literal at each call site so the two roles
/// are one string in one place.
pub const VAULT_AAD_MARKER: &str = "vault";

/// The AAD of the vault's own wrap: [`build_record_aad`] with
/// [`VAULT_AAD_MARKER`] in the record slot.
///
/// ⚠ **ONE BUILDER, SO THE TWO ROLES CANNOT DRIFT.** A wrap's AAD and a record's AAD come
/// out of the same length-prefixed layout by construction; if the marker were spelled
/// out at the seal site and the layout moved, the drift would be an authentication
/// failure on every wrap this install wrote rather than a readable diagnostic.
///
/// **THE MARKER CANNOT ALIAS A REAL RECORD ID**, on two counts. The layout separates the
/// two halves by their own length prefixes, so the split is unrecoverable and no pair of
/// different strings can produce the same bytes; and no record id this client emits IS
/// `vault` — every one is `<kind> ␁ …` over the six kinds
/// ([`crate::lever::ids::record_id`]), the shortest being `task ␁` at seven bytes against
/// the marker's five. `the_vault_aad_is_the_record_aad_with_the_marker` pins both.
pub fn build_vault_aad(user_id: &str) -> Vec<u8> {
    build_record_aad(user_id, VAULT_AAD_MARKER)
}

/// Decodes a base64 wire value: the standard alphabet with padding, which is what
/// lever's `kdf_salt` and the export's `payload` field carry (`docs/api-v1.md`:
/// "`kdf_salt` is base64 of the per-user salt").
///
/// Exposed so every decoding site agrees on ONE alphabet rather than each picking an
/// engine — `STANDARD` rejects unpadded input and URL-safe characters, both of which
/// would otherwise be a silent difference between two readers of the same row.
pub fn b64_decode(input: &str) -> Result<Vec<u8>, VaultError> {
    STANDARD.decode(input).map_err(|_| VaultError::Unopenable)
}

#[cfg(test)]
mod tests {
    use super::*;

    // =========================================================================
    // THE WIRE VECTOR. This is the load-bearing test of the whole feature.
    //
    // The three literals below are transcribed from
    // `lever:internal/sync/wire_vector_test.go` at commit `cdc2e46` — the fixed
    // inputs at `:79-101`, the pinned key at `:131` and the pinned blob at
    // `:183-184` — and they are the
    // ONLY cross-check that exists between lever's Go reference implementation and
    // a Rust one: `internal/sync` is not imported by any production binary
    // (`go list -deps`), so there is no server-side AAD to drift from and no server
    // will ever reject a client that builds it wrong. If this file's tests pass and
    // the vector does not match, the two implementations disagree and nothing else
    // in either tree would say so.
    //
    // NOTHING HERE IS A SECRET. The password, salt and ids are fixtures written in
    // the open in a test file; a real vault's password never reaches this code.
    // =========================================================================

    /// The vector's encryption password. A fixture, not a credential.
    const VECTOR_PASSWORD: &str = "correct-horse-battery-staple";

    /// The vector's per-user salt — 22 BYTES, and deliberately not [`SALT_SIZE`]:
    /// a derivation is only reproducible if its salt is, and a vector whose salt
    /// was generated would pin nothing about the salt's contribution.
    const VECTOR_SALT: &[u8] = b"lever-wire-vector-salt";

    /// The two immutable strings the AAD binds: a federated subject and an
    /// Archimedes natural key. Both ASCII, which is what makes this vector's byte
    /// lengths and rune counts agree and the non-ASCII case checkable separately.
    const VECTOR_USER_ID: &str = "user-0123456789abcdef";
    const VECTOR_RECORD_ID: &str = "note-7f3a9c1e";

    /// The sealed payload: opaque JSON like a real record's. The only thing it has
    /// to be is fixed. 58 bytes.
    const VECTOR_PLAINTEXT: &[u8] =
        b"{\"kind\":\"note\",\"title\":\"wire vector\",\"body\":\"fixed bytes\"}";

    /// The round count the vector derives at, and NOT [`DEFAULT_ITERATIONS`]: at
    /// the shipped count the whole test binary would spend its wall clock on one
    /// derivation (`wire_vector_test.go:93-96`). The count IS an input to the wire
    /// format — `kdf_params` carries it per row — so a vector at a fixed count
    /// pins the SHAPE of the derivation without smuggling the shipped number in as
    /// an assumption. `pinned_derive_with_default_is_at_the_shipped_count` owns
    /// that number.
    const VECTOR_ITERATIONS: u32 = 1_000;

    /// The 12-byte GCM nonce, fixed and NOT generated: `seal` takes the nonce as an
    /// argument precisely so a device and a browser re-derive the same blob from
    /// the same inputs. A random nonce would make the blob literal uncheckable.
    const VECTOR_NONCE: [u8; NONCE_SIZE] = [
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb,
    ];

    /// The vector's derived key, in hex — 32 bytes, `VaultKeySize`.
    const VECTOR_KEY_HEX: &str = "82264ef4fa4bc6fdb698100663d7cde2c6fa6061ca1428909ad063ac05abd110";

    /// The vector's sealed blob, in base64 — the encoding the wire carries, since
    /// JSON cannot carry bytes. 86 bytes decoded: nonce(12) ‖ ciphertext(58) ‖
    /// tag(16).
    const VECTOR_BLOB_B64: &str = "ABEiM0RVZneImaq7YebL7HyqEw45pvOoHMq030t8j66yPDV1hlwVS3FZ1l7VVMN84gQDExvSoTJqzZBxgFx+IwZ3H8X+II2CW/uS2zoYcW68TYhnJrk=";

    /// Hex-encodes bytes for a readable comparison failure. A test-only helper:
    /// `hex` is not a dependency of this crate and adding one to compare three
    /// literals would be the wrong trade.
    fn hex_of(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The vector's key, derived. Every test below starts here so that a failure
    /// in the KDF is reported once rather than in six places.
    fn vector_key() -> [u8; VAULT_KEY_SIZE] {
        let key = derive_vault_key(VECTOR_PASSWORD, VECTOR_SALT, VECTOR_ITERATIONS).expect(
            "the vector's inputs are valid: a 28-rune password, a 22-byte salt, 1 000 rounds",
        );
        key.try_into()
            .expect("a derived key is VAULT_KEY_SIZE bytes")
    }

    /// THE HEADLINE ASSERTION. `seal` against the vector's inputs reproduces
    /// `wireVectorBlobB64` BYTE FOR BYTE, the derived key reproduces
    /// `wireVectorKeyHex`, and `build_record_aad` reproduces the layout-built
    /// value. Three literals, one test, because they are one framing: a change to
    /// the PBKDF2 parameters, the key length, the AAD layout, the nonce/tag split,
    /// the tag length or the blob framing changes one of them.
    #[test]
    fn the_checked_in_wire_vector_is_reproduced_byte_for_byte() {
        // (1) The key. The browser derives it with `crypto.subtle.deriveBits` and
        // compares, so a change here is a vault that reports "wrong password" for
        // every record.
        let key = vector_key();
        assert_eq!(
            hex_of(&key),
            VECTOR_KEY_HEX,
            "the derived key is a WIRE VALUE: a mismatch means the KDF's parameters \
             (PBKDF2-HMAC-SHA256, SHA-256 as the PRF, {VAULT_KEY_SIZE} bytes out, the \
             password's UTF-8 bytes, the salt's raw bytes, {VECTOR_ITERATIONS} rounds) \
             have drifted from lever's"
        );
        assert_eq!(
            key.len(),
            VAULT_KEY_SIZE,
            "the derived key's length IS the cipher's key size"
        );

        // (2) The AAD, against a value built from the LAYOUT and not transcribed.
        // lever splits its own literal across two string
        // (`wire_vector_test.go:155-156`) and its grounding report flagged the
        // concatenation as unverified; the layout comment at `:131-137` is the
        // authority, so the expectation here is assembled field by field.
        let aad = build_record_aad(VECTOR_USER_ID, VECTOR_RECORD_ID);
        let mut expected_aad: Vec<u8> = Vec::with_capacity(43);
        expected_aad.push(0x01); // formatVersion
        expected_aad.extend_from_slice(&21u32.to_be_bytes()); // len("user-0123456789abcdef")
        expected_aad.extend_from_slice(VECTOR_USER_ID.as_bytes());
        expected_aad.extend_from_slice(&13u32.to_be_bytes()); // len("note-7f3a9c1e")
        expected_aad.extend_from_slice(VECTOR_RECORD_ID.as_bytes());
        assert_eq!(
            aad, expected_aad,
            "the AAD is AUTHENTICATED: two sides that build it differently do not get \
             two answers, they get an authentication failure"
        );
        assert_eq!(
            aad.len(),
            43,
            "the vector's AAD is 43 bytes: one version byte, two uint32-be prefixes, \
             and the two ids at 21 and 13 bytes"
        );

        // (3) The blob.
        let blob = seal(&key, &VECTOR_NONCE, &aad, VECTOR_PLAINTEXT)
            .expect("sealing the vector's inputs must succeed");
        let decoded = b64_decode(VECTOR_BLOB_B64).expect("the pinned blob is base64");
        assert_eq!(
            blob,
            decoded,
            "the sealed blob's framing is nonce(12) ‖ ciphertext ‖ tag(16) and the \
             browser re-assembles it by hand, so this literal IS the framing:\n\
             \x20  got  {}\n\
             \x20  want {}",
            STANDARD.encode(&blob),
            VECTOR_BLOB_B64
        );
    }

    /// THE NONCE PREFIX IS ATTACHED BY THIS CODE, PROVEN BY A COUNT. The blob is
    /// `12 + 58 + 16 = 86` bytes, asserted as ARITHMETIC and not as a literal,
    /// because a missing nonce prefix is the failure mode this module is most
    /// exposed to and `open`'s length guard catches it only sometimes.
    #[test]
    fn the_blob_is_nonce_then_ciphertext_then_tag_and_is_86_bytes() {
        let key = vector_key();
        let aad = build_record_aad(VECTOR_USER_ID, VECTOR_RECORD_ID);
        let blob = seal(&key, &VECTOR_NONCE, &aad, VECTOR_PLAINTEXT).expect("seal failed");

        // 86, spelled as the three pieces so a reader sees where each byte is.
        assert_eq!(
            blob.len(),
            NONCE_SIZE + VECTOR_PLAINTEXT.len() + TAG_SIZE,
            "nonce(12) + plaintext(58) + tag(16)"
        );
        assert_eq!(blob.len(), 86, "the vector's blob is 86 bytes");
        assert_eq!(
            VECTOR_PLAINTEXT.len(),
            58,
            "the fixture plaintext is 58 bytes"
        );
        assert_eq!(MIN_BLOB_LENGTH + VECTOR_PLAINTEXT.len(), 86);

        // And the pieces are where the framing says, read back out of the BLOB and
        // not out of the code that made it: the first 12 bytes are the caller's
        // nonce, the middle is the plaintext's own length (GCM's ciphertext is the
        // plaintext's length), and the tail is 16 bytes.
        assert_eq!(
            &blob[..NONCE_SIZE],
            &VECTOR_NONCE[..],
            "the nonce is a PREFIX of the blob, not a separate column"
        );
        assert_eq!(
            blob.len() - NONCE_SIZE - TAG_SIZE,
            VECTOR_PLAINTEXT.len(),
            "GCM's ciphertext is the plaintext's own length"
        );

        // The round trip under the same three inputs: a vector whose bytes the code
        // produces but cannot read back would not be a vector.
        assert_eq!(
            open(&key, &VECTOR_NONCE, &aad, &blob).expect("open on its own blob"),
            VECTOR_PLAINTEXT
        );
    }

    /// The pinned blob's own bytes agree with the framing, read WITHOUT sealing
    /// anything: the literal decodes to 86 bytes, its head is the fixture nonce and
    /// its middle is 58 bytes. This is the half of the check that does not depend
    /// on this module's `seal` at all, so a bug in `seal` cannot make it pass.
    #[test]
    fn the_pinned_blob_literal_decodes_to_the_documented_framing() {
        let blob = b64_decode(VECTOR_BLOB_B64).expect("the pinned blob is base64");
        assert_eq!(blob.len(), 86);
        assert_eq!(&blob[..NONCE_SIZE], &VECTOR_NONCE[..]);
        assert_eq!(blob.len() - NONCE_SIZE - TAG_SIZE, VECTOR_PLAINTEXT.len());

        // And opening the LITERAL, under the vector's own key, nonce and AAD, gives
        // the fixture plaintext. Without this the assertions above could pass
        // against bytes this module could never read.
        let key = vector_key();
        let aad = build_record_aad(VECTOR_USER_ID, VECTOR_RECORD_ID);
        assert_eq!(
            open(&key, &VECTOR_NONCE, &aad, &blob).expect("the literal must open"),
            VECTOR_PLAINTEXT
        );
    }

    /// The vector is reproducible rather than merely remembered: deriving and
    /// sealing twice from the same fixed inputs gives the same bytes, and the blob
    /// opens under a key derived AGAIN. A vector only the first run could
    /// reproduce is a snapshot of one process's memory, and the browser's whole
    /// job is to arrive at the same bytes from inputs it has never seen.
    #[test]
    fn the_vector_is_deterministic_and_not_a_snapshot() {
        let aad = build_record_aad(VECTOR_USER_ID, VECTOR_RECORD_ID);
        let first = vector_key();
        let second = vector_key();
        assert_eq!(
            first, second,
            "the KDF is not a pure function of its inputs"
        );

        let first_blob = seal(&first, &VECTOR_NONCE, &aad, VECTOR_PLAINTEXT).expect("seal");
        let second_blob = seal(&second, &VECTOR_NONCE, &aad, VECTOR_PLAINTEXT).expect("seal");
        assert_eq!(
            first_blob, second_blob,
            "GCM under one key, nonce and AAD is deterministic; a difference means a \
             nonce or a key is being generated rather than supplied"
        );
        assert_eq!(
            open(&vector_key(), &VECTOR_NONCE, &aad, &first_blob).expect("open"),
            VECTOR_PLAINTEXT
        );
    }

    // =========================================================================
    // THE SHIPPED ROUND COUNT. Pinned separately and on purpose: the vector is at
    // 1 000 by design, so nothing else in this file would notice if 600 000 moved.
    // =========================================================================

    /// `derive_with_default` runs 600 000 rounds and no other number.
    ///
    /// The assertion is a PAIR, and both halves matter: that the shipped path is
    /// AT the ADR's count, and that a wrong count gives a DIFFERENT KEY. The second
    /// half is the one a constant-only assertion cannot see — `derive_with_default`
    /// could read another literal, or grow a default of its own, and a test that
    /// only compared it to itself would stay green while no client-derived key ever
    /// matched. One derivation at the real count costs tens of milliseconds, which
    /// is the cheapest insurance in the file.
    #[test]
    fn pinned_derive_with_default_is_at_the_shipped_count() {
        const ADR_RECORDED_ITERATIONS: u32 = 600_000;

        assert_eq!(
            DEFAULT_ITERATIONS, ADR_RECORDED_ITERATIONS,
            "the constant and lever's ADR 0007 have drifted apart"
        );

        let shipped = derive_with_default(VECTOR_PASSWORD, VECTOR_SALT)
            .expect("the fixture password and salt are valid");
        let at_adr_count = derive_vault_key(VECTOR_PASSWORD, VECTOR_SALT, ADR_RECORDED_ITERATIONS)
            .expect("deriving at the ADR's count");
        assert_eq!(
            shipped, at_adr_count,
            "derive_with_default did not derive at the count the ADR records: the \
             shipped path is not at DEFAULT_ITERATIONS"
        );

        // The count is doing work, so the pin above is not vacuous: one round off
        // the shipped count is a different key, which is exactly why a client that
        // guesses wrong gets an unopenable ciphertext and no diagnostic.
        let one_off = derive_vault_key(VECTOR_PASSWORD, VECTOR_SALT, ADR_RECORDED_ITERATIONS - 1)
            .expect("599 999 rounds is a valid count");
        assert_ne!(
            shipped, one_off,
            "600 000 and 599 999 rounds gave the same key, so this pin proves nothing"
        );

        // The shipped key is NOT the vector's key: the vector derives at 1 000 and
        // the two must not be confused. This is the assertion that stops somebody
        // "fixing" the vector to the shipped count.
        assert_ne!(
            shipped,
            vector_key(),
            "the vector's 1 000-round key and the shipped 600 000-round key must \
             differ; if they agree the vector's count has been overwritten"
        );
    }

    // =========================================================================
    // THE FAILURE TAXONOMY. Wrong key, wrong AAD and a corrupt blob are ONE error.
    // =========================================================================

    /// A wrong key, a wrong AAD and a corrupt blob are the SAME variant, and the
    /// three are asserted together because the claim is about their EQUALITY and
    /// not about each on its own. Splitting `Unopenable` into three variants would
    /// be a friendlier API and a worse protocol: a caller that could tell "wrong
    /// key" from "wrong AAD" from "corrupt" has built an oracle answering, for
    /// anybody who can present a blob, whether it is theirs and how much of it is
    /// right (lever, `vault.go:243-253`; `sync.js:227-232`).
    #[test]
    fn wrong_key_wrong_aad_and_corrupt_blob_are_one_error() {
        let key = vector_key();
        let aad = build_record_aad(VECTOR_USER_ID, VECTOR_RECORD_ID);
        let blob = seal(&key, &VECTOR_NONCE, &aad, VECTOR_PLAINTEXT).expect("seal");

        // A one-bit-changed AAD: flip the LAST byte, the record id's tail. The AAD
        // is authenticated, so this is the failure a framing disagreement produces
        // on whichever side changed.
        let mut wrong_aad = aad.clone();
        let last = wrong_aad.len() - 1;
        wrong_aad[last] ^= 0x01;
        assert_ne!(wrong_aad, aad, "the flipped AAD must differ");
        assert_eq!(
            open(&key, &VECTOR_NONCE, &wrong_aad, &blob),
            Err(VaultError::Unopenable),
            "a one-bit-changed AAD must be Unopenable"
        );

        // A one-bit-changed key.
        let mut wrong_key = key;
        wrong_key[0] ^= 0x01;
        assert_ne!(wrong_key, key, "the flipped key must differ");
        assert_eq!(
            open(&wrong_key, &VECTOR_NONCE, &aad, &blob),
            Err(VaultError::Unopenable),
            "a one-bit-changed key must be Unopenable"
        );

        // A one-bit-changed ciphertext byte, mid-blob. The index is hoisted into a
        // local because `blob[i] ^= 0x01` borrows `blob` immutably to read it while
        // it is mutably borrowed to write it — one expression cannot do both, so
        // the length is read first and the flip second. Mid-blob, not mid-header:
        // the nonce prefix is already known-good, so the flipped byte lands in the
        // ciphertext the tag covers.
        let mut flipped = blob.clone();
        let mid = flipped.len() / 2;
        flipped[mid] ^= 0x01;
        assert_ne!(flipped, blob, "the flipped blob must differ");
        assert_eq!(
            open(&key, &VECTOR_NONCE, &aad, &flipped),
            Err(VaultError::Unopenable),
            "a flipped ciphertext byte must be Unopenable"
        );

        // A corrupt blob: every truncation lever's table lists, including the two
        // that would slice out of range without `open`'s length guard.
        for (name, corrupt) in [
            ("the tail truncated", &blob[..blob.len() - 5]),
            ("everything but the tag", &blob[..blob.len() - TAG_SIZE]),
            ("only the nonce", &blob[..NONCE_SIZE]),
            ("a 1-byte blob", &blob[..1]),
            ("a 0-byte blob", &[][..]),
        ] {
            assert_eq!(
                open(&key, &VECTOR_NONCE, &aad, corrupt),
                Err(VaultError::Unopenable),
                "a {name} blob must be Unopenable, not a panic and not a partial plaintext"
            );
        }

        // The taxonomy claim, stated as an equality rather than three passing
        // assertions: all three causes return the SAME value.
        let wrong_key_result = open(&wrong_key, &VECTOR_NONCE, &aad, &blob);
        let wrong_aad_result = open(&key, &VECTOR_NONCE, &wrong_aad, &blob);
        let corrupt_result = open(&key, &VECTOR_NONCE, &aad, &flipped);
        assert_eq!(
            (wrong_key_result, wrong_aad_result, corrupt_result),
            (
                Err(VaultError::Unopenable),
                Err(VaultError::Unopenable),
                Err(VaultError::Unopenable)
            ),
            "the three positive causes are ONE error and must stay one"
        );
    }

    /// The 27-byte blob is `Unopenable` rather than a panic: one byte under the
    /// 28-byte floor, so `blob[12..]` would be 15 bytes — long enough to reach the
    /// cipher, with the framing already a lie.
    #[test]
    fn a_27_byte_blob_is_unopenable_and_not_a_panic() {
        let key = vector_key();
        let aad = build_record_aad(VECTOR_USER_ID, VECTOR_RECORD_ID);
        let blob = seal(&key, &VECTOR_NONCE, &aad, VECTOR_PLAINTEXT).expect("seal");
        assert_eq!(blob.len(), 86);

        let short = &blob[..27];
        assert_eq!(short.len(), 27);
        assert!(
            short.len() < MIN_BLOB_LENGTH,
            "27 must sit under the floor for this to be the row it claims to be"
        );
        assert_eq!(
            open(&key, &VECTOR_NONCE, &aad, short),
            Err(VaultError::Unopenable)
        );
    }

    /// A wrong-length nonce is refused on both paths.
    ///
    /// With `&[u8; 12]` parameters the length rule is unrepresentable at the type
    /// level — which is the STRONGER form of lever's guard (`vault.go:402-404`,
    /// `450-452`), since Go has to check at runtime because GCM PANICS on a
    /// wrong-length nonce and a panic on attacker-influenced bytes is a remote
    /// crash. This test therefore proves the type carries the rule rather than
    /// exercising a branch: the only way to present an 11- or 13-byte nonce is to
    /// widen it, and the signature will not take it.
    #[test]
    fn a_wrong_length_nonce_cannot_reach_the_cipher() {
        // 11 and 13 bytes, the two lengths the task names, are the wrong length and
        // would be refused.
        let eleven = [0u8; 11];
        let thirteen = [0u8; 13];
        assert_ne!(eleven.len(), NONCE_SIZE);
        assert_ne!(thirteen.len(), NONCE_SIZE);

        // THE REFUSAL IS AT COMPILE TIME AND CANNOT BE OBSERVED AT RUNTIME, so it is
        // recorded here rather than faked with a cast that would defeat it. What can
        // be observed is the other half: a 12-byte nonce built the same way IS
        // accepted, so the two lengths above are refused by LENGTH and not by
        // something incidental about how a nonce is spelled.
        let nonce: [u8; NONCE_SIZE] = [7u8; NONCE_SIZE];
        let key = [3u8; VAULT_KEY_SIZE];
        let aad = build_record_aad("u", "r");
        let blob = seal(&key, &nonce, &aad, b"payload").expect("a 12-byte nonce is accepted");
        assert_eq!(
            open(&key, &nonce, &aad, &blob).expect("and round-trips"),
            b"payload".to_vec()
        );

        // A blob whose own head disagrees with the nonce argument is an
        // authentication failure, not a length failure: the two are the same 12
        // bytes or the open fails.
        let other = [8u8; NONCE_SIZE];
        assert_eq!(open(&key, &other, &aad, &blob), Err(VaultError::Unopenable));

        // `BadNonceLength` is reachable from this module, and the one way in is the
        // zero iteration count — see the variant's doc for why the nonce arm is
        // unreachable from these signatures.
        assert_eq!(
            derive_vault_key(VECTOR_PASSWORD, VECTOR_SALT, 0),
            Err(VaultError::BadNonceLength)
        );
    }

    // =========================================================================
    // THE DERIVATION'S OWN FLOORS.
    // =========================================================================

    /// The password floor is 8 RUNES, and the boundary is asserted on both sides.
    #[test]
    fn the_password_floor_is_eight_runes_and_the_boundary_is_exact() {
        // Seven runes is refused.
        let short = "x".repeat(MIN_PASSWORD_RUNES - 1);
        assert_eq!(short.chars().count(), 7);
        assert_eq!(
            derive_vault_key(&short, VECTOR_SALT, VECTOR_ITERATIONS),
            Err(VaultError::ShortPassword)
        );

        // An empty password is the same refusal, not a different one: there is no
        // derivation to run and no reason to tell the caller which short arm fired.
        assert_eq!(
            derive_vault_key("", VECTOR_SALT, VECTOR_ITERATIONS),
            Err(VaultError::ShortPassword)
        );

        // Eight is NOT refused. A floor that also refused its own boundary would be
        // unusable.
        let exactly = "x".repeat(MIN_PASSWORD_RUNES);
        assert!(derive_vault_key(&exactly, VECTOR_SALT, VECTOR_ITERATIONS).is_ok());

        // RUNES, NOT BYTES: eight two-byte characters are eight characters. A byte
        // count would refuse them for the wrong reason, and would accept a nine-byte
        // ASCII password for the wrong reason too.
        let wide = "é".repeat(MIN_PASSWORD_RUNES);
        assert_eq!(wide.chars().count(), MIN_PASSWORD_RUNES);
        assert!(
            wide.len() > MIN_PASSWORD_RUNES,
            "the fixture must be multi-byte"
        );
        assert!(derive_vault_key(&wide, VECTOR_SALT, VECTOR_ITERATIONS).is_ok());

        // A byte-counting floor would also let this through, which is the wrong
        // direction: 15 bytes of ASCII is not 15 characters.
        let ascii_under_floor = "1234567";
        assert_eq!(ascii_under_floor.len(), 7);
        assert_eq!(
            derive_vault_key(ascii_under_floor, VECTOR_SALT, VECTOR_ITERATIONS),
            Err(VaultError::ShortPassword)
        );
    }

    /// An empty salt is `EmptySalt` and NOT `ShortPassword`: the password is not
    /// what is wrong, and a caller that branched on the variant would tell the user
    /// to pick a longer password when the row is the thing to fix.
    #[test]
    fn an_empty_salt_is_its_own_refusal() {
        assert_eq!(
            derive_vault_key(VECTOR_PASSWORD, &[], VECTOR_ITERATIONS),
            Err(VaultError::EmptySalt)
        );
        // And the password floor still fires first, in lever's order
        // (`vault.go:308-320`): password, then salt.
        assert_eq!(
            derive_vault_key("short", &[], VECTOR_ITERATIONS),
            Err(VaultError::ShortPassword)
        );
    }

    /// A zero iteration count is refused rather than run. See
    /// [`VaultError::BadNonceLength`] for why this rides on the length-rule variant:
    /// `pbkdf2_hmac` would run zero rounds and return a key derived from nothing,
    /// and lever's own KDF refuses the same input.
    #[test]
    fn a_zero_iteration_count_is_refused() {
        assert_eq!(
            derive_vault_key(VECTOR_PASSWORD, VECTOR_SALT, 0),
            Err(VaultError::BadNonceLength)
        );
        // One round IS accepted, because the boundary is 0 and not 1.
        assert!(derive_vault_key(VECTOR_PASSWORD, VECTOR_SALT, 1).is_ok());
    }

    /// Two salts give two keys, and the same salt with the same password gives the
    /// same key. The salt is doing work: without it one user's password would hand
    /// every other user with that password the same vault key.
    #[test]
    fn the_salt_is_an_input_and_the_derivation_is_a_function_of_its_inputs() {
        let a = derive_vault_key(VECTOR_PASSWORD, b"salt-one-salt-one", VECTOR_ITERATIONS)
            .expect("a 19-byte salt is not empty");
        let b = derive_vault_key(VECTOR_PASSWORD, b"salt-two-salt-two", VECTOR_ITERATIONS)
            .expect("a 19-byte salt is not empty");
        assert_ne!(
            a, b,
            "two salts gave the same key: the salt is not an input"
        );

        let again = derive_vault_key(VECTOR_PASSWORD, b"salt-one-salt-one", VECTOR_ITERATIONS)
            .expect("a 19-byte salt is not empty");
        assert_eq!(a, again, "the same inputs must give the same key");
    }

    /// `new_salt` returns 16 bytes and does not repeat. The only generator in this
    /// file — the record nonce is the caller's, never generated.
    #[test]
    fn new_salt_is_sixteen_bytes_and_not_repeated() {
        let first = new_salt().expect("the OS entropy source is available");
        let second = new_salt().expect("the OS entropy source is available");
        assert_eq!(first.len(), SALT_SIZE);
        assert_eq!(SALT_SIZE, 16, "lever's saltSize");
        assert_ne!(
            first, second,
            "two salts in a row were identical, which would mean the generator is not \
             reading entropy"
        );
        // Not all-zero, which a failed fill would look like.
        assert!(first.iter().any(|&b| b != 0));
    }

    // =========================================================================
    // THE AAD'S LAYOUT.
    // =========================================================================

    /// THE LENGTH PREFIXES COUNT **BYTES**, NOT RUNES. `wire_vector_test.go:293-296`
    /// pins this ("the count of UTF-8 bytes and not of runes") and `sync.js:206-207`
    /// reaches the same value through `TextEncoder`, which is what Go's `len()`
    /// counts. A rune count would be a DIFFERENT AAD for any non-ASCII id — and
    /// since the AAD is authenticated, that is not a readable diagnostic, it is an
    /// authentication failure on every record the user owns.
    ///
    /// The fixture is a user id whose ONE two-byte rune makes its byte length one
    /// larger than its `chars().count()` — the prefix must carry the larger number.
    /// A fixture with four multi-byte runes would carry a prefix four larger, which
    /// proves the same thing less directly.
    #[test]
    fn the_aad_length_prefixes_count_bytes_not_runes() {
        // "üser-0123456789abcdef": 21 characters, 22 UTF-8 bytes, because `ü` is
        // two bytes.
        let user_id = "üser-0123456789abcdef";
        assert_eq!(user_id.chars().count(), 21, "the fixture is 21 CHARACTERS");
        assert_eq!(user_id.len(), 22, "and 22 BYTES");

        let aad = build_record_aad(user_id, VECTOR_RECORD_ID);

        // The prefix is the BYTE length: 22, which is the character count plus one
        // because `ü` is two bytes. That difference is the whole claim — a
        // rune-counting implementation writes 21 here.
        let prefix = u32::from_be_bytes([aad[1], aad[2], aad[3], aad[4]]);
        assert_eq!(
            prefix as usize,
            user_id.len(),
            "the prefix must be the byte length, {} and not the character count {}",
            user_id.len(),
            user_id.chars().count()
        );
        assert_eq!(
            prefix as usize,
            user_id.chars().count() + 1,
            "one extra byte, because the fixture has exactly one two-byte rune"
        );
        assert_ne!(
            prefix as usize,
            user_id.chars().count(),
            "the prefix equals the CHARACTER count, so this code counts runes"
        );

        // And the total length is the byte arithmetic, not the character arithmetic:
        // 1 + 4 + 22 + 4 + 13 = 44, where a rune count would give 43.
        assert_eq!(
            aad.len(),
            1 + 4 + user_id.len() + 4 + VECTOR_RECORD_ID.len()
        );
        assert_eq!(aad.len(), 44);
        assert_ne!(
            aad.len(),
            1 + 4 + user_id.chars().count() + 4 + VECTOR_RECORD_ID.chars().count(),
            "the length must not be reachable by counting characters"
        );

        // The id's own bytes are in the AAD verbatim after the prefix, so the
        // multi-byte rune survived the encoding unchanged.
        assert_eq!(&aad[5..5 + user_id.len()], user_id.as_bytes());
    }

    /// The length prefixes stop the split collision: `("ab", "c")` and `("a", "bc")`
    /// must NOT produce the same AAD. Without the prefixes they concatenate to the
    /// same bytes and two different records authenticate under one AAD — which is
    /// why this binds two client-chosen strings and not one.
    #[test]
    fn the_length_prefixes_stop_the_split_collision() {
        let first = build_record_aad("ab", "c");
        let second = build_record_aad("a", "bc");
        assert_ne!(first, second, "the two ids must not share an AAD");
        assert_eq!(
            first,
            vec![0x01, 0, 0, 0, 2, b'a', b'b', 0, 0, 0, 1, b'c'],
            "the bytes are version ‖ 2 ‖ \"ab\" ‖ 1 ‖ \"c\" exactly"
        );

        // And a blob sealed under one does not open under the other.
        let key = vector_key();
        let blob = seal(&key, &VECTOR_NONCE, &first, VECTOR_PLAINTEXT).expect("seal");
        assert_eq!(
            open(&key, &VECTOR_NONCE, &second, &blob),
            Err(VaultError::Unopenable),
            "a blob sealed under one split must not open under the other"
        );
    }

    /// The AAD's first byte is the layout version, and the record id's prefix is the
    /// record id's byte length. Checked on the vector's own fixture so the two
    /// prefixes are not confused with each other.
    #[test]
    fn the_aad_carries_the_version_byte_and_both_prefixes() {
        let aad = build_record_aad(VECTOR_USER_ID, VECTOR_RECORD_ID);
        assert_eq!(aad[0], 0x01, "formatVersion is 1");
        assert_eq!(u32::from_be_bytes([aad[1], aad[2], aad[3], aad[4]]), 21);
        assert_eq!(&aad[5..26], VECTOR_USER_ID.as_bytes());
        assert_eq!(u32::from_be_bytes([aad[26], aad[27], aad[28], aad[29]]), 13);
        assert_eq!(&aad[30..], VECTOR_RECORD_ID.as_bytes());

        // A different record id is a different AAD, so a blob sealed for one record
        // does not open for another.
        let key = vector_key();
        let blob = seal(&key, &VECTOR_NONCE, &aad, VECTOR_PLAINTEXT).expect("seal");
        let other = build_record_aad(VECTOR_USER_ID, "note-00000000");
        assert_eq!(
            open(&key, &VECTOR_NONCE, &other, &blob),
            Err(VaultError::Unopenable)
        );
    }

    /// A nonce is the caller's and not generated: the same inputs give the same blob
    /// and a different nonce gives a different one. This is the property that makes
    /// the wire vector checkable at all, and it is the reason `seal` takes a nonce
    /// rather than making one.
    #[test]
    fn the_nonce_is_supplied_and_a_different_nonce_gives_a_different_blob() {
        let key = vector_key();
        let aad = build_record_aad(VECTOR_USER_ID, VECTOR_RECORD_ID);

        let here = seal(&key, &VECTOR_NONCE, &aad, VECTOR_PLAINTEXT).expect("seal");
        let again = seal(&key, &VECTOR_NONCE, &aad, VECTOR_PLAINTEXT).expect("seal");
        assert_eq!(here, again, "the same inputs must give the same blob");

        let mut other_nonce = VECTOR_NONCE;
        other_nonce[0] ^= 0x01;
        let elsewhere = seal(&key, &other_nonce, &aad, VECTOR_PLAINTEXT).expect("seal");
        assert_ne!(
            here, elsewhere,
            "a different nonce must give a different blob"
        );
        assert_eq!(
            elsewhere.len(),
            here.len(),
            "the framing's LENGTH does not depend on the nonce's value"
        );
        // The blob carries its OWN nonce at its head, so the two blobs differ in
        // their first twelve bytes and nowhere else the framing is concerned.
        assert_eq!(&elsewhere[..NONCE_SIZE], &other_nonce[..]);
        assert_eq!(&here[..NONCE_SIZE], &VECTOR_NONCE[..]);
        assert_eq!(
            open(&key, &other_nonce, &aad, &elsewhere).expect("open"),
            VECTOR_PLAINTEXT
        );
    }

    /// An empty payload round-trips, and the blob is then exactly the 28-byte floor:
    /// a nonce and a tag with nothing between them.
    #[test]
    fn an_empty_payload_round_trips_at_the_length_floor() {
        let key = vector_key();
        let aad = build_record_aad(VECTOR_USER_ID, VECTOR_RECORD_ID);
        let blob = seal(&key, &VECTOR_NONCE, &aad, b"").expect("seal");
        assert_eq!(blob.len(), MIN_BLOB_LENGTH);
        assert_eq!(MIN_BLOB_LENGTH, 28);
        assert_eq!(
            open(&key, &VECTOR_NONCE, &aad, &blob).expect("open"),
            Vec::<u8>::new()
        );
    }

    /// The error type is `PartialEq` — which is what lets the taxonomy be asserted
    /// BY EQUALITY rather than by three separate `is` checks — and every variant's
    /// sentence is a fixed string.
    ///
    /// WHAT IS AND IS NOT CLAIMED. These four variants carry no payload, so no
    /// password, key or blob byte can reach their text by construction; the
    /// assertion below is that the sentences are the fixed ones and are not empty.
    /// A variant that grew a `String` field later would need this test extended, and
    /// that is the point of having it.
    #[test]
    fn every_variant_is_comparable_and_its_sentence_is_fixed() {
        let cases = [
            (
                VaultError::Unopenable,
                "the record cannot be opened with this key",
            ),
            (
                VaultError::ShortPassword,
                "the encryption password is too short to derive a vault key",
            ),
            (VaultError::EmptySalt, "the salt is empty"),
            (VaultError::BadNonceLength, "bad argument length"),
        ];
        for (variant, sentence) in &cases {
            assert_eq!(&variant.to_string(), sentence);
            assert!(!variant.to_string().is_empty());
            // PartialEq is what lets a test assert the taxonomy by equality.
            assert_eq!(*variant, *variant);
        }
        // Four variants, four distinct sentences, and `Unopenable` is NOT the same
        // value as any other — the taxonomy's single-cause claim depends on the
        // other three being distinguishable from it.
        assert_ne!(VaultError::Unopenable, VaultError::EmptySalt);
        assert_ne!(VaultError::Unopenable, VaultError::ShortPassword);
        assert_ne!(VaultError::Unopenable, VaultError::BadNonceLength);
    }
}
