//! The SEAL: a corpus row becomes one wire record, and the vault's READ-ONLY half and
//! the reader live here with it — all three are the same subject, which is what a
//! record IS on the wire.
//!
//! [`ids::record_id`] gives the id (ADR 0147 §2, variadic because four of the six kinds
//! have no `session_id`), [`schema::PayloadEnvelope`] the payload, and
//! [`crypto::build_record_aad`] binds the two together — so a blob sealed for one record
//! does not open for another, and the AAD's second half IS the string lever stores in its
//! `record_id` column.
//!
//! ⚠ THE USER ID REACHES THE WIRE **THROUGH THE AAD AND NOWHERE ELSE**. It is the AAD's
//! first half, and it is NOT a field of the payload: the envelope's `session_id` is the
//! ROW's own session id and is EMPTY for the three Board kinds that have none
//! ([`CorpusRow::session_id`], ADR 0147 §3). Two copies of one value under two names is
//! the ambiguity a reader is not allowed to resolve by guessing.
//!
//! ⚠ THE NONCE IS GENERATED PER RECORD, HERE. [`crypto::seal`] takes it as an argument and
//! generates nothing, because WebCrypto's AES-GCM takes an explicit IV (lever,
//! `vault.go:90-93`). Reusing one nonce under one key is a catastrophic GCM failure — it
//! leaks the authentication key — so [`fresh_nonce`] is called once per record and
//! `one_hundred_records_never_share_a_nonce` is the pin that would notice.
//!
//! ⚠ AND THE VAULT WRITE IS **BUILT HERE AND STILL NOT SENT**. [`vault_wrap_request`]
//! now carries a SPECIFIED wrap — ADR 0149, `0149-the-lever-vault-wrap-seals-a-random-key-under-a-
//! password-derived-key.md`: a RANDOM 32-byte vault key sealed under a password-derived key,
//! with the user id and the fixed `"vault"` marker in the AAD — and [`vault_unwrap`] reads one
//! back. NOTHING SENDS THE REQUEST: the `PUT` is the enrolment command's (Task 4), and that
//! command inherits ADR 0149's rule that the key it sealed must reach the session store in the
//! SAME command, because `new_vault_key` runs once per install and is never re-derived.

use base64::Engine as _;
use rand::Rng as _;

use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{VaultPut, VaultRead};
use crate::lever::crypto::{self, VaultError, VAULT_KEY_SIZE};
use crate::lever::ids::{self, RecordIdError};
use crate::lever::schema::{PayloadEnvelope, RecordKind, PAYLOAD_SCHEMA_VERSION};

// [`SealedRecord`] is declared in [`super::batch`], which is where the batcher that
// measures it lives, and seal.rs's involvement with it is only to hand one back.
use super::SyncError;

