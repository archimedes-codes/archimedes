//! Pin-codec, identity-persistence, and pinned-TLS security tests.

use std::sync::Arc;
use std::time::Duration;

use super::super::ActiveTargetState;
use super::{
    dummy_credential, loopback_target, serve_test_tls, spawn_test_target, test_tls_listener,
    StdRecorder,
};
use crate::lever::remote::events::{RemoteEventBus, TeeEventSink};
use crate::lever::remote::pinned_client::build_pinned_client;
use crate::lever::remote::tls_identity::{
    TlsIdentity, TlsPin, TLS_CERT_FILE_NAME, TLS_KEY_FILE_NAME,
};

const ZERO_PIN: &str = "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

#[test]
fn pin_wire_codec_is_exact_and_canonical() {
    let pin = TlsPin::parse(ZERO_PIN).expect("Lever's all-zero pin is valid");
    assert_eq!(pin.digest(), &[0; 32]);
    assert_eq!(pin.to_wire(), ZERO_PIN);
    assert_eq!(
        serde_json::to_string(&pin).unwrap(),
        format!("\"{ZERO_PIN}\"")
    );

    let identity = TlsIdentity::generate().expect("identity");
    let generated = identity.pin();
    let wire = generated.to_wire();
    assert!(wire.starts_with("sha256:v1:"));
    assert_eq!(wire.len(), "sha256:v1:".len() + 43);
    assert_eq!(TlsPin::parse(&wire).unwrap(), generated);
    assert!(generated.matches(&identity.spki_der));
    assert!(!generated.matches(b"a different public key"));
}

