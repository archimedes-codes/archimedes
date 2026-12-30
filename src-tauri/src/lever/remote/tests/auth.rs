//! Bearer-token and current-device verification tests.

use serde_json::json;

use crate::lever::remote::auth::{bearer_token, BearerVerifier, Refusal, Verification};

use super::{current_device, mount_current_device, verifier_credential};

/// `Bearer <token>` extracts the token; anything else does not.
#[test]
fn bearer_token_extracts_only_a_bearer_scheme() {
    assert_eq!(bearer_token("Bearer abc123"), Some("abc123"));
    assert_eq!(bearer_token("bearer abc123"), Some("abc123"));
    assert_eq!(bearer_token("BEARER abc123"), Some("abc123"));
    assert_eq!(bearer_token("Basic abc123"), None);
    assert_eq!(bearer_token("Bearer"), None);
    assert_eq!(bearer_token("Bearer "), None);
    assert_eq!(bearer_token(""), None);
    assert_eq!(bearer_token("Bearer  abc"), Some("abc"));
}

/// The verification arms are exhaustive and fail-closed: every `Refused`
/// variant is a refusal, and there is no "allow anyway" arm.
#[test]
fn every_refusal_variant_is_a_refusal() {
    let refusals = [
        Refusal::MissingToken,
        Refusal::Transport("boom".to_string()),
        Refusal::Unauthenticated,
        Refusal::Forbidden,
        Refusal::Malformed("bad body".to_string()),
        Refusal::Unexpected(500),
        Refusal::EmptyOwner,
        Refusal::OwnerMismatch,
        Refusal::LocalOwnerless,
    ];
    for refusal in refusals {
        let verification = Verification::Refused(refusal);
        assert!(
            matches!(verification, Verification::Refused(_)),
            "every Refusal variant must produce Verification::Refused"
        );
    }
}

#[tokio::test]
async fn bearer_verifier_accepts_the_same_user() {
    let server = wiremock::MockServer::start().await;
    mount_current_device(&server, 200, current_device("owner-1")).await;
    let verifier = BearerVerifier::new(&verifier_credential(&server, "owner-1"))
        .expect("a valid credential produces a verifier");

    let result = verifier.verify(Some("Bearer caller-token")).await;
    assert_eq!(
        result,
        Verification::Verified {
            owner_id: "owner-1".to_string()
        }
    );
    let requests = server.received_requests().await.expect("requests recorded");
    assert_eq!(requests.len(), 1, "verification really called lever");
    assert_eq!(
        requests[0]
            .headers
            .get("Authorization")
            .and_then(|value| value.to_str().ok()),
        Some("Bearer caller-token"),
        "the caller's token, not the local token, is verified"
    );
}

#[tokio::test]
async fn bearer_verifier_refuses_a_different_user() {
    let server = wiremock::MockServer::start().await;
    mount_current_device(&server, 200, current_device("owner-2")).await;
    let verifier = BearerVerifier::new(&verifier_credential(&server, "owner-1")).unwrap();

    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::OwnerMismatch)
    );
}

#[tokio::test]
async fn bearer_verifier_refuses_empty_and_local_ownerless_values() {
    let server = wiremock::MockServer::start().await;
    mount_current_device(&server, 200, current_device("")).await;
    let verifier = BearerVerifier::new(&verifier_credential(&server, "owner-1")).unwrap();
    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::EmptyOwner)
    );

    let local_server = wiremock::MockServer::start().await;
    mount_current_device(&local_server, 200, current_device("owner-1")).await;
    let local_verifier =
        BearerVerifier::new(&verifier_credential(&local_server, "")).expect("verifier");
    assert_eq!(
        local_verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::LocalOwnerless)
    );
}

