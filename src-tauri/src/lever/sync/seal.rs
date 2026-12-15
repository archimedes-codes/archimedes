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
//! ⚠ THE NONCE IS GENERATED PER RECORD, HERE. [`crypto::seal`] takes it as an argument and
//! generates nothing, because WebCrypto's AES-GCM takes an explicit IV (lever,
//! `vault.go:90-93`). Reusing one nonce under one key is a catastrophic GCM failure — it
//! leaks the authentication key — so [`fresh_nonce`] is called once per record and
//! `one_hundred_records_never_share_a_nonce` is the pin that would notice.
//!
//! ⚠ AND THE VAULT WRITE IS **NOT** HERE. [`vault_put_request`] builds the body a
//! `PUT /v1/sync/vault` would send and NOTHING SENDS IT: the wrapping procedure is
//! specified in neither repository, and a wrong wrap is worse than no wrap because it
//! looks like it worked. Follow-up card: **lever: Task 6c — the vault wrap**.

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

    /// The row's subject, per ADR 0147 §2's table — a property OF THE KIND rather
    /// than a value a caller supplies.
    ///
    /// Empty for `session` and `stage` (the empty first part that keeps their arity
    /// at three-or-four), the session id for `message` / `native_message`, and the
    /// scoping column for the two Board kinds. A MISSING column is a refusal and not
    /// an empty string: an empty subject is legal for two kinds and a lost value for
    /// the other four, and the honest reading of "the column is absent" is that this
    /// row is not the row its kind claims.
    ///
    /// ⚠ `task_artifact`'s SUBJECT IS `task_id`, ITS OWN COMPOSITE KEY'S LEADING
    /// COLUMN, AND NOT A `space_path`. `task_artifacts` HAS NO `space_path` COLUMN —
    /// its DDL is `(task_id, key, markdown, created_at, updated_at)` — so the first
    /// spelling of this match asked for a column the table does not hold, and every
    /// artifact in the corpus was refused with `UnknownSchemaVersion(255)`. The
    /// subject being a per-kind PROPERTY of the table rather than a field of the
    /// convention is what makes that recoverable: the id is still
    /// `task_artifact ␁ task_id ␁ task_id ␁ key`, four parts, and the pair is unique
    /// per user exactly as `(task_id, key)` is unique per task.
    ///
    /// ADR 0147 §2's table says "subject `space_path`" for this row, and that is a
    /// DEVIATION recorded here rather than adapted to: the alternative readings are
    /// (a) join through `tasks` to fetch a column this kind's row does not carry, and
    /// (b) an empty subject, which would put the artifact's identity in its components
    /// alone. (a) is a second query per artifact on the seed path and a second source
    /// of truth for a fact the row already has; (b) loses the scoping key the subject
    /// exists to carry. The id is AAD-bound and irreversible, so the choice is
    /// recorded in ADR 0147's Consequences rather than left in a match arm.
    fn subject(&self) -> Result<&str, SealError> {
        match self.kind {
            RecordKind::Session | RecordKind::Stage => Ok(""),
            RecordKind::Message | RecordKind::NativeMessage => {
                text_cell(&self.cells, "session_id", self.kind)
            }
            RecordKind::Task => text_cell(&self.cells, "space_path", self.kind),
            RecordKind::TaskArtifact => text_cell(&self.cells, "task_id", self.kind),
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

    /// The envelope: `v` first, then the kind, the user id and the row's EVERY
    /// column in DDL order.
    ///
    /// `row` is built from the cells and not from a typed struct, which is the whole
    /// reason 6a's read path exists: `SessionRow` carries ten of the `sessions`
    /// table's seventeen columns, and a record serialised from it would ship seven
    /// fewer — including `ready`'s three states and the `ready`+`advance_outcome`
    /// pair, one fact written by one statement.
    pub fn envelope(&self, user_id: &str) -> Result<PayloadEnvelope, SealError> {
        Ok(PayloadEnvelope {
            v: PAYLOAD_SCHEMA_VERSION,
            kind: self.kind,
            session_id: user_id.to_string(),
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
    pub fn seal_under(
        &self,
        user_id: &str,
        vault_key: &[u8; VAULT_KEY_SIZE],
        record_id: &str,
    ) -> Result<Vec<u8>, SealError> {
        let plaintext = serde_json::to_vec(&self.envelope(user_id)?)?;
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
/// required-keys rule is written down once and so the follow-up card has a body to
/// fill in rather than a discovery to make. Three rules it encodes:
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
/// WHAT IS MISSING IS THE WRAP ITSELF: which secret seals the vault key, and under
/// which key, is specified in NEITHER repository — lever's `docs/api-v1.md:830-840`
/// says only that the blob is "stored verbatim" and cannot be opened, and
/// `internal/web/static/sync.js:276` describes the wrap as something a DEVICE
/// ALREADY HELD. Inventing one would store a wrap no device can open, and it would
/// look like it worked. Follow-up card: **lever: Task 6c — the vault wrap**.
pub fn vault_put_request(inputs: &VaultInputs, wrapped_key: &[u8]) -> VaultPut {
    VaultPut {
        wrapped_key: base64::engine::general_purpose::STANDARD.encode(wrapped_key),
        kdf_params: serde_json::json!({ "iterations": inputs.iterations }).to_string(),
        kdf_salt: base64::engine::general_purpose::STANDARD.encode(&inputs.salt),
        kdf_version: None,
    }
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

#[cfg(test)]
mod tests {
    //! The SEAL's tests: the four-part record id, the completeness of a `sessions`
    //! row, the round trip, the nonce, the KDF count, the vault write's required keys
    //! and the schema-version refusal.
    use super::*;
    use crate::lever::crypto::VAULT_KEY_SIZE;
    use std::collections::HashSet;

    const USER: &str = "user-0123456789abcdef";

    /// A key that is not the all-zero key, so a seal that ignored it would still fail
    /// every open.
    fn test_key() -> [u8; VAULT_KEY_SIZE] {
        let mut key = [0u8; VAULT_KEY_SIZE];
        rand::rng().fill(&mut key);
        key
    }

    /// A message row as 6a's reader hands it over: the rowid as the key and every
    /// column of `messages` in DDL order.
    fn message_row() -> CorpusRow {
        let cells = vec![
            ("id".to_string(), serde_json::json!(42)),
            ("session_id".to_string(), serde_json::json!("arch_0d9f")),
            ("kind".to_string(), serde_json::json!("user")),
            ("message_key".to_string(), serde_json::json!("k:1")),
            (
                "payload_json".to_string(),
                serde_json::json!("{\"body\":\"hi\"}"),
            ),
            (
                "created_at".to_string(),
                serde_json::json!(1_700_000_000_000i64),
            ),
        ];
        CorpusRow::of(
            RecordKind::Message,
            vec!["user".into(), "k:1".into()],
            cells,
        )
    }

    // ── the seal ──────────────────────────────────────────────────────────────

    /// THE FOUR-PART FORM, which is the proof the variadic signature is wired
    /// correctly: `message` carries `session_id` as its subject AND `kind` and
    /// `message_key` as two components, so the id is four parts and not three.
    ///
    /// A three-argument `record_id(kind, session_id, component)` cannot express this
    #[test]
    fn a_message_rows_record_id_is_the_four_part_form() {
        let row = message_row();
        let built = row.record_id().expect("a message row yields an id");
        let expected =
            ids::record_id(RecordKind::Message, &["arch_0d9f", "user", "k:1"]).expect("legal");
        assert_eq!(
            built, expected,
            "the subject comes off the row's cells, not off the caller"
        );
        assert_eq!(
            built.matches(ids::RECORD_ID_DELIMITER).count(),
            3,
            "four parts, three delimiters: {built:?}"
        );

        // … and the same variadic call carries the THREE other shapes, because a
        // four-part-only fix would break them: `native_message` (one component),
        // `task` (a `space_path` subject) and `stage` (an EMPTY subject plus two
        // components).
        let native = CorpusRow::of(
            RecordKind::NativeMessage,
            vec!["7".into()],
            vec![("session_id".to_string(), serde_json::json!("arch_0d9f"))],
        );
        assert_eq!(
            native.record_id().expect("a native row yields an id"),
            ids::record_id(RecordKind::NativeMessage, &["arch_0d9f", "7"]).expect("legal")
        );
        let stage = CorpusRow::of(
            RecordKind::Stage,
            vec!["/space".into(), "doing".into()],
            vec![],
        );
        assert_eq!(
            stage.record_id().expect("a stage row yields an id"),
            ids::record_id(RecordKind::Stage, &["", "/space", "doing"]).expect("legal")
        );
        let task = CorpusRow::of(
            RecordKind::Task,
            vec!["tsk_1".into()],
            vec![("space_path".to_string(), serde_json::json!("/space"))],
        );
        assert_eq!(
            task.record_id().expect("a task row yields an id"),
            ids::record_id(RecordKind::Task, &["/space", "tsk_1"]).expect("legal")
        );

        // ⚠ `task_artifact`'s SUBJECT IS ITS OWN COMPOSITE KEY'S LEADING COLUMN, and
        // this is the arm that caught it: `task_artifacts` has NO `space_path` column,
        // so a subject read off one is a refusal of every artifact in the corpus. The
        // id is `task_artifact ␁ task_id ␁ task_id ␁ key` — four parts, and the pair is
        // unique per user exactly as the table's PRIMARY KEY is unique per task. See
        // [`CorpusRow::subject`] for the deviation this records against ADR 0147 §2.
        let artifact = CorpusRow::of(
            RecordKind::TaskArtifact,
            vec!["tsk_1".into(), "plan".into()],
            vec![
                ("task_id".to_string(), serde_json::json!("tsk_1")),
                ("key".to_string(), serde_json::json!("plan")),
            ],
        );
        let artifact_id = artifact.record_id().expect("an artifact row yields an id");
        assert_eq!(
            artifact_id,
            ids::record_id(RecordKind::TaskArtifact, &["tsk_1", "tsk_1", "plan"]).expect("legal")
        );
        assert_eq!(
            artifact_id.matches(ids::RECORD_ID_DELIMITER).count(),
            3,
            "four parts: {artifact_id:?}"
        );
    }

    /// A row whose subject column is ABSENT is refused, not sealed under an invented
    /// empty subject — an empty subject is legal for `session` and `stage` and a lost
    #[test]
    fn a_row_with_no_subject_column_is_refused() {
        let orphan = CorpusRow::of(
            RecordKind::Message,
            vec!["user".into(), "k1".into()],
            vec![],
        );
        assert!(
            matches!(
                orphan.record_id(),
                Err(SealError::UnknownSchemaVersion(255))
            ),
            "a `message` row with no `session_id` is not a message row"
        );
        // … and the two empty-subject kinds are NOT refused by the same rule, because
        // their subject is empty by design and needs no column.
        let stage = CorpusRow::of(
            RecordKind::Stage,
            vec!["/space".into(), "doing".into()],
            vec![],
        );
        assert!(
            stage.record_id().is_ok(),
            "… while a `stage` row needs no column"
        );
    }

    /// A sealed record round-trips through [`crypto::open`] under the SAME AAD — the
    /// claim that matters: what went out is what a reader holding the key and the
    #[test]
    fn a_sealed_record_round_trips_under_its_own_aad() {
        let key = test_key();
        let row = message_row();
        let record_id = row.record_id().expect("the id builds");
        let blob = row.seal(USER, &key).expect("the seal works");

        // The nonce is the blob's own head: `crypto::seal` returns
        // `ciphertext ‖ tag` and the caller carries the nonce, so a reader
        // reassembles it exactly this way.
        let (head, rest) = blob.split_at(crypto::NONCE_SIZE);
        let _nonce: &[u8; crypto::NONCE_SIZE] = head.try_into().expect("twelve bytes");
        assert_eq!(
            blob.len(),
            crypto::MIN_BLOB_LENGTH + rest.len() - crypto::TAG_SIZE,
            "nonce(12) ‖ ciphertext ‖ tag(16), and the figure is DERIVED rather than \
             restated"
        );

        let opened = open_payload(USER, &record_id, &key, &blob).expect("it opens");
        assert_eq!(opened.kind, RecordKind::Message);
        assert_eq!(opened.version, PAYLOAD_SCHEMA_VERSION);
        assert_eq!(
            opened.row,
            serde_json::json!({
                "id": 42,
                "session_id": "arch_0d9f",
                "kind": "user",
                "message_key": "k:1",
                "payload_json": "{\"body\":\"hi\"}",
                "created_at": 1700000000000i64,
            }),
            "EVERY column is inside the envelope, in DDL order"
        );

        // … and a one-byte-changed record id does not open it, because the id is IN the
        // AAD — the same property lever's `wire_vector_test.go` pins.
        let wrong = format!("{record_id}x");
        assert!(matches!(
            open_payload(USER, &wrong, &key, &blob),
            Err(SealError::Crypto(VaultError::Unopenable))
        ));
        // … and neither does a different user, for the same reason.
        assert!(matches!(
            open_payload("somebody-else", &record_id, &key, &blob),
            Err(SealError::Crypto(VaultError::Unopenable))
        ));
    }

    /// ⚠ THE ONE-HUNDRED-RECORD NONCE PIN. A reused nonce under one key is a
    /// catastrophic GCM failure — it leaks the authentication key — and NOTHING else
    /// in this build would notice: every seal succeeds either way, and the corpus is
    #[test]
    fn one_hundred_records_never_share_a_nonce() {
        let key = test_key();
        let mut nonces: HashSet<[u8; crypto::NONCE_SIZE]> = HashSet::new();
        for index in 0..100 {
            let mut cells = vec![
                ("id".to_string(), serde_json::json!(index)),
                ("session_id".to_string(), serde_json::json!("arch_0d9f")),
                ("kind".to_string(), serde_json::json!("user")),
                (
                    "message_key".to_string(),
                    serde_json::json!(format!("k{index}")),
                ),
                ("payload_json".to_string(), serde_json::json!("{}")),
                ("created_at".to_string(), serde_json::json!(0i64)),
            ];
            let row = CorpusRow::of(
                RecordKind::Message,
                vec!["user".into(), format!("k{index}")],
                std::mem::take(&mut cells),
            );
            let blob = row.seal(USER, &key).expect("the seal works");
            let head: &[u8; crypto::NONCE_SIZE] =
                blob[..crypto::NONCE_SIZE].try_into().expect("twelve bytes");
            assert!(
                nonces.insert(*head),
                "record {index} reused a nonce — two GCM messages under one key and one IV \
                 leak the authentication key"
            );
        }
        assert_eq!(nonces.len(), 100, "100 records, 100 distinct nonces");
    }

    // ── the batcher ───────────────────────────────────────────────────────────

    /// THE BYTE BOUND FLUSHES BEFORE THE COUNT BOUND, which is the whole of the
    /// batcher, and the fixture is built so the two bounds are distinguishable: three
    /// records that together cross the budget flush as TWO pushes of one record each,
    #[test]
    fn iterations_are_read_from_kdf_params_and_never_hardcoded() {
        assert_ne!(
            crypto::DEFAULT_ITERATIONS,
            4242,
            "the fixture's count differs from the shipped one, or the test proves nothing"
        );
        assert_eq!(
            iterations_of(r#"{"iterations":600000}"#).expect("a v1 row reads"),
            600_000
        );
        assert_eq!(
            iterations_of(r#"{"iterations":4242}"#).expect("a re-measured row reads"),
            4242,
            "the count is the ROW'S, not 600 000"
        );
        assert_eq!(
            iterations_of(r#"{"iterations":1,"salt":"ignored"}"#).expect("extra keys are ignored"),
            1
        );
        for bad in [
            "{}",
            r#"{"iterations":"600000"}"#,
            "not json",
            r#"{"iterations":0}"#,
        ] {
            assert!(
                iterations_of(bad).is_err(),
                "{bad} carries no usable count and must be refused, because \
                 `derive_vault_key` would otherwise answer a key from nothing"
            );
        }
    }

    /// THE VAULT WRITE'S REQUIRED KEYS, from the request side: `kdf_salt` travels
    /// beside the wrapped key, and `kdf_version` OMITS ITS KEY rather than sending a
    #[test]
    fn the_vault_write_carries_its_salt_and_omits_the_version_key() {
        let inputs = VaultInputs {
            iterations: 4242,
            kdf_version: SUPPORTED_KDF_VERSION,
            salt: vec![7u8; 16],
            has_wrapped_key: false,
        };
        let raw = serde_json::to_value(vault_put_request(&inputs, b"wrapped-material"))
            .expect("the body serialises");
        assert_eq!(
            raw.get("kdf_salt").and_then(serde_json::Value::as_str),
            Some(
                base64::engine::general_purpose::STANDARD
                    .encode([7u8; 16])
                    .as_str()
            ),
            "the salt is REQUIRED beside the wrapped key: a wrap stored without it \
             succeeds at write time and fails later on every device as 'wrong password'"
        );
        assert!(
            raw.get("kdf_version").is_none(),
            "`kdf_version` must be ABSENT, not null — serde's default would send `null`, \
             lever decodes that into a `*int16` ZERO and answers 400"
        );
        assert_eq!(
            raw.get("kdf_params").and_then(serde_json::Value::as_str),
            Some(r#"{"iterations":4242}"#),
            "the count travels as the row's own"
        );
        assert_eq!(
            raw.get("wrapped_key").and_then(serde_json::Value::as_str),
            Some(
                base64::engine::general_purpose::STANDARD
                    .encode("wrapped-material")
                    .as_str()
            ),
            "and the blob is base64 STANDARD, the alphabet lever decodes with"
        );
    }

    // ── the reader ────────────────────────────────────────────────────────────

    /// A record whose schema version the reader does not know is REFUSED, not guessed.
    ///
    /// The fixture is sealed under a version byte this build does not write, and the
    /// refusal is [`SealError::UnknownSchemaVersion`] carrying the version it saw —
    /// never a fallback to [`PAYLOAD_SCHEMA_VERSION`], because guessing is what turns a
    /// format change into silent data loss (ADR 0147 §3).
    #[test]
    fn a_record_at_an_unknown_schema_version_is_refused_and_not_guessed() {
        assert_ne!(
            99u8, PAYLOAD_SCHEMA_VERSION,
            "the fixture's version is not this build's, or the test proves nothing"
        );
        let key = test_key();
        let envelope = serde_json::json!({
            "v": 99, "kind": "message", "session_id": USER,
            "row": {"id": 1, "session_id": "arch_0d9f", "kind": "user", "message_key": "k"},
        });
        let record_id = "session\u{1}\u{1}arch_0d9f".to_string();
        let aad = crypto::build_record_aad(USER, &record_id);
        let nonce = fresh_nonce();
        let blob = crypto::seal(
            &key,
            &nonce,
            &aad,
            &serde_json::to_vec(&envelope).expect("the fixture serialises"),
        )
        .expect("the fixture seals");

        match open_payload(USER, &record_id, &key, &blob) {
            Err(SealError::UnknownSchemaVersion(seen)) => {
                assert_eq!(seen, 99, "the refusal names the version it saw")
            }
            other => panic!("expected UnknownSchemaVersion(99), got {other:?}"),
        }

        // … and the SAME blob at this build's version opens, so the refusal above is
        // the version check and not the fixture being unreadable.
        let known = serde_json::json!({
            "v": PAYLOAD_SCHEMA_VERSION, "kind": "message", "session_id": USER,
            "row": {"id": 1},
        });
        let blob = crypto::seal(
            &key,
            &nonce,
            &aad,
            &serde_json::to_vec(&known).expect("it serialises"),
        )
        .expect("it seals");
        assert_eq!(
            open_payload(USER, &record_id, &key, &blob)
                .expect("a known version opens")
                .version,
            PAYLOAD_SCHEMA_VERSION
        );
    }

    // ── the corpus walk ───────────────────────────────────────────────────────
}