/// The four ways ONE record can be refused on the way to or from the wire.
#[derive(Debug, thiserror::Error)]
pub enum SealError {
    /// The row's own primary key does not yield a record id — over the 256-byte
    /// bound (a deep `space_path` is the realistic case), or missing a part.
    #[error("the record id could not be built: {0}")]
    Id(#[from] RecordIdError),
    /// The envelope would not serialise, or a wire value would not parse back.
    #[error("the payload envelope could not be serialised: {0}")]
    Json(#[from] serde_json::Error),
    /// The AES-GCM seal, the KDF, or an open.
    #[error("the payload could not be sealed or opened: {0}")]
    Crypto(#[from] VaultError),
    /// ⚠ THE READER DOES NOT KNOW THIS RECORD'S SCHEMA VERSION, and it is REFUSED
    /// rather than guessed (ADR 0147 §3). Guessing is what turns a format change
    /// into silent data loss: a field whose meaning moved would be read as the old
    /// meaning and written back into the local database. Refusing is loud, bounded,
    /// and costs one row until a reader catches up.
    ///
    /// THE SAME ARM CARRIES A ROW WHOSE SHAPE IS NOT THE SHAPE IT CLAIMS — a missing
    /// subject column, a `row` that is not an object, a `kdf_params` with no usable
    /// count — because those are the same fact seen from the other side: this build
    /// cannot read this record, and inventing a value for a part it cannot find is
    /// the guess this arm exists to refuse. The figure carried is the one the reader
    /// saw: the version, or `u8::MAX` where there is no version to name.
    #[error("the record's payload schema version {0} is not one this build knows")]
    UnknownSchemaVersion(u8),
}

// ── the seal ──────────────────────────────────────────────────────────────────

/// A fresh 12-byte GCM nonce from the OS CSPRNG.
///
/// ⚠ CALL THIS PER RECORD. [`crypto::seal`] generates nothing, so a caller that
/// hoists one nonce out of a loop seals every record under one IV — and two GCM
/// messages under one key and one nonce leak the authentication key. The spelling
/// is the workspace's: `rand::rng().fill(&mut buf)` (`provider_auth/oidc.rs:37`),
/// the same idiom as [`crypto::new_salt`].
pub fn fresh_nonce() -> [u8; crypto::NONCE_SIZE] {
    let mut nonce = [0u8; crypto::NONCE_SIZE];
    rand::rng().fill(&mut nonce);
    nonce
}

/// One row of one corpus table: the kind, the key components ADR 0147 §2 lists for
/// it, and the row's raw cells in DDL order.
///
/// The components are the parts AFTER the subject, which is why `message` carries
/// two of them and `native_message` one. The subject is never a component: it is
/// read back off the CELLS by [`CorpusRow::subject`], so no caller can pass a
/// session id where a component belongs and have it silently become the record's
/// identity.
#[derive(Debug, Clone)]
pub struct CorpusRow {
    kind: RecordKind,
    components: Vec<String>,
    cells: Vec<(String, serde_json::Value)>,
}

impl CorpusRow {
    /// Adopt 6a's raw row for one kind.
    ///
    /// `key` is the keyset cursor 6a's reader paged on — `SyncRow`'s first element —
    /// and it IS the kind's components in order.
    pub fn of(kind: RecordKind, key: Vec<String>, cells: Vec<(String, serde_json::Value)>) -> Self {
        Self {
            kind,
            components: key,
            cells,
        }
    }

    /// The kind this row belongs to.
    pub fn kind(&self) -> RecordKind {
        self.kind
    }

    /// The row's key components, IN ORDER, as [`walk`](super::walk) computed them.
    ///
    /// ⚠ THESE ARE THE COMPONENTS AND NOT THE PARTS: `parts[0]` is the SUBJECT and it is a
    /// property of the kind read off the row's cells by [`CorpusRow::subject`], so the list
    /// [`CorpusRow::record_id`] joins is `[subject] ++ this`. Widened to `pub` by ADR 0150
    /// for the same reason `subject` was — a delete call site that has to pass a row's OWN
    /// parts cannot do it from the row alone, and a hand-written list is a phantom row.
    ///
    /// ⚠ AND THE LIST IS NOT ALWAYS THE LENGTH ADR 0147 §2's TABLE SAYS: `walk.rs` appends
    /// the row's own `id` when `message_key` is NULL, so a NULL-keyed `message` answers
    /// with THREE components here and FOUR parts overall, the third of them EMPTY. ADR 0150
    /// §3 records that tiebreak, which the authority table omits.
    pub fn components(&self) -> &[String] {
        &self.components
    }

    /// One of the row's cells as TEXT, by column name — `None` when the column is absent
    /// or is not a string.
    ///
    /// ⚠ THE SAME CAUTION [`crate::lever::sync::walk`]'s `text_of` carries applies here and
    /// is NOT lifted: a MISSING cell and a cell holding the empty string are different facts
    /// about a row, and collapsing them to `""` is how a NULL `message_key` became one record
    /// id for every keyless prompt. This accessor answers `None` for both so a caller can
    /// tell them apart; it is for naming a row in an assertion, not for building an id.
    pub fn cell_text(&self, column: &str) -> Option<&str> {
        self.cells
            .iter()
            .find(|(name, _)| name == column)
            .and_then(|(_, value)| value.as_str())
    }

    pub fn cells(&self) -> &[(String, serde_json::Value)] {
        &self.cells
    }

    /// The row's subject, per ADR 0147 §2's table — a property OF THE KIND rather
    /// than a value a caller supplies.
    ///
    /// Empty for `session`, `task_artifact` and `stage`, the session id for
    /// `message` / `native_message`, and `space_path` for `task`. A MISSING column
    /// is a refusal and not an empty string: an empty subject is legal for three
    /// kinds and a lost value for the other three, and the honest reading of "the
    /// column is absent" is that this row is not the row its kind claims.
    ///
    /// ⚠ THE RULE IS ONE SENTENCE, and `task_artifact` is the row that made it one:
    /// a table whose unique key is COMPOSITE and which has NO separate scoping column
    /// puts every key column in `components` and leaves the SUBJECT empty. `stage`
    /// `(space_path, slug)` and `task_artifact` `(task_id, key)` both read that way,
    /// so three kinds — `session`, `task_artifact`, `stage` — share the empty arm and
    /// no kind duplicates a column to fill a subject slot.
    ///
    /// `task_artifacts` HAS NO `space_path` COLUMN — its DDL is `(task_id, key,
    /// markdown, created_at, updated_at)`, `storage/db/mod.rs:1080` — which is why an
    /// earlier reading of ADR 0147 §2 put it here at all. That row named a column the
    /// table does not have; implemented literally it asked for a cell that is never
    /// there and refused every artifact in the corpus, and the divergence it produced
    /// repeated `task_id` in the subject slot (`task_artifact ␁ task_id ␁ task_id ␁
    /// key`) — a duplicated column, not a scoping key. ADR 0147 §2's amendment note
    /// records the correction, and it is free only because nothing has been pushed:
    /// this id is AAD-bound, and AFTER a first push the same fix would orphan every
    /// sealed artifact permanently (lever has no delete verb and no GC).
    /// `every_column_the_adrs_table_names_is_a_real_column` in THIS FILE'S TEST MODULE
    /// is the test that keeps a subject from naming a column its table lacks — and it is
    /// ~1000 lines BELOW this comment, not next to it, which is worth saying because this
    /// file uses cross-references as its documentation strategy and a wrong direction
    /// here sends a reader the long way.
    ///
    /// ⚠ `pub` AND NOT PRIVATE, widened by ADR 0150 for ONE reason worth stating rather
    /// than leaving implicit: the rule is a property OF THE KIND, so a delete call site
    /// that holds a row and has to pass that row's OWN parts to
    /// [`crate::lever::sync::engine::SyncEngine::push_tombstone_for_parts`] needs it — and
    /// a tombstone whose parts are hand-written instead is a phantom row, which is the
    /// defect ADR 0150 lands. Nothing can be mutated through it: it answers a `&str`
    /// borrowed from the row's own cells.
    pub fn subject(&self) -> Result<&str, SealError> {
        match self.kind {
            RecordKind::Session
            | RecordKind::TaskArtifact
            | RecordKind::Stage
            | RecordKind::WorkflowAction
            | RecordKind::WorkflowEdge
            | RecordKind::SpaceConfig
            | RecordKind::RemoteTaskSession => Ok(""),
            RecordKind::Message | RecordKind::NativeMessage => {
                text_cell(&self.cells, "session_id", self.kind)
            }
            RecordKind::Task => text_cell(&self.cells, "space_sync_key", self.kind)
                .or_else(|_| text_cell(&self.cells, "space_path", self.kind)),
        }
    }

    /// The ROW'S OWN session id — the value [`PayloadEnvelope::session_id`] carries
    /// (ADR 0147 §3).
    ///
    /// Three of the six kinds have one and it is read off their own cells: `session`'s
    /// `id` IS the session id, and `message` / `native_message` carry a `session_id`
    /// column. The other three have NO session id to carry — `tasks` and `stages` are
    /// Board tables keyed on `space_path` / `(space_path, slug)` and `task_artifacts` is
    /// keyed on `(task_id, key)`, none of which is a session — and for those the answer
    /// is the EMPTY STRING, which is the honest "no such thing for this row" rather
    /// than an invention.
    ///
    /// ⚠ NEVER THE USER ID, and the two refusals in the arms below are what keep it that
    /// way. The user id is already bound into the AAD by [`crypto::build_record_aad`]; a
    /// second copy in the payload would be the same value under two names, which is the
    /// ambiguity this field's own name forbids — and it is what the field held before
    /// ADR 0147 §3 was amended to state the rule.
    /// ⚠ AND A MISSING OR NON-TEXT `session_id` COLUMN IS A REFUSAL, NOT AN EMPTY
    /// STRING, for exactly the reason [`CorpusRow::subject`] gives: the three
    /// session-carrying kinds are session rows, so a row of one without a session id is
    /// not the row its kind claims. The empty answer above belongs to the three kinds
    /// whose TABLE has no such column, and conflating the two would seal a `message`
    /// row as one whose session cannot be named.
    ///
    /// Like the subject this is a property OF THE KIND and not a value a caller
    /// supplies, so no call site can pass a user id here and have it ride out under a
    /// name that means something else.
    fn session_id(&self) -> Result<String, SealError> {
        match self.kind {
            // A `session` row's own `id` IS the session id — a component of its record
            // id rather than its subject (ADR 0147 §2), so the column is read off the
            // cells the same way the subject is.
            RecordKind::Session => text_cell(&self.cells, "id", self.kind).map(|id| id.to_string()),
            RecordKind::Message | RecordKind::NativeMessage => {
                text_cell(&self.cells, "session_id", self.kind).map(String::from)
            }
            // ⚠ EMPTY, AND EMPTY IS THE ANSWER AND NOT A PLACEHOLDER. `tasks`,
            // `task_artifacts` and `stages` hold no session id in ANY column
            // (`storage/db/mod.rs`: `tasks` :1032, `task_artifacts` :1080, `stages`
            // :1010 — none has one; the Board's link to a Session lives in the
            // `task_sessions` JOIN TABLE, which is not one of the six corpus tables and
            // is not walked), so there is nothing here to read. Inventing one — a
            // synthetic id, the row's own primary key, or the user id this used to
            // carry — would put a value in a field named for something the row does not
            // have, and the envelope is NOT AAD-bound, so a reader cannot be told to
            // guess. ADR 0147 §3's amendment records the rule.
            RecordKind::Task
            | RecordKind::TaskArtifact
            | RecordKind::Stage
            | RecordKind::WorkflowAction
            | RecordKind::WorkflowEdge
            | RecordKind::SpaceConfig
            | RecordKind::RemoteTaskSession => Ok(String::new()),
        }
    }

    /// The record id ADR 0147 §2's table fixes for this kind, assembled by
    /// [`ids::record_id`] — variadic, because four of the six kinds have no
    /// `session_id` and two of those need a second component.
    pub fn record_id(&self) -> Result<String, SealError> {
        let subject = self.subject()?;
        let mut parts: Vec<&str> = Vec::with_capacity(self.components.len() + 1);
        parts.push(subject);
        parts.extend(self.components.iter().map(String::as_str));
        Ok(ids::record_id(self.kind, &parts)?)
    }

    /// The envelope: `v` first, then the kind, the row's OWN session id, and the
    /// row's EVERY column in DDL order.
    ///
    /// ⚠ **THE THIRD FIELD IS THE ROW'S SESSION ID AND NEVER THE USER ID.** It used to
    /// be `user_id.to_string()` — the AAD's user half passed in here — which put a
    /// lever USER id in a field NAMED `session_id`, in the same envelope
    /// [`schema::tombstone`] fills with a real Archimedes session id, so one field
    /// carried two meanings across one sealed corpus. ADR 0147 §3 now states the
    /// rule and `every_sealed_envelope_carries_its_own_session_id_and_never_the_user`
    /// pins it for all six kinds.
    ///
    /// **The signature therefore no longer takes a `user_id`.** Removing the parameter
    /// is the part that makes the rule stick: a caller cannot put a value in a field it
    /// cannot reach, and the one value that used to be reachable here is already bound
    /// into the AAD by [`crypto::build_record_aad`]. Repeating it in the payload would
    /// put the same value in two places under two names.
    ///
    /// `row` is built from the cells and not from a typed struct, which is the whole
    /// reason 6a's read path exists: `SessionRow` carries ten of the `sessions`
    /// table's seventeen columns, and a record serialised from it would ship seven
    /// fewer — including `ready`'s three states and the `ready`+`advance_outcome`
    /// pair, one fact written by one statement.
    pub fn envelope(&self) -> Result<PayloadEnvelope, SealError> {
        Ok(PayloadEnvelope {
            v: PAYLOAD_SCHEMA_VERSION,
            kind: self.kind,
            session_id: self.session_id()?,
            row: serde_json::Value::Object(
                self.cells
                    .iter()
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect(),
            ),
        })
    }

    /// Seal the row into `nonce(12) ‖ ciphertext ‖ tag(16)` under a FRESH nonce.
    ///
    /// The AAD is [`crypto::build_record_aad`] over this user and this row's own
    /// record id, so a blob sealed for one record does not open for another.
    pub fn seal(
        &self,
        user_id: &str,
        vault_key: &[u8; VAULT_KEY_SIZE],
    ) -> Result<Vec<u8>, SealError> {
        self.seal_under(user_id, vault_key, &self.record_id()?)
    }

    /// [`Self::seal`] with the record id supplied, for a caller that has already
    /// built one and wants the two to be provably the same string.
    ///
    /// `user_id` goes into the AAD and into NOTHING ELSE — the payload's `session_id`
    /// is the row's own, built by [`CorpusRow::envelope`], which takes no user id at
    /// all. The argument is here because the AAD needs it and the envelope does not.
    pub fn seal_under(
        &self,
        user_id: &str,
        vault_key: &[u8; VAULT_KEY_SIZE],
        record_id: &str,
    ) -> Result<Vec<u8>, SealError> {
        let plaintext = serde_json::to_vec(&self.envelope()?)?;
        // THE NONCE IS BORN HERE, per record, and it becomes the blob's own first
        // twelve bytes: `crypto::seal` returns `ciphertext ‖ tag` and expects the
        // caller to carry the nonce, which is why the framing asymmetry is this
        // file's problem and not the library's.
        let nonce = fresh_nonce();
        let aad = crypto::build_record_aad(user_id, record_id);
        crypto::seal(vault_key, &nonce, &aad, &plaintext).map_err(SealError::Crypto)
    }
}

/// One named cell, as text — or a refusal when the column is absent or is not text.
/// See [`CorpusRow::subject`] for why that is a refusal rather than an empty string.
fn text_cell<'c>(
    cells: &'c [(String, serde_json::Value)],
    name: &str,
    kind: RecordKind,
) -> Result<&'c str, SealError> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_str())
        .ok_or_else(|| {
            crate::agent::debuglog::log(&format!(
                "lever: a {kind:?} row carries no text `{name}` column — refused rather than \
                 sealed under an invented subject"
            ));
            SealError::UnknownSchemaVersion(u8::MAX)
        })
}

// ── the vault, READ-ONLY ──────────────────────────────────────────────────────

/// The `kdf_version` this build can derive with: 1, PBKDF2-HMAC-SHA256.
///
/// ⚠ READ IT BEFORE ANY DERIVATION AND REFUSE ANYTHING ELSE ([`vault_inputs`]). A v2 row's
/// parameters are not this module's input grammar, and deriving a v1 key from them answers a
/// key that opens nothing and reports no cause — the same shape as a wrong password, which
/// is the failure lever's ADR 0007 §11 records as having "no diagnostic anywhere".
pub const SUPPORTED_KDF_VERSION: i16 = 1;

/// The three derivation inputs of a stored vault row, with the wrapped key
/// deliberately ABSENT.
///
/// Not a newtype over [`VaultRead`], so that no caller can reach a wrapped key
/// through it: lever's GET never carries one (`handlers_sync_vault.go`'s absence
/// contract, pinned by `TestVaultGetNeverReturnsTheWrappedKey`), and a type that
/// could hold one would be a type a future edit could start filling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultInputs {
    /// The PBKDF2 round count, READ OUT OF `kdf_params` and never defaulted.
    pub iterations: u32,
    /// Which KDF generation produced the row.
    pub kdf_version: i16,
    /// The per-user salt, decoded. Not a secret (ADR 0007 §11) and never rotated.
    pub salt: Vec<u8>,
    /// Whether a wrapped-key row exists at all. `false` is the state a first vault
    /// write arrives in, and it is not an error.
    pub has_wrapped_key: bool,
}