#[test]
fn pin_wire_codec_rejects_every_non_contract_spelling() {
    let valid = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let cases = [
        "",
        "null",
        "sha512:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "sha256:v2:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "sha256:v1:",
        "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==",
        "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA+",
        "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAB",
        "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA_",
        " sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA ",
    ];
    for value in cases {
        assert!(
            TlsPin::parse(value).is_err(),
            "accepted malformed pin {value:?}"
        );
    }
    // The all-zero payload's last character is canonical only when its unused
    // trailing bits are zero. A non-zero alias must not decode to the same pin.
    assert!(TlsPin::parse(&format!("sha256:v1:{}B", &valid[..42])).is_err());
    assert!(serde_json::from_str::<TlsPin>("null").is_err());
    assert!(serde_json::from_str::<TlsPin>("1").is_err());

    #[derive(serde::Deserialize)]
    struct PinEnvelope {
        #[serde(
            default,
            deserialize_with = "crate::lever::client::control::deserialize_optional_pin"
        )]
        pin: Option<TlsPin>,
    }
    let absent = serde_json::from_str::<PinEnvelope>(r#"{}"#).expect("absent is old lease");
    assert!(absent.pin.is_none());
    let present = serde_json::from_str::<PinEnvelope>(&format!(r#"{{"pin":"{ZERO_PIN}"}}"#))
        .expect("valid pin");
    assert!(present.pin.is_some());
    assert!(serde_json::from_str::<PinEnvelope>(r#"{"pin":null}"#).is_err());
    assert!(serde_json::from_str::<PinEnvelope>(r#"{"pin":"sha256:v1:bad"}"#).is_err());
}

#[test]
fn identity_persists_the_same_pin_and_refuses_a_corrupt_key() {
    let directory = tempfile::tempdir().expect("identity directory");
    let (first, first_pin) = TlsIdentity::load_or_create(directory.path()).expect("first identity");
    let (second, second_pin) = TlsIdentity::load_or_create(directory.path()).expect("reload");
    assert_eq!(first_pin, second_pin);
    assert_eq!(first.private_key_der, second.private_key_der);
    assert_eq!(first.spki_der, second.spki_der);
    assert!(directory.path().join(TLS_KEY_FILE_NAME).is_file());
    assert!(directory.path().join(TLS_CERT_FILE_NAME).is_file());

    std::fs::write(
        directory.path().join(TLS_KEY_FILE_NAME),
        b"not a PKCS#8 key",
    )
    .expect("corrupt key fixture");
    assert!(TlsIdentity::load_or_create(directory.path()).is_err());
}

fn tee() -> (Arc<StdRecorder>, Arc<TeeEventSink>) {
    let recorder = Arc::new(StdRecorder::default());
    let bus = RemoteEventBus::new();
    let tee = Arc::new(TeeEventSink::new(recorder.clone(), bus));
    (recorder, tee)
}

#[tokio::test]
async fn pinned_tls_loopback_connects_and_serves_probe_and_sse() {
    let target = spawn_test_target(vec![], |router| router).await;
    let (_recorder, tee) = tee();
    let state = Arc::new(ActiveTargetState::new());
    state
        .connect(loopback_target(target), dummy_credential(), tee)
        .await
        .expect("the exact pin authenticates the loopback identity");
    assert!(state.is_remote());
    state.disconnect();
}

#[tokio::test]
async fn a_different_identity_pin_is_rejected_before_authorization() {
    let target = spawn_test_target(vec![], |router| router).await;
    let mut summary = loopback_target(target);
    summary.tls_pin = Some(TlsPin::parse(ZERO_PIN).expect("zero pin"));
    let (_recorder, tee) = tee();
    let state = Arc::new(ActiveTargetState::new());
    let error = state
        .connect(summary, dummy_credential(), tee)
        .await
        .expect_err("a different key must not authenticate");
    assert!(
        error.contains("unreachable") || error.contains("TLS") || error.contains("certificate")
    );
    assert!(!state.is_remote());
}

#[tokio::test]
async fn a_missing_pin_and_a_plaintext_peer_are_refused() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("plaintext listener");
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { while let Ok((_stream, _)) = listener.accept().await {} });
    let (_recorder, tee) = tee();
    let state = Arc::new(ActiveTargetState::new());
    let error = state
        .connect(loopback_target(addr), dummy_credential(), tee)
        .await
        .expect_err("a target without a pin cannot be dialed");
    assert!(error.contains("no TLS SPKI pin"));
    assert!(!state.is_remote());
}

#[tokio::test]
async fn a_stalled_tls_peer_does_not_block_the_next_pinned_client() {
    let (listener, config, pin) = test_tls_listener().await;
    let addr = listener.local_addr().expect("listener address");
    let app = axum::Router::new().route(
        "/remote/v1/spaces",
        axum::routing::get(|| async { axum::Json(serde_json::json!([])) }),
    );
    serve_test_tls(listener, config, app);

    // This peer never sends a ClientHello. A correct listener accepts it but
    // performs its handshake in the connection task, not in `accept`.
    let _stalled = tokio::net::TcpStream::connect(addr)
        .await
        .expect("stalled peer connects");
    tokio::time::sleep(Duration::from_millis(50)).await;

    let client = build_pinned_client(pin, Duration::from_secs(1), Some(Duration::from_secs(1)))
        .expect("pinned client");
    let response = tokio::time::timeout(Duration::from_secs(2), async {
        client
            .get(format!("https://{addr}/remote/v1/spaces"))
            .send()
            .await
    })
    .await
    .expect("a stalled handshake must not block the next connection")
    .expect("the valid pinned request succeeds");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
}

#[tokio::test]
async fn plaintext_is_not_accepted_by_a_pinned_client() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("plaintext listener");
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            use tokio::io::AsyncWriteExt as _;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n[]")
                .await;
        }
    });
    let pin = TlsIdentity::generate().expect("identity").pin();
    let client = build_pinned_client(pin, Duration::from_secs(1), Some(Duration::from_secs(1)))
        .expect("pinned client");
    let result = client
        .get(format!("https://{addr}/remote/v1/spaces"))
        .send()
        .await;
    assert!(
        result.is_err(),
        "plaintext must never satisfy a pinned HTTPS request"
    );
}

// Keep the security subject focused on the pin codec, identity persistence, and
// transport behavior; the shared fixture type is exercised by the valid test.