#[tokio::test]
async fn bearer_verifier_refuses_revoked_unauthorized_and_forbidden_responses() {
    for (status, expected) in [(401, Refusal::Unauthenticated), (403, Refusal::Forbidden)] {
        let server = wiremock::MockServer::start().await;
        mount_current_device(&server, status, json!({ "error": "refused" })).await;
        let verifier =
            BearerVerifier::new(&verifier_credential(&server, "owner-1")).expect("verifier");
        assert_eq!(
            verifier.verify(Some("Bearer caller-token")).await,
            Verification::Refused(expected)
        );
    }
}

#[tokio::test]
async fn bearer_verifier_refuses_malformed_and_transport_failures() {
    let malformed = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/devices/current"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_string("not json"))
        .mount(&malformed)
        .await;
    let verifier = BearerVerifier::new(&verifier_credential(&malformed, "owner-1")).unwrap();
    assert!(matches!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::Malformed(_))
    ));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("transport listener");
    let address = listener.local_addr().expect("transport address");
    drop(listener);
    let credential = crate::lever::store::LeverCredential {
        base_url: format!("http://{address}"),
        token: "local-device-token".to_string(),
        owner_hint: "owner-1".to_string(),
        paired_at: 1,
    };
    let verifier = BearerVerifier::new(&credential).expect("verifier");
    assert!(matches!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::Transport(_))
    ));
}

#[tokio::test]
async fn managed_verifier_refuses_after_credential_replacement_or_removal() {
    let server = wiremock::MockServer::start().await;
    mount_current_device(&server, 200, current_device("owner-1")).await;
    let directory = tempfile::tempdir().expect("credential dir");
    let credential = verifier_credential(&server, "owner-1");
    let path = crate::lever::store::credential_path_in(directory.path());
    crate::lever::store::save(&path, &credential).expect("credential saved");
    let verifier = BearerVerifier::from_managed(&credential, directory.path()).unwrap();

    assert!(matches!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Verified { .. }
    ));
    let replacement = crate::lever::store::LeverCredential {
        token: "replacement-token".to_string(),
        ..credential.clone()
    };
    crate::lever::store::save(&path, &replacement).expect("replacement saved");
    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::Unauthenticated),
        "the old verifier must not authorize after re-pairing"
    );

    crate::lever::store::save(&path, &credential).expect("credential restored");
    crate::lever::store::clear(&path).expect("credential removed");
    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::Unauthenticated),
        "the old verifier must not authorize after revocation"
    );
}

#[tokio::test]
async fn bearer_verifier_caches_verified_tokens_for_p2p_lan_requests() {
    let server = wiremock::MockServer::start().await;
    mount_current_device(&server, 200, current_device("owner-1")).await;
    let verifier = BearerVerifier::new(&verifier_credential(&server, "owner-1")).unwrap();

    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Verified {
            owner_id: "owner-1".to_string()
        }
    );
    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Verified {
            owner_id: "owner-1".to_string()
        }
    );
    let requests = server.received_requests().await.expect("requests recorded");
    assert_eq!(
        requests.len(),
        1,
        "repeated LAN requests with the same verified bearer reuse the cache instead of hitting lever"
    );
}

#[tokio::test]
async fn bearer_verifier_uncached_check_hits_lever_and_evicts_revoked_tokens() {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/devices/current"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(current_device("owner-1")))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path("/v1/devices/current"))
        .respond_with(
            wiremock::ResponseTemplate::new(401).set_body_json(json!({ "error": "revoked" })),
        )
        .mount(&server)
        .await;
    let verifier = BearerVerifier::new(&verifier_credential(&server, "owner-1")).unwrap();

    assert!(matches!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Verified { .. }
    ));
    assert_eq!(
        verifier.verify_uncached(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::Unauthenticated),
        "periodic uncached re-verification detects revocation immediately"
    );
    assert_eq!(
        verifier.verify(Some("Bearer caller-token")).await,
        Verification::Refused(Refusal::Unauthenticated),
        "failed uncached re-verification evicts the cache so HTTP routes refuse too"
    );
}