/// Read the derivation inputs of `GET /v1/sync/vault`.
///
/// ⚠ [`VaultInputs::kdf_version`] IS READ FIRST, and a caller that derives MUST
/// refuse anything but [`SUPPORTED_KDF_VERSION`] before spending a round.
/// ⚠ AND [`VaultInputs::iterations`] comes out of the row's OWN `kdf_params` JSON.
/// [`crypto::DEFAULT_ITERATIONS`] is 600 000 and is NOT used here, on
/// `docs/api-v1.md:764-770`'s instruction ("read it out of here; do not hardcode
/// one"): a wrapped key is recoverable only at the count it was wrapped at, and a
/// count that disagrees is an unopenable ciphertext with no diagnostic anywhere.
pub async fn vault_inputs(client: &LeverClient) -> Result<VaultInputs, SyncError> {
    let read: VaultRead = client.get_vault().await?;
    Ok(VaultInputs {
        iterations: iterations_of(&read.kdf_params)?,
        kdf_version: read.kdf_version,
        salt: crypto::b64_decode(&read.kdf_salt).map_err(SealError::Crypto)?,
        has_wrapped_key: read.has_vault_key,
    })
}

/// The iteration count out of a `kdf_params` JSON object.
///
/// A v1 row's `kdf_params` is `{"iterations":600000}`; the count is a JSON NUMBER
/// and the only key this build reads. Anything else — no key, a string, a zero, a
/// count too large for a `u32` — is a refusal, because
/// [`crypto::derive_vault_key`] would otherwise answer a key from nothing and every
/// device would call it "wrong password".
pub fn iterations_of(kdf_params: &str) -> Result<u32, SealError> {
    let parsed: serde_json::Value = serde_json::from_str(kdf_params)?;
    let count = parsed
        .get("iterations")
        .and_then(serde_json::Value::as_u64)
        .filter(|n| *n != 0 && u32::try_from(*n).is_ok())
        .ok_or(SealError::UnknownSchemaVersion(u8::MAX))?;
    Ok(u32::try_from(count).expect("the filter above proved it fits"))
}

