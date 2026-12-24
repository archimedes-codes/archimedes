//! Exact-SPKI TLS verification for the remote Controller.
//!
//! CA-chain, expiry, and hostname checks are intentionally not performed: the
//! certificate is a self-signed container for the pinned key. The leaf SPKI must
//! hash to the exact versioned pin from authenticated Lever discovery, and
//! rustls-webpki must validate the TLS handshake signature with ring's algorithms.

use std::sync::Arc;
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{self, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error, SignatureScheme};

use super::tls_identity::TlsPin;

/// A rustls verifier bound to one target's exact SPKI pin.
#[derive(Debug)]
pub struct PinnedSpkiVerifier {
    pin: TlsPin,
    supported: crypto::WebPkiSupportedAlgorithms,
}

impl PinnedSpkiVerifier {
    /// Build a verifier using the supplied provider's signature algorithms.
    pub fn new(pin: TlsPin, provider: &CryptoProvider) -> Result<Self, String> {
        if !pin.is_supported() {
            return Err("remote: target TLS pin is missing, malformed, or unsupported".to_string());
        }
        Ok(Self {
            pin,
            supported: provider.signature_verification_algorithms,
        })
    }

    /// Build a verifier with the ring provider explicitly selected.
    pub fn with_ring(pin: TlsPin) -> Result<Self, String> {
        Self::new(pin, &crypto::ring::default_provider())
    }

    /// The pinned value this verifier enforces.
    pub fn pin(&self) -> &TlsPin {
        &self.pin
    }

    fn verify_pin(&self, end_entity: &CertificateDer<'_>) -> Result<(), Error> {
        let parsed = rustls::server::ParsedCertificate::try_from(end_entity)
            .map_err(|_| Error::InvalidCertificate(rustls::CertificateError::BadEncoding))?;
        if self.pin.matches(parsed.subject_public_key_info().as_ref()) {
            Ok(())
        } else {
            Err(Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure,
            ))
        }
    }
}

impl ServerCertVerifier for PinnedSpkiVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.verify_pin(end_entity)?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.verify_pin(cert)?;
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.supported)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.verify_pin(cert)?;
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.supported)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.supported.supported_schemes()
    }
}

/// Build a rustls client configuration using only the ring provider.
pub fn pinned_client_config(pin: TlsPin) -> Result<rustls::ClientConfig, String> {
    let provider = Arc::new(crypto::ring::default_provider());
    let verifier = Arc::new(PinnedSpkiVerifier::new(pin, &provider)?);
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| error.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(config)
}

/// Build a hardened HTTPS-only client with no redirects.
pub fn build_pinned_client(
    pin: TlsPin,
    connect_timeout: Duration,
    timeout: Option<Duration>,
) -> Result<reqwest::Client, String> {
    let tls = pinned_client_config(pin)?;
    let mut builder = reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect_timeout);
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    builder
        .build()
        .map_err(|error| format!("remote: could not build pinned HTTPS client: {error}"))
}
