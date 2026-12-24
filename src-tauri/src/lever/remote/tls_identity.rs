//! The Target's self-signed TLS identity and its persisted private key.
//!
//! The LAN surface authenticates a controller twice: TLS proves which key the
//! Target holds, and the existing same-user [`BearerVerifier`] decides whether
//! the controller may use its routes. The key is generated locally with rcgen's
//! ring backend and persisted as PKCS#8. It is never derived from, or replaced
//! by, the lever bearer token.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, URL_SAFE_NO_PAD};
use base64::engine::DecodePaddingMode;
use base64::Engine as _;
use rcgen::{CertificateParams, KeyPair, PublicKeyData};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};

/// The versioned pin's current wire prefix.
pub const TLS_PIN_PREFIX: &str = "sha256:v1:";
/// The exact unpadded base64url payload length of a 32-byte SHA-256 digest.
pub const TLS_PIN_PAYLOAD_LEN: usize = 43;
/// The private-key file name beside the managed lever credential.
pub const TLS_KEY_FILE_NAME: &str = "lever-tls-key.pkcs8";
/// The certificate file name beside the private key. It contains no secret.
pub const TLS_CERT_FILE_NAME: &str = "lever-tls-cert.der";

static NEXT_STAGING_ID: AtomicU64 = AtomicU64::new(1);

/// One Target TLS identity. The private key remains in PKCS#8 form so rustls
/// can load it directly; the certificate is the leaf presented on every TLS
/// connection.
#[derive(Clone)]
pub struct TlsIdentity {
    /// DER-encoded self-signed leaf certificate.
    pub certificate_der: Vec<u8>,
    /// DER-encoded PKCS#8 private key.
    pub private_key_der: Vec<u8>,
    /// DER-encoded X.509 SubjectPublicKeyInfo.
    pub spki_der: Vec<u8>,
}

impl TlsIdentity {
    /// Generate a fresh P-256 keypair and a self-signed leaf certificate.
    ///
    /// A self-signed certificate is used only as a container for the pinned
    /// public key and for rustls's certificate parser. The Controller does not
    /// trust this certificate through a CA, validity period, or hostname check.
    pub fn generate() -> Result<Self, String> {
        let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
            .map_err(|error| format!("generating the Target TLS key failed: {error}"))?;
        let spki_der = key.subject_public_key_info();
        let params = CertificateParams::default();
        let certificate = params
            .self_signed(&key)
            .map_err(|error| format!("signing the Target TLS certificate failed: {error}"))?;
        Ok(Self {
            certificate_der: certificate.der().as_ref().to_vec(),
            private_key_der: key.serialize_der(),
            spki_der,
        })
    }

    /// Load an identity previously persisted by [`load_or_create`].
    ///
    /// A missing key starts a new identity. An unreadable or malformed existing
    /// key is an error rather than a reason to silently rotate the pin.
    pub fn load_or_create(credential_dir: &Path) -> Result<(Self, TlsPin), String> {
        let key_path = credential_dir.join(TLS_KEY_FILE_NAME);
        let cert_path = credential_dir.join(TLS_CERT_FILE_NAME);
        let identity = match std::fs::read(&key_path) {
            Ok(private_key_der) => Self::from_private_key(private_key_der)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let identity = Self::generate()?;
                persist(&key_path, &identity.private_key_der)?;
                // The certificate is public metadata, but it is written by the
                // same private staging convention and published atomically with
                // the key so a reader never observes a half-written pair.
                persist(&cert_path, &identity.certificate_der)?;
                identity
            }
            Err(error) => {
                return Err(format!(
                    "reading the Target TLS private key {} failed: {error}",
                    key_path.display()
                ));
            }
        };
        let pin = TlsPin::new(&identity.spki_der);
        Ok((identity, pin))
    }

    /// Rebuild an identity from its persisted PKCS#8 private key.
    fn from_private_key(private_key_der: Vec<u8>) -> Result<Self, String> {
        let key = KeyPair::try_from(private_key_der.as_slice())
            .map_err(|error| format!("parsing the Target TLS private key failed: {error}"))?;
        let spki_der = key.subject_public_key_info();
        let params = CertificateParams::default();
        let certificate = params
            .self_signed(&key)
            .map_err(|error| format!("rebuilding the Target TLS certificate failed: {error}"))?;
        Ok(Self {
            certificate_der: certificate.der().as_ref().to_vec(),
            private_key_der,
            spki_der,
        })
    }

    /// The rustls certificate chain containing only this Target's leaf.
    pub fn certificate_chain(&self) -> Vec<CertificateDer<'static>> {
        vec![CertificateDer::from(self.certificate_der.clone())]
    }

    /// The rustls private key in PKCS#8 form.
    pub fn private_key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.private_key_der.clone()))
    }

    /// The versioned pin published in the presence beat.
    pub fn pin(&self) -> TlsPin {
        TlsPin::new(&self.spki_der)
    }
}