/// The body a `PUT /v1/sync/vault` WOULD send, given a sealed blob.
///
/// ⚠ **THIS IS NOT A SEND, AND NOTHING IN THIS BUILD SENDS IT.** It exists so the
/// required-keys rule is written down once, and [`vault_wrap_request`] is its only
/// production-shaped caller. Three rules it encodes:
///
/// 1. `kdf_salt` travels beside the wrapped key. It is REQUIRED, and a wrap stored
///    without its salt "does not fail at write time: it succeeds, and the failure
///    lands later, on every device, as 'wrong password' with no diagnostic anywhere"
///    (lever ADR 0007 §11 — PBKDF2 answers a key for EVERY salt).
/// 2. `kdf_version` is `None`, so the KEY IS OMITTED. [`VaultPut::kdf_version`]'s
///    `skip_serializing_if` is what makes that true: serde's default would send
///    `null`, which lever decodes into a `*int16` ZERO and answers 400.
/// 3. The count in `kdf_params` is the ROW'S OWN, not a constant.
///
/// WHAT WAS MISSING IS NOW [`vault_wrap_request`]: which secret seals the vault key, and
/// under which key, is specified by ADR 0149 — a RANDOM `WK` sealed under a
/// password-derived key, with the user id and the `"vault"` marker in the AAD. This
/// builder is unchanged by that, because it never carried a policy: it carries the three
/// REQUIRED KEYS, and the wrap arrives as an argument.
pub fn vault_put_request(inputs: &VaultInputs, wrapped_key: &[u8]) -> VaultPut {
    VaultPut {
        wrapped_key: base64::engine::general_purpose::STANDARD.encode(wrapped_key),
        kdf_params: serde_json::json!({ "iterations": inputs.iterations }).to_string(),
        kdf_salt: base64::engine::general_purpose::STANDARD.encode(&inputs.salt),
        kdf_version: None,
    }
}

