//! Dirty-row sealing for the push path.
//!
//! Live rows and tombstones share the same local-to-portable conversion. Keeping
//! this logic beside the dirty-cell reads avoids growing the already baselined
//! engine while preserving one record-ID/payload construction path.

use crate::lever::crypto::{self, VAULT_KEY_SIZE};
use crate::lever::ids;
use crate::lever::schema::{self, RecordKind};
use crate::storage::{Db, LeverDirtyEntry};

use super::batch::SealedRecord;
use super::dirty_cells::{cells_for, validated_tombstone_parts};
use super::seal::{fresh_nonce, CorpusRow, SealError};
use super::SyncError;

/// The result of reading and sealing one dirty row.
#[derive(Debug)]
pub(super) enum SealOutcome {
    Sealed(SealedRecord),
    RowGone(String),
    SealFailed(String),
}

/// Seal one corpus row after applying the portable Space conversion.
pub(super) fn seal_row(
    db: &Db,
    user_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    row: &CorpusRow,
) -> Result<SealedRecord, SyncError> {
    let portable = db.portable_corpus_row(row)?;
    let record_id = portable.record_id()?;
    Ok(SealedRecord {
        record_id: record_id.clone(),
        payload: portable.seal_under(user_id, vault_key, &record_id)?,
    })
}

/// Read and seal one live dirty row, retaining the marker when the row cannot
/// be read or sealed.
pub(super) fn seal_row_for_push(
    db: &Db,
    page_rows: i64,
    user_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    entry: &LeverDirtyEntry,
) -> SealOutcome {
    let record_id = &entry.record_id;
    let kind = entry.kind;
    let parts = match ids::split_record_id(record_id) {
        Ok(parts) => parts,
        Err(error) => {
            return SealOutcome::SealFailed(format!("the record id is malformed ({error})"));
        }
    };
    let local_parts =
        match db.local_record_parts_for_push(kind, &parts, entry.space_path.as_deref()) {
            Ok(parts) => parts,
            Err(error) => {
                return SealOutcome::SealFailed(format!(
                    "the Space link could not be resolved ({error})"
                ));
            }
        };
    let cells = match cells_for(db, page_rows, kind, &local_parts) {
        Ok(cells) => cells,
        Err(error) => {
            return SealOutcome::SealFailed(format!("the corpus read failed ({error})"));
        }
    };
    let Some(cells) = cells else {
        return SealOutcome::RowGone(
            "the corpus read answered no row for the record id's key".to_string(),
        );
    };
    let row = CorpusRow::of(kind, local_parts.components.clone(), cells);
    match seal_row(db, user_id, vault_key, &row) {
        Ok(sealed) => SealOutcome::Sealed(sealed),
        Err(error) => SealOutcome::SealFailed(format!("the row would not seal ({error})")),
    }
}

/// Seal one dirty tombstone using the same portable conversion as a live row.
pub(super) fn seal_tombstone_for_push(
    db: &Db,
    user_id: &str,
    vault_key: &[u8; VAULT_KEY_SIZE],
    entry: &LeverDirtyEntry,
) -> Result<SealedRecord, SyncError> {
    let record_id = &entry.record_id;
    let kind = entry.kind;
    let parts = validated_tombstone_parts(record_id, kind).map_err(SealError::Id)?;
    let local_parts = db.local_record_parts_for_push(kind, &parts, entry.space_path.as_deref())?;
    let sync_key = {
        let space = match kind {
            RecordKind::Task => Some(local_parts.subject.as_str()),
            RecordKind::Stage | RecordKind::SpaceConfig => {
                local_parts.components.first().map(String::as_str)
            }
            _ => entry.space_path.as_deref(),
        };
        match space {
            Some(space) => db.space_sync_key_for(space)?,
            None => None,
        }
    };
    let wire_parts = db.portable_tombstone_parts(kind, &local_parts, sync_key.as_deref())?;
    let wire_borrowed: Vec<&str> = std::iter::once(wire_parts.subject.as_str())
        .chain(wire_parts.components.iter().map(String::as_str))
        .collect();
    let wire_id = ids::record_id(kind, &wire_borrowed).map_err(SealError::Id)?;
    let plaintext =
        serde_json::to_vec(&schema::tombstone(kind, &wire_borrowed)).map_err(SealError::Json)?;
    let plaintext = if let Some(key) = sync_key {
        let mut envelope: schema::PayloadEnvelope =
            serde_json::from_slice(&plaintext).map_err(SealError::Json)?;
        if let Some(row) = envelope.row.as_object_mut() {
            row.insert("space_sync_key".to_string(), serde_json::Value::String(key));
        }
        serde_json::to_vec(&envelope).map_err(SealError::Json)?
    } else {
        plaintext
    };
    let nonce = fresh_nonce();
    let aad = crypto::build_record_aad(user_id, &wire_id);
    let payload = crypto::seal(vault_key, &nonce, &aad, &plaintext).map_err(SealError::Crypto)?;
    Ok(SealedRecord {
        record_id: wire_id,
        payload,
    })
}
