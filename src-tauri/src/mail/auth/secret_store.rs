//! Credential persistence: OS keyring first, `0600` JSON file as fallback.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::mail::error::MailError;
use crate::mail::types::AuthKind;

const KEYRING_SERVICE: &str = "codes.archimedes.mail";
/// Prefix marking "the keyring itself is unusable here" (vs a per-entry error).
const KEYRING_UNAVAILABLE: &str = "keyring unavailable: ";

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredCredential {
    pub auth_kind: AuthKind,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at_ms: Option<i64>,
    pub client_id: Option<String>,
    pub token_endpoint: Option<String>,
    pub revocation_endpoint: Option<String>,
    #[serde(default)]
    pub resource: Option<String>,
}

impl std::fmt::Debug for StoredCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredCredential")
            .field("auth_kind", &self.auth_kind)
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_at_ms", &self.expires_at_ms)
            .field("client_id", &self.client_id)
            .field("token_endpoint", &self.token_endpoint)
            .field("revocation_endpoint", &self.revocation_endpoint)
            .field("resource", &self.resource)
            .finish()
    }
}

pub trait SecretStore: Send + Sync {
    fn backend_name(&self) -> &'static str;
    fn get(&self, account_id: &str) -> Result<Option<StoredCredential>, MailError>;
    fn set(&self, account_id: &str, cred: &StoredCredential) -> Result<(), MailError>;
    fn delete(&self, account_id: &str) -> Result<(), MailError>;
}

fn storage<E: std::fmt::Display>(e: E) -> MailError {
    MailError::Storage(e.to_string())
}

// ── OS keyring ──────────────────────────────────────────────────────────

pub struct KeyringSecretStore;

impl KeyringSecretStore {
    fn entry(account_id: &str) -> Result<keyring::Entry, MailError> {
        keyring::Entry::new(KEYRING_SERVICE, account_id).map_err(map_keyring)
    }
}

fn map_keyring(e: keyring::Error) -> MailError {
    match e {
        keyring::Error::PlatformFailure(_) | keyring::Error::NoStorageAccess(_) => {
            MailError::Storage(format!("{KEYRING_UNAVAILABLE}{e}"))
        }
        other => storage(other),
    }
}

impl SecretStore for KeyringSecretStore {
    fn backend_name(&self) -> &'static str {
        "os-keyring"
    }

    fn get(&self, account_id: &str) -> Result<Option<StoredCredential>, MailError> {
        match Self::entry(account_id)?.get_password() {
            Ok(json) => serde_json::from_str(&json).map(Some).map_err(storage),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(map_keyring(e)),
        }
    }

    fn set(&self, account_id: &str, cred: &StoredCredential) -> Result<(), MailError> {
        let json = serde_json::to_string(cred).map_err(storage)?;
        Self::entry(account_id)?
            .set_password(&json)
            .map_err(map_keyring)
    }

    fn delete(&self, account_id: &str) -> Result<(), MailError> {
        match Self::entry(account_id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_keyring(e)),
        }
    }
}

// ── 0600 file ───────────────────────────────────────────────────────────

pub struct FileSecretStore {
    path: PathBuf,
    lock: Mutex<()>,
}

impl FileSecretStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
        }
    }

    /// `<data_dir>/archimedes/email-auth.json`.
    pub fn default_path() -> Result<PathBuf, MailError> {
        dirs::data_dir()
            .map(|d| d.join("archimedes").join("email-auth.json"))
            .ok_or_else(|| MailError::Storage("no data directory".into()))
    }

    fn read_map(&self) -> Result<BTreeMap<String, StoredCredential>, MailError> {
        match std::fs::read_to_string(&self.path) {
            Ok(s) if s.trim().is_empty() => Ok(BTreeMap::new()),
            Ok(s) => serde_json::from_str(&s).map_err(storage),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(MailError::Io(e.to_string())),
        }
    }

    fn write_map(&self, map: &BTreeMap<String, StoredCredential>) -> Result<(), MailError> {
        let dir = self.path.parent().unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(dir).map_err(|e| MailError::Io(e.to_string()))?;
        let tmp = dir.join(format!(".email-auth.{}.tmp", uuid::Uuid::new_v4()));
        let json = serde_json::to_vec_pretty(map).map_err(storage)?;
        write_private(&tmp, &json).map_err(|e| MailError::Io(e.to_string()))?;
        std::fs::rename(&tmp, &self.path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            MailError::Io(e.to_string())
        })
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut f = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    f.write_all(bytes)?;
    f.sync_all()
}