/// The body a `PUT /v1/sync/vault` carries for ONE install's vault wrap (ADR 0149).
///
/// THE PROCEDURE, in the order it happens: `derive_vault_key(password, &inputs.salt,
/// inputs.iterations)` — the count out of the ROW's own `kdf_params` and never
/// [`crypto::DEFAULT_ITERATIONS`] — then [`fresh_nonce`], then
/// `crypto::seal(derived, &nonce, &crypto::build_vault_aad(user_id), vault_key)`, and
/// finally [`vault_put_request`], which already emits the salt and the count beside it.
/// The blob is `crypto::seal`'s output VERBATIM: the framing is
/// `nonce(12) ‖ ciphertext(32) ‖ tag(16)` and there is nothing to re-frame.
///
/// ⚠ **THE PLAINTEXT IS `vault_key` — RANDOM BYTES FROM
/// [`crypto::new_vault_key`] — AND NEVER THE DERIVED KEY.** Sealing the derived key
/// would make `wrapped_key` a deterministic function of `(password, salt, iterations,
/// user_id)`: no content of its own, never read back by [`vault_unwrap`], and a SECOND
/// offline password oracle for anybody holding the server row. PBKDF2 run against a
/// blob whose plaintext is unguessable is the only version of this that is not an
/// oracle. ADR 0149 records the rejection.
///
/// ⚠ **THE CALLER MUST KEEP THE KEY IT SEALED, IN THIS SAME COMMAND.** The enrolment
/// command that calls this must pass its `vault_key` into the session store beside
/// `credential.owner_hint`. [`crypto::new_vault_key`] runs exactly ONCE per install and
/// its output is never re-derived: the sealed row is the only durable copy, no route
/// returns a wrapped key, and an enrolment that seals `WK` and returns leaves the
/// enrol-then-enable path deadlocked on a password prompt it cannot satisfy.
///
/// THE PASSWORD IS USED ONCE AND LOGGED NOWHERE. It reaches the KDF and nothing else: no
/// log line, no field of the returned [`VaultPut`], and no error carries it —
/// [`VaultError`]'s four variants carry no payload at all.
///
/// ⚠ **AND THIS STILL DOES NOT SEND.** It returns a body; the `PUT` is the caller's. What
/// it does now is make the body a SPECIFIED one rather than an empty shape.
pub fn vault_wrap_request(
    user_id: &str,
    password: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    inputs: &VaultInputs,
) -> Result<VaultPut, SealError> {
    // THE DERIVATION, AT THE ROW'S OWN COUNT AND THE ROW'S OWN SALT. A short password,
    // an empty salt or a zero count is refused here, before any ciphertext exists, so
    // the failure is a named one rather than an unopenable blob.
    let derived = crypto::derive_vault_key(password, &inputs.salt, inputs.iterations)
        .map_err(SealError::Crypto)?;
    let mut key = [0u8; VAULT_KEY_SIZE];
    key.copy_from_slice(&derived);

    // THE NONCE IS BORN HERE, per wrap, for the GCM reason `fresh_nonce` gives: two
    // messages under one key and one nonce leak the authentication key. `crypto::seal`
    // takes it as an argument and generates nothing, so it becomes the blob's own first
    // twelve bytes.
    let nonce = fresh_nonce();
    // THE AAD'S RECORD SLOT IS THE MARKER, and it comes out of the same builder a
    // record's AAD does, so the two cannot drift.
    let aad = crypto::build_vault_aad(user_id);
    let wrapped = crypto::seal(&key, &nonce, &aad, vault_key).map_err(SealError::Crypto)?;
    // The existing builder, so the required-keys rule (salt beside the wrap, the row's
    // own count in `kdf_params`, `kdf_version` OMITTED) stays written down once.
    Ok(vault_put_request(inputs, &wrapped))
}

