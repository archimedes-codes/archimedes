//! Atomic SHA-256 keyed on-disk attachment blob cache and `MailService`
//! attachment download/eviction methods.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::mail::error::MailError;
use crate::mail::jmap::client::MAX_ATTACHMENT_DOWNLOAD_BYTES;
use crate::mail::service::MailService;
use crate::mail::sync::current_time_ms;
use crate::mail::types::DraftAttachment;

const BYTES_PER_MIB: u64 = 1024 * 1024;

/// Locally cached attachment returned by [`MailService::download_attachment`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedAttachment {
    pub file_path: PathBuf,
    pub bytes: Vec<u8>,
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub(crate) fn sanitize_path_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "_".to_string()
    } else {
        cleaned
    }
}

/// Writes `bytes` to `<dir>/<sha256(blob_id)>.blob` via a unique sibling temp
/// file + atomic rename so concurrent readers never observe partial writes.
pub(crate) async fn write_blob_atomic(
    account_dir: &Path,
    blob_id: &str,
    bytes: &[u8],
) -> Result<PathBuf, MailError> {
    tokio::fs::create_dir_all(account_dir)
        .await
        .map_err(|e| MailError::Io(e.to_string()))?;
    let digest = sha256_hex(blob_id.as_bytes());
    let file_path = account_dir.join(format!("{digest}.blob"));
    let tmp_path = account_dir.join(format!(".{digest}.{}.tmp", uuid::Uuid::new_v4()));
    if let Err(e) = tokio::fs::write(&tmp_path, bytes).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(MailError::Io(e.to_string()));
    }
    if let Err(e) = tokio::fs::rename(&tmp_path, &file_path).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(MailError::Io(e.to_string()));
    }
    Ok(file_path)
}

impl MailService {
    /// Uploads an outgoing attachment blob to the account's mail provider and
    /// returns the `DraftAttachment` metadata for the composer to attach.
    pub async fn upload_attachment(
        &self,
        account_id: &str,
        name: &str,
        mime_type: &str,
        bytes: Vec<u8>,
    ) -> Result<DraftAttachment, MailError> {
        let size = bytes.len() as u64;
        let normalized_name = if name.trim().is_empty() {
            "attachment"
        } else {
            name.trim()
        };
        let normalized_mime = if mime_type.trim().is_empty() {
            "application/octet-stream"
        } else {
            mime_type.trim()
        };
        let blob_id = self
            .provider_for(account_id)
            .await?
            .upload_blob(normalized_mime, bytes)
            .await?;
        Ok(DraftAttachment {
            blob_id,
            name: normalized_name.to_string(),
            mime_type: normalized_mime.to_string(),
            size,
        })
    }

    /// Serves an attachment from the `mail-blobs/` LRU cache or downloads it
    /// (capped at 50 MiB), persisting atomically under `<sha256(blob_id)>.blob`
    /// and evicting older entries above cap while exempting the new blob.
    pub async fn download_attachment(
        &self,
        account_id: &str,
        blob_id: &str,
        name: &str,
    ) -> Result<DownloadedAttachment, MailError> {
        if let Some(record) = self.db().get_blob(account_id, blob_id)? {
            if let Ok(bytes) = tokio::fs::read(&record.file_path).await {
                let ts = self.next_blob_access_ms();
                self.db().touch_blob(
                    account_id,
                    blob_id,
                    &record.file_path,
                    bytes.len() as u64,
                    ts,
                )?;
                return Ok(DownloadedAttachment {
                    file_path: record.file_path,
                    bytes,
                });
            }
        }

        let bytes = self
            .provider_for(account_id)
            .await?
            .download_blob(blob_id, name)
            .await?;
        if bytes.len() > MAX_ATTACHMENT_DOWNLOAD_BYTES {
            return Err(MailError::InvalidInput(
                "attachment exceeds 50 MiB download limit".into(),
            ));
        }
        let account_dir = self.blobs_dir().join(sanitize_path_segment(account_id));
        let file_path = write_blob_atomic(&account_dir, blob_id, &bytes).await?;

        let ts = self.next_blob_access_ms();
        self.db()
            .touch_blob(account_id, blob_id, &file_path, bytes.len() as u64, ts)?;
        for evicted in self.db().evict_blobs_to_cap_excluding(
            self.blob_cache_cap_bytes()?,
            Some((account_id, blob_id)),
        )? {
            let _ = tokio::fs::remove_file(&evicted).await;
        }
        Ok(DownloadedAttachment { file_path, bytes })
    }

    fn blob_cache_cap_bytes(&self) -> Result<u64, MailError> {
        #[cfg(test)]
        if let Some(cap) = self.blob_cache_cap_override {
            return Ok(cap);
        }
        Ok(u64::from(self.db().get_settings()?.blob_cache_mb) * BYTES_PER_MIB)
    }

    fn next_blob_access_ms(&self) -> i64 {
        let now = current_time_ms();
        self.last_blob_access_ms
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |prev| {
                Some(now.max(prev.saturating_add(1)))
            })
            .map(|prev| now.max(prev.saturating_add(1)))
            .unwrap_or(now)
    }
}