impl SecretStore for FileSecretStore {
    fn backend_name(&self) -> &'static str {
        "file-0600"
    }

    fn get(&self, account_id: &str) -> Result<Option<StoredCredential>, MailError> {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        Ok(self.read_map()?.remove(account_id))
    }

    fn set(&self, account_id: &str, cred: &StoredCredential) -> Result<(), MailError> {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut map = self.read_map()?;
        map.insert(account_id.to_string(), cred.clone());
        self.write_map(&map)
    }

    fn delete(&self, account_id: &str) -> Result<(), MailError> {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut map = self.read_map()?;
        if map.remove(account_id).is_some() {
            self.write_map(&map)?;
        }
        Ok(())
    }
}

// ── composite ───────────────────────────────────────────────────────────

/// Keyring first; transparently and stickily falls back to the file store when
/// the keyring reports it is unusable on this machine.
pub struct CompositeSecretStore {
    primary: Arc<dyn SecretStore>,
    fallback: Arc<dyn SecretStore>,
    use_fallback: AtomicBool,
}

impl CompositeSecretStore {
    pub fn new(primary: Arc<dyn SecretStore>, fallback: Arc<dyn SecretStore>) -> Self {
        Self {
            primary,
            fallback,
            use_fallback: AtomicBool::new(false),
        }
    }

    /// The production wiring: OS keyring, then `email-auth.json`.
    pub fn system() -> Result<Self, MailError> {
        Ok(Self::new(
            Arc::new(KeyringSecretStore),
            Arc::new(FileSecretStore::new(FileSecretStore::default_path()?)),
        ))
    }

    fn run<T>(
        &self,
        op: impl Fn(&dyn SecretStore) -> Result<T, MailError>,
    ) -> Result<T, MailError> {
        if !self.use_fallback.load(Ordering::SeqCst) {
            match op(self.primary.as_ref()) {
                Err(MailError::Storage(m)) if m.starts_with(KEYRING_UNAVAILABLE) => {
                    self.use_fallback.store(true, Ordering::SeqCst);
                }
                other => return other,
            }
        }
        op(self.fallback.as_ref())
    }
}

/// Picks the copy to hand back when both stores hold a credential: the one that
/// expires later wins, an unknown expiry (`None`) sorts older than a known one,
/// and two unknowns keep the primary so a working keyring is never silently
/// overridden by a file it has never been reconciled with.
fn prefer_newer(primary: StoredCredential, fallback: StoredCredential) -> StoredCredential {
    let fallback_is_newer = match (fallback.expires_at_ms, primary.expires_at_ms) {
        (Some(f), Some(p)) => f > p,
        (Some(_), None) => true,
        (None, _) => false,
    };
    if fallback_is_newer {
        fallback
    } else {
        primary
    }
}