/// Open a wrap written by [`vault_wrap_request`], returning the vault key `WK`.
///
/// THE THREE DERIVATION INPUTS ARE ARGUMENTS, and they are the ones the ROW carries:
/// `salt` and `iterations` out of `kdf_salt` / `kdf_params` — see
/// [`vault_unwrap_inputs`], which reads both off a `GET /v1/sync/vault`'s `VaultRead` —
/// and `password` typed by the human. Nothing derives `WK` twice and nothing defaults the
/// count: a wrap is recoverable ONLY at the count it was wrapped at, and a count that
/// disagrees is an unopenable ciphertext with no diagnostic anywhere
/// (`docs/api-v1.md:764-770`).
///
/// ⚠ **THE NONCE IS READ OUT OF THE BLOB AND NEVER GENERATED.** `crypto::open` takes the
/// nonce as a separate `&[u8; NONCE_SIZE]`, so `open(derived, fresh_nonce(), …)`
/// COMPILES, runs, and fails with `Unopenable` — an error that reads exactly like a wrong
/// password and would send a human to change a password that was never wrong. The blob
/// carries its own nonce at its head, which is the framing's whole reason for the 12-byte
/// prefix, so the steps are spelled out rather than folded:
///
/// 1. base64-decode the STANDARD-alphabet string (`crypto::b64_decode`, the one alphabet
///    this crate decodes with — unpadded and URL-safe input are refused rather than
///    silently accepted by one reader and rejected by another);
/// 2. the [`crypto::MIN_BLOB_LENGTH`] floor, **before any slicing** — a 0-, 12- or
///    27-byte value is a refusal here, not a slice out of range;
/// 3. split the head at [`crypto::NONCE_SIZE`] and `try_into()` it — the floor above is
///    what makes that conversion infallible, and the message says so;
/// 4. derive at the row's own salt and count, then `crypto::open(derived, &nonce, &aad,
///    &blob)` with the AAD of the wrap's own marker, which strips the head itself and
///    authenticates the tail under the nonce argument;
/// 5. `try_into()` a `[u8; VAULT_KEY_SIZE]`.
///
/// THE LAST STEP IS MAPPED BY HAND, because [`VaultError`] has no key-length arm and this
/// plan adds none: a plaintext that is not exactly 32 bytes is a row whose shape is not
/// the shape it claims, which is [`SealError::UnknownSchemaVersion`] carrying `u8::MAX` —
/// the arm [`iterations_of`] and [`text_cell`] already use for that meaning. Reaching it
/// needs a wrap this build did not write, since [`vault_wrap_request`] seals exactly
/// `VAULT_KEY_SIZE` bytes.
///
/// EVERY FAILURE IS AN `Err` AND NONE IS A PANIC, and no error names the password, the
/// key or a blob byte: a wrong key, a wrong AAD and a corrupt blob are
/// [`VaultError::Unopenable`] on purpose, because telling them apart would answer "is
/// this someone else's wrap?" for anybody who can present one.
pub fn vault_unwrap(
    user_id: &str,
    salt: &[u8],
    iterations: u32,
    password: &str,
    wrapped_key_b64: &str,
) -> Result<[u8; VAULT_KEY_SIZE], SealError> {
    // (1) THE DECODE FIRST. The input is a base64 `&str` and the blob is bytes; the
    // alphabet is the one every other decoding site in this crate uses.
    let blob = crypto::b64_decode(wrapped_key_b64).map_err(SealError::Crypto)?;

    // (2) THE FLOOR, BEFORE ANY SLICING. Without it a 12-byte or a 0-byte value is a
    // panic on attacker-influenced bytes, and `crypto::open` makes the same argument for
    // its own slicing.
    if blob.len() < crypto::MIN_BLOB_LENGTH {
        return Err(SealError::Crypto(VaultError::Unopenable));
    }

    // (3) THE BLOB'S OWN NONCE, at its head. The conversion cannot fail: the slice is
    // `MIN_BLOB_LENGTH` bytes or more and `NONCE_SIZE` by construction, which the floor
    // above proves.
    let (head, _) = blob.split_at(crypto::NONCE_SIZE);
    let nonce: &[u8; crypto::NONCE_SIZE] = head.try_into().expect("NONCE_SIZE bytes");

    // (4) THE DERIVATION AT THE ROW'S OWN SALT AND ITS OWN COUNT — the same two values
    // the derivation arguments carry, because a wrap is recoverable ONLY at the count it
    // was wrapped at and a disagreement is an unopenable ciphertext with no diagnostic.
    // A short password, an empty salt or a zero count is refused here by
    // `derive_vault_key` itself.
    let derived =
        crypto::derive_vault_key(password, salt, iterations).map_err(SealError::Crypto)?;
    let mut key = [0u8; VAULT_KEY_SIZE];
    key.copy_from_slice(&derived);

    // (5) THE OPEN. The nonce is the BLOB'S OWN, read at step (3) and never generated —
    // see the doc comment for what `open(key, fresh_nonce(), …)` would look like instead.
    let aad = crypto::build_vault_aad(user_id);
    let plaintext = crypto::open(&key, nonce, &aad, &blob).map_err(SealError::Crypto)?;

    // (6) THE LENGTH, MAPPED BY HAND — see the doc comment for why this arm and not a
    // new `VaultError` variant.
    plaintext
        .try_into()
        .map_err(|_| SealError::UnknownSchemaVersion(u8::MAX))
}