/// A versioned SHA-256 digest of the DER SubjectPublicKeyInfo.
///
/// The in-memory value is the raw digest, not the JSON spelling. Its serde
/// representation is Lever's exact `sha256:v1:<base64url>` wire format; malformed,
/// non-canonical, wrong-version, wrong-size, and null values are refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsPin {
    /// SHA-256 of the DER SPKI, exactly 32 bytes.
    digest: [u8; 32],
}

impl TlsPin {
    /// Hash one DER SPKI into the current pin version.
    pub fn new(spki_der: &[u8]) -> Self {
        Self {
            digest: Sha256::digest(spki_der).into(),
        }
    }

    /// Parse and validate Lever's versioned wire pin.
    pub fn parse(value: &str) -> Result<Self, String> {
        let payload = value
            .strip_prefix(TLS_PIN_PREFIX)
            .ok_or_else(|| "remote: TLS pin must use sha256:v1:".to_string())?;
        if payload.len() != TLS_PIN_PAYLOAD_LEN {
            return Err("remote: TLS pin payload must be 43 base64url characters".to_string());
        }
        // RequireNoPadding plus strict trailing-bit checking matches Lever's
        // RawURLEncoding.Strict decoder. Re-encoding below also rejects any
        // non-canonical spelling rather than accepting aliases of one digest.
        let config = GeneralPurposeConfig::new()
            .with_encode_padding(false)
            .with_decode_padding_mode(DecodePaddingMode::RequireNone)
            .with_decode_allow_trailing_bits(false);
        let engine = GeneralPurpose::new(&base64::alphabet::URL_SAFE, config);
        let decoded = engine
            .decode(payload)
            .map_err(|_| "remote: TLS pin is not canonical unpadded base64url".to_string())?;
        let digest: [u8; 32] = decoded
            .try_into()
            .map_err(|_| "remote: TLS pin must decode to 32 bytes".to_string())?;
        let encoded = engine.encode(digest);
        if encoded != payload {
            return Err("remote: TLS pin is not canonical base64url".to_string());
        }
        Ok(Self { digest })
    }

    /// Whether this pin is a valid current-version SHA-256 value.
    pub fn is_supported(&self) -> bool {
        self.digest.len() == 32
    }

    /// Whether the presented DER SPKI hashes to this exact pin.
    pub fn matches(&self, spki_der: &[u8]) -> bool {
        let expected = Sha256::digest(spki_der);
        // Constant-time comparison is not needed for a public key digest, but
        // using the same bytes on both sides keeps the comparison exact.
        self.digest.as_slice() == expected.as_slice()
    }

    /// The raw SHA-256 digest, for tests and diagnostics.
    pub fn digest(&self) -> &[u8; 32] {
        &self.digest
    }

    /// Lever's exact wire spelling.
    pub fn to_wire(&self) -> String {
        format!("{TLS_PIN_PREFIX}{}", URL_SAFE_NO_PAD.encode(self.digest))
    }
}

impl serde::Serialize for TlsPin {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_wire())
    }
}

impl<'de> serde::Deserialize<'de> for TlsPin {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).map_err(serde::de::Error::custom)
    }
}

/// Atomically publish private bytes with mode 0600 and a 0700 parent directory.
///
/// The staging file is created with `create_new` and mode 0600 on Unix, so the
/// secret is private from its first byte. Rename publishes either the old or
/// the new complete file, never a prefix.
fn persist(path: &Path, contents: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("TLS key path {} has no parent", path.display()))?;
    create_private_dir(parent)?;
    let id = NEXT_STAGING_ID.fetch_add(1, Ordering::Relaxed);
    let staging = parent.join(format!(
        ".{}.{}.{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id(),
        id
    ));
    let result = (|| -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&staging)?;
        use std::io::Write as _;
        file.write_all(contents)?;
        file.sync_all()?;
        std::fs::rename(&staging, path)
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&staging);
        return Err(format!(
            "atomically persisting the Target TLS file {} failed: {error}",
            path.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(
            |error| {
                format!(
                    "setting the Target TLS file {} mode to 0600 failed: {error}",
                    path.display()
                )
            },
        )?;
    }
    Ok(())
}

fn create_private_dir(path: &Path) -> Result<(), String> {
    let existed = path.is_dir();
    std::fs::create_dir_all(path).map_err(|error| {
        format!(
            "creating the Target TLS key directory {} failed: {error}",
            path.display()
        )
    })?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).map_err(
            |error| {
                format!(
                    "setting the Target TLS key directory {} mode to 0700 failed: {error}",
                    path.display()
                )
            },
        )?;
    }
    #[cfg(not(unix))]
    let _ = existed;
    Ok(())
}

/// The path of the persisted Target private key, for diagnostics and tests.
pub fn key_path(credential_dir: &Path) -> PathBuf {
    credential_dir.join(TLS_KEY_FILE_NAME)
}