impl SecretStore for CompositeSecretStore {
    fn backend_name(&self) -> &'static str {
        if self.use_fallback.load(Ordering::SeqCst) {
            self.fallback.backend_name()
        } else {
            self.primary.backend_name()
        }
    }

    fn get(&self, account_id: &str) -> Result<Option<StoredCredential>, MailError> {
        if self.use_fallback.load(Ordering::SeqCst) {
            return self.fallback.get(account_id);
        }
        match self.primary.get(account_id) {
            Ok(Some(primary)) => {
                // The keyring answers, but a write that failed while it was down
                // may have left the NEWER credential in the file. Read both.
                match self.fallback.get(account_id)? {
                    Some(fallback) => Ok(Some(prefer_newer(primary, fallback))),
                    None => Ok(Some(primary)),
                }
            }
            Ok(None) => self.fallback.get(account_id),
            Err(MailError::Storage(m)) if m.starts_with(KEYRING_UNAVAILABLE) => {
                self.use_fallback.store(true, Ordering::SeqCst);
                self.fallback.get(account_id)
            }
            Err(err) => Err(err),
        }
    }

    fn set(&self, account_id: &str, cred: &StoredCredential) -> Result<(), MailError> {
        let res = self.run(|s| s.set(account_id, cred));
        // A write that went to the fallback left the keyring holding the copy we
        // could not update. Nothing reconciles it later, so drop it: leaving it
        // behind means a restart with a healthy keyring reads a revoked token.
        if res.is_ok() && self.use_fallback.load(Ordering::SeqCst) {
            let _ = self.primary.delete(account_id);
        }
        res
    }

    fn delete(&self, account_id: &str) -> Result<(), MailError> {
        let primary_res = if !self.use_fallback.load(Ordering::SeqCst) {
            match self.primary.delete(account_id) {
                Err(MailError::Storage(m)) if m.starts_with(KEYRING_UNAVAILABLE) => {
                    self.use_fallback.store(true, Ordering::SeqCst);
                    Ok(())
                }
                other => other,
            }
        } else {
            Ok(())
        };
        let fallback_res = self.fallback.delete(account_id);
        primary_res.and(fallback_res)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cred(tok: &str) -> StoredCredential {
        StoredCredential {
            auth_kind: AuthKind::OAuth,
            access_token: tok.into(),
            refresh_token: Some("r".into()),
            expires_at_ms: Some(42),
            client_id: Some("cid".into()),
            token_endpoint: Some("https://t".into()),
            revocation_endpoint: None,
            resource: None,
        }
    }

    fn cred_at(tok: &str, expires_at_ms: i64) -> StoredCredential {
        StoredCredential {
            expires_at_ms: Some(expires_at_ms),
            ..cred(tok)
        }
    }

    fn cred_no_expiry(tok: &str) -> StoredCredential {
        StoredCredential {
            expires_at_ms: None,
            ..cred(tok)
        }
    }

    /// A keyring that still ANSWERS reads with whatever it holds but refuses
    /// writes because the service is unusable here — the shape a rotated refresh
    /// token meets in the wild, leaving its entry one rotation behind.
    struct StaleKeyring {
        stale: StoredCredential,
        deleted: AtomicBool,
    }

    impl StaleKeyring {
        fn new(stale: StoredCredential) -> Self {
            Self {
                stale,
                deleted: AtomicBool::new(false),
            }
        }
    }

    impl SecretStore for StaleKeyring {
        fn backend_name(&self) -> &'static str {
            "os-keyring"
        }
        fn get(&self, _: &str) -> Result<Option<StoredCredential>, MailError> {
            Ok(Some(self.stale.clone()))
        }
        fn set(&self, _: &str, _: &StoredCredential) -> Result<(), MailError> {
            Err(MailError::Storage(format!("{KEYRING_UNAVAILABLE}no dbus")))
        }
        fn delete(&self, _: &str) -> Result<(), MailError> {
            self.deleted.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    struct BrokenKeyring;
    impl SecretStore for BrokenKeyring {
        fn backend_name(&self) -> &'static str {
            "os-keyring"
        }
        fn get(&self, _: &str) -> Result<Option<StoredCredential>, MailError> {
            Err(MailError::Storage(format!("{KEYRING_UNAVAILABLE}no dbus")))
        }
        fn set(&self, _: &str, _: &StoredCredential) -> Result<(), MailError> {
            self.get("").map(|_| ())
        }
        fn delete(&self, _: &str) -> Result<(), MailError> {
            self.get("").map(|_| ())
        }
    }

    #[test]
    fn file_store_round_trips_deletes_and_keeps_other_accounts() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = FileSecretStore::new(dir.path().join("nested").join("email-auth.json"));
        assert_eq!(store.get("a").unwrap(), None);
        store.set("a", &cred("one")).unwrap();
        store.set("b", &cred("two")).unwrap();
        assert_eq!(store.get("a").unwrap(), Some(cred("one")));
        store.delete("a").unwrap();
        assert_eq!(store.get("a").unwrap(), None);
        assert_eq!(store.get("b").unwrap(), Some(cred("two")));
        store.delete("missing").unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn file_store_enforces_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("email-auth.json");
        let store = FileSecretStore::new(path.clone());
        store.set("a", &cred("one")).unwrap();
        store.set("a", &cred("two")).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let leftovers = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(leftovers, 1, "temp file must be renamed away");
    }

    #[test]
    fn composite_falls_back_to_file_when_keyring_unavailable() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = Arc::new(FileSecretStore::new(dir.path().join("email-auth.json")));
        let store = CompositeSecretStore::new(Arc::new(BrokenKeyring), file.clone());
        assert_eq!(store.backend_name(), "os-keyring");
        store.set("a", &cred("one")).unwrap();
        assert_eq!(store.backend_name(), "file-0600");
        assert_eq!(store.get("a").unwrap(), Some(cred("one")));
        assert_eq!(file.get("a").unwrap(), Some(cred("one")));
    }

    #[test]
    fn composite_keeps_primary_on_non_availability_errors() {
        struct Failing;
        impl SecretStore for Failing {
            fn backend_name(&self) -> &'static str {
                "os-keyring"
            }
            fn get(&self, _: &str) -> Result<Option<StoredCredential>, MailError> {
                Err(MailError::Storage("corrupt".into()))
            }
            fn set(&self, _: &str, _: &StoredCredential) -> Result<(), MailError> {
                Ok(())
            }
            fn delete(&self, _: &str) -> Result<(), MailError> {
                Ok(())
            }
        }
        let dir = tempfile::TempDir::new().unwrap();
        let file = Arc::new(FileSecretStore::new(dir.path().join("e.json")));
        let store = CompositeSecretStore::new(Arc::new(Failing), file);
        assert!(store.get("a").is_err());
        assert_eq!(store.backend_name(), "os-keyring");
    }

    #[test]
    fn stored_credential_debug_redacts_tokens() {
        let c = StoredCredential {
            auth_kind: AuthKind::OAuth,
            access_token: "super-secret-access".into(),
            refresh_token: Some("super-secret-refresh".into()),
            expires_at_ms: Some(99),
            client_id: Some("cid".into()),
            token_endpoint: Some("https://t".into()),
            revocation_endpoint: None,
            resource: Some("https://api.fastmail.com/jmap/session".into()),
        };
        let dbg = format!("{c:?}");
        assert!(!dbg.contains("super-secret-access"));
        assert!(!dbg.contains("super-secret-refresh"));
        assert!(dbg.contains("[REDACTED]"));
    }

    #[test]
    fn composite_get_falls_back_on_primary_none_and_delete_clears_both() {
        let dir = tempfile::TempDir::new().unwrap();
        let primary = Arc::new(FileSecretStore::new(dir.path().join("primary.json")));
        let fallback = Arc::new(FileSecretStore::new(dir.path().join("fallback.json")));
        fallback.set("acc_fallback", &cred("fb-tok")).unwrap();
        primary.set("acc_both", &cred("prim-tok")).unwrap();
        fallback.set("acc_both", &cred("stale-fb-tok")).unwrap();

        let composite = CompositeSecretStore::new(primary.clone(), fallback.clone());
        assert_eq!(composite.get("acc_fallback").unwrap(), Some(cred("fb-tok")));
        assert_eq!(composite.get("acc_both").unwrap(), Some(cred("prim-tok")));

        composite.delete("acc_both").unwrap();
        assert_eq!(primary.get("acc_both").unwrap(), None);
        assert_eq!(fallback.get("acc_both").unwrap(), None);

        composite.delete("acc_fallback").unwrap();
        assert_eq!(fallback.get("acc_fallback").unwrap(), None);
    }

    /// A refresh token rotated while the keyring was down lands in the fallback
    /// file; the keyring keeps the PRE-ROTATION entry. After a restart — a fresh
    /// composite, `use_fallback` back at `false` — `get` must hand back the NEWER
    /// copy, not the stale keyring one, or the app re-authenticates with a token
    /// the server may already have revoked.
    #[test]
    fn composite_prefers_fallback_credential_written_while_keyring_was_down() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = Arc::new(FileSecretStore::new(dir.path().join("email-auth.json")));
        let stale = Arc::new(StaleKeyring::new(cred_at("old-tok", 10)));

        // Session 1: keyring refuses writes, the rotation lands in the file.
        let first = CompositeSecretStore::new(stale.clone(), file.clone());
        first.set("a", &cred_at("new-tok", 20)).unwrap();
        assert_eq!(file.get("a").unwrap(), Some(cred_at("new-tok", 20)));
        assert_eq!(
            stale.get("a").unwrap().unwrap().access_token,
            "old-tok",
            "the keyring entry survives the failed write"
        );

        // Session 2 (restart): keyring reads answer again. The newer copy wins.
        let restarted = CompositeSecretStore::new(stale.clone(), file.clone());
        assert_eq!(
            restarted.get("a").unwrap(),
            Some(cred_at("new-tok", 20)),
            "restart must not resurrect the pre-rotation credential"
        );
    }

    /// The stale entry must not merely lose the read race — a successful fallback
    /// write removes it, so it cannot outlive the fallback at all.
    #[test]
    fn composite_removes_stale_primary_entry_after_fallback_write() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = Arc::new(FileSecretStore::new(dir.path().join("email-auth.json")));
        let stale = Arc::new(StaleKeyring::new(cred_at("old-tok", 10)));
        let store = CompositeSecretStore::new(stale.clone(), file.clone());

        store.set("a", &cred_at("new-tok", 20)).unwrap();

        assert!(
            stale.deleted.load(Ordering::SeqCst),
            "a fallback write must clear the copy that can no longer be updated"
        );
    }

    /// `expires_at_ms` of `None` sorts OLDER than `Some`, and two `None`s keep the
    /// primary — the tie-break must not silently switch a working keyring over.
    #[test]
    fn composite_read_tie_breaks_expiry_by_none_is_older() {
        let dir = tempfile::TempDir::new().unwrap();
        let primary = Arc::new(FileSecretStore::new(dir.path().join("primary.json")));
        let fallback = Arc::new(FileSecretStore::new(dir.path().join("fallback.json")));

        primary.set("both_none", &cred_no_expiry("prim")).unwrap();
        fallback.set("both_none", &cred_no_expiry("fb")).unwrap();
        primary.set("prim_none", &cred_no_expiry("prim")).unwrap();
        fallback.set("prim_none", &cred_at("fb", 5)).unwrap();
        primary.set("fb_none", &cred_at("prim", 5)).unwrap();
        fallback.set("fb_none", &cred_no_expiry("fb")).unwrap();

        let store = CompositeSecretStore::new(primary, fallback);
        assert_eq!(
            store.get("both_none").unwrap(),
            Some(cred_no_expiry("prim"))
        );
        assert_eq!(store.get("prim_none").unwrap(), Some(cred_at("fb", 5)));
        assert_eq!(store.get("fb_none").unwrap(), Some(cred_at("prim", 5)));
    }
}