/// [`vault_unwrap`] with its derivation inputs read off a row.
///
/// THE WRAP IS NOT ONE OF [`VaultRead`]'S FOUR FIELDS, which is the limit ADR 0149
/// records: lever stores `wrapped_key` verbatim and NEVER returns it, so today the only
/// string this function has an input for is one a device already held — the wrap this
/// build wrote and kept in the session store, or an export. A delivery route for the
/// blob is a follow-up card, and when it lands the call is `vault_unwrap` over
/// `vault_unwrap_inputs(read)?` plus that string.
pub fn vault_unwrap_inputs(read: &VaultRead) -> Result<(Vec<u8>, u32), SealError> {
    Ok((
        crypto::b64_decode(&read.kdf_salt).map_err(SealError::Crypto)?,
        iterations_of(&read.kdf_params)?,
    ))
}

// ── the reader ────────────────────────────────────────────────────────────────

/// One record that came OFF a pull, opened and checked.
///
/// The three things a caller cannot get from [`PulledRecord`] alone: the envelope's
/// KIND, which says which table the row belongs to; the record id the reader was
/// given, which is the AAD's second half and therefore proof the wire's id and the
/// convention's id are the same string; and the payload in the clear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedRecord {
    /// The record id as it arrived.
    pub record_id: String,
    /// The kind the envelope declares.
    pub kind: RecordKind,
    /// The payload's schema version, which [`open_payload`] has already refused if
    /// it is not [`PAYLOAD_SCHEMA_VERSION`].
    pub version: u8,
    /// The row's columns, in the order the writing device sent them.
    pub row: serde_json::Value,
}

/// Open one sealed blob off the wire.
///
/// ⚠ **THE SCHEMA VERSION IS CHECKED BEFORE THE ROW IS READ, AND AN UNKNOWN ONE IS
/// REFUSED.** ADR 0147 §3: "the reader MUST branch on it and refuse a version it
/// does not know rather than guessing", because guessing is what turns a format
/// change into silent data loss — a field whose meaning moved would be read as the
/// old meaning and written back into the local database. Refusing is loud, bounded,
/// and costs one row until a reader catches up.
///
/// `user_id` and `record_id` are the AAD's two halves, so a blob that does not open
/// is either not ours, not this record's, or not intact — and
/// [`VaultError::Unopenable`] deliberately does not say which.
pub fn open_payload(
    user_id: &str,
    record_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    blob: &[u8],
) -> Result<OpenedRecord, SealError> {
    // The floor BEFORE any slicing, for the reason `crypto::open` states: a blob of
    // 16 to 27 bytes is long enough to reach the cipher while the framing is already
    // a lie.
    if blob.len() < crypto::MIN_BLOB_LENGTH {
        return Err(SealError::Crypto(VaultError::Unopenable));
    }
    let (head, _) = blob.split_at(crypto::NONCE_SIZE);
    let nonce: &[u8; crypto::NONCE_SIZE] = head.try_into().expect("NONCE_SIZE bytes");
    let aad = crypto::build_record_aad(user_id, record_id);
    let plaintext = crypto::open(vault_key, nonce, &aad, blob)?;
    let envelope: PayloadEnvelope = serde_json::from_slice(&plaintext)?;

    // THE REFUSAL, AND IT IS BEFORE ANY USE OF `row`. See the doc comment.
    if envelope.v != PAYLOAD_SCHEMA_VERSION {
        crate::agent::debuglog::log(&format!(
            "lever: record {record_id} arrived at schema version {} and this build knows only \
             {PAYLOAD_SCHEMA_VERSION} — refused, not guessed",
            envelope.v
        ));
        return Err(SealError::UnknownSchemaVersion(envelope.v));
    }
    Ok(OpenedRecord {
        record_id: record_id.to_string(),
        kind: envelope.kind,
        version: envelope.v,
        row: envelope.row,
    })
}

// ── the seal ──────────────────────────────────────────────────────────────────
//
// THE SEAL'S TESTS LIVE IN `tests/seal.rs`, attached by the `#[path]` below — this
// file crossed the 800-code-line gate the moment the `session_id` pin landed, and the
// gate counts an inline `#[cfg(test)] mod tests` as part of the file on purpose
// (`scripts/check-file-size.sh`). A test file under a `tests/` directory classifies as
// the TEST class in its own right, which is the split by subject that file asks for.

#[cfg(test)]
#[path = "tests/seal.rs"]
mod seal_tests;

#[cfg(test)]
#[path = "tests/seal_workflows_v2.rs"]
mod seal_workflows_v2_tests;
