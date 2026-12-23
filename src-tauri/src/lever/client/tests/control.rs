//! Tests for the `client/control.rs` routes: beat, release, targets, commands,
//! recent commands, and the event stream — driven through a real
//! `wiremock::MockServer`, same instrument as [`super::http`].
//!
//! These tests were split out of [`super::http`] because that child crossed the
//! test-class hard gate (1,000 code lines). The control plane is a cohesive
//! subject — one route family, one set of path constants — so it gets its own
//! child rather than being interleaved with the settings/sync/vault tests.

use wiremock::{MockServer, ResponseTemplate};

use super::super::control::{ControlCommand, ControlTarget, RecentCommand};
use super::super::http::{
    PATH_CONTROL_BEAT, PATH_CONTROL_COMMANDS, PATH_CONTROL_RECENT_COMMANDS, PATH_CONTROL_RELEASE,
    PATH_CONTROL_STREAM, PATH_CONTROL_TARGETS,
};
use super::super::types::LeverError;
use super::support::{client, error_body, header_value, mock, mount, TOKEN};
use super::support::StatusCase;

/// A control beat answers **204** and sends the bearer credential.
#[tokio::test]
async fn a_control_beat_answers_204_and_carries_the_bearer() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_CONTROL_BEAT).respond_with(ResponseTemplate::new(204)),
        &server,
    )
    .await;

    client(&server)
        .control_beat()
        .await
        .expect("a 204 is a beat accepted");

    let requests = server
        .received_requests()
        .await
        .expect("requests were recorded");
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].headers["Authorization"],
        header_value(&format!("Bearer {TOKEN}")),
        "the beat must carry the bearer credential"
    );
}

/// A control beat's taxonomy: 401, 403, 500 and 503 each map to their variant.
#[tokio::test]
async fn a_control_beat_maps_its_error_statuses() {
    let cases: &[StatusCase] = &[
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];
    for (status, predicate) in cases {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_CONTROL_BEAT).respond_with(
                ResponseTemplate::new(*status).set_body_string(error_body("control beat failed")),
            ),
            &server,
        )
        .await;
        let error = client(&server)
            .control_beat()
            .await
            .expect_err("an error status is an error");
        assert!(
            predicate(&error),
            "{status} must map to its variant: {error:?}"
        );
    }
}

/// A control release answers **204**, and its error taxonomy mirrors the beat's.
#[tokio::test]
async fn a_control_release_answers_204_and_maps_401() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_CONTROL_RELEASE).respond_with(ResponseTemplate::new(204)),
        &server,
    )
    .await;
    client(&server)
        .control_release()
        .await
        .expect("a 204 is a release accepted");

    let unauthorized = MockServer::start().await;
    mount(
        mock(&unauthorized, "POST", PATH_CONTROL_RELEASE)
            .respond_with(ResponseTemplate::new(401).set_body_string(error_body("bad credential"))),
        &unauthorized,
    )
    .await;
    let error = client(&unauthorized)
        .control_release()
        .await
        .expect_err("a 401 is an error");
    assert!(
        matches!(error, LeverError::Unauthenticated { .. }),
        "a 401 on release is Unauthenticated: {error:?}"
    );
}

/// `GET /v1/control/targets` answers **200** with a `{"targets":[...]}` body.
#[tokio::test]
async fn control_targets_reads_the_targets_array() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_CONTROL_TARGETS).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "targets": [
                    { "id": "sess_1", "label": "Coding session" },
                    { "id": "space_9", "label": null }
                ]
            })),
        ),
        &server,
    )
    .await;
    let targets = client(&server)
        .control_targets()
        .await
        .expect("a 200 with targets parses");
    assert_eq!(targets.len(), 2);
    assert_eq!(
        targets[0],
        ControlTarget {
            id: "sess_1".to_string(),
            label: Some("Coding session".to_string()),
        }
    );
    assert!(targets[1].label.is_none(), "a null label reads as None");
}

/// `GET /v1/control/targets` with a body that contradicts its status is a
/// contract disagreement, not an empty list.
#[tokio::test]
async fn control_targets_rejects_a_body_that_contradicts_its_status() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_CONTROL_TARGETS).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "wrong": true })),
        ),
        &server,
    )
    .await;
    let error = client(&server)
        .control_targets()
        .await
        .expect_err("a 200 with no targets is a contract disagreement");
    assert!(
        matches!(error, LeverError::MalformedBody(_)),
        "a 200 with no `targets` is a contract disagreement: {error:?}"
    );
}

/// `POST /v1/control/commands` answers **202** and posts the command body.
#[tokio::test]
async fn control_send_command_answers_202_and_posts_the_command() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "POST", PATH_CONTROL_COMMANDS).respond_with(ResponseTemplate::new(202)),
        &server,
    )
    .await;

    let command = ControlCommand {
        kind: "stop".to_string(),
        target: "sess_1".to_string(),
        payload: serde_json::json!({ "reason": "user" }),
    };
    client(&server)
        .control_send_command(&command)
        .await
        .expect("a 202 is a command accepted");

    let requests = server
        .received_requests()
        .await
        .expect("requests were recorded");
    assert_eq!(requests.len(), 1);
    let body: serde_json::Value =
        serde_json::from_slice(&requests[0].body).expect("a JSON body");
    assert_eq!(body["kind"], "stop");
    assert_eq!(body["target"], "sess_1");
    assert_eq!(body["payload"]["reason"], "user");
}

/// A command's taxonomy: 400, 401, 403, 413, 500 and 503 each map to their variant.
#[tokio::test]
async fn control_send_command_maps_its_error_statuses() {
    let command = ControlCommand {
        kind: "stop".to_string(),
        target: "sess_1".to_string(),
        payload: serde_json::Value::Null,
    };
    let cases: &[StatusCase] = &[
        (400, |e| matches!(e, LeverError::BadRequest { .. })),
        (401, |e| matches!(e, LeverError::Unauthenticated { .. })),
        (403, |e| matches!(e, LeverError::Forbidden { .. })),
        (413, |e| matches!(e, LeverError::TooLarge { .. })),
        (500, |e| matches!(e, LeverError::Internal { .. })),
        (503, |e| matches!(e, LeverError::Unavailable { .. })),
    ];
    for (status, predicate) in cases {
        let server = MockServer::start().await;
        mount(
            mock(&server, "POST", PATH_CONTROL_COMMANDS).respond_with(
                ResponseTemplate::new(*status).set_body_string(error_body("command refused")),
            ),
            &server,
        )
        .await;
        let error = client(&server)
            .control_send_command(&command)
            .await
            .expect_err("an error status is an error");
        assert!(
            predicate(&error),
            "{status} must map to its variant: {error:?}"
        );
    }
}

/// `GET /v1/control/commands/recent` answers **200** with a `{"commands":[...]}` body.
#[tokio::test]
async fn control_recent_commands_reads_the_commands_array() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_CONTROL_RECENT_COMMANDS).respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "commands": [
                    { "kind": "stop", "target": "sess_1", "sent_at": "2026-12-15T09:30:00Z", "accepted": true },
                    { "kind": "steer", "target": "space_9", "sent_at": "2026-12-15T09:31:00Z", "accepted": false }
                ]
            })),
        ),
        &server,
    )
    .await;

    let commands = client(&server)
        .control_recent_commands()
        .await
        .expect("a 200 with a commands array is a row");
    assert_eq!(commands.len(), 2);
    assert_eq!(
        commands[0],
        RecentCommand {
            kind: "stop".to_string(),
            target: "sess_1".to_string(),
            sent_at: "2026-12-15T09:30:00Z".to_string(),
            accepted: true,
        }
    );
    assert!(
        !commands[1].accepted,
        "an unaccepted command reads false, not an error"
    );
}

/// The control stream opens on the streaming client and returns the live response
/// on a **200**; an error status is classified with the body read first.
#[tokio::test]
async fn control_open_stream_returns_the_response_on_200_and_classifies_errors() {
    let server = MockServer::start().await;
    mount(
        mock(&server, "GET", PATH_CONTROL_STREAM).respond_with(
            ResponseTemplate::new(200).set_body_string("data: {\"kind\":\"ping\"}\n\n"),
        ),
        &server,
    )
    .await;
    let response = client(&server)
        .control_open_stream()
        .await
        .expect("a 200 opens the stream");
    assert_eq!(response.status(), reqwest::StatusCode::OK);

    let unauthorized = MockServer::start().await;
    mount(
        mock(&unauthorized, "GET", PATH_CONTROL_STREAM)
            .respond_with(ResponseTemplate::new(401).set_body_string(error_body("bad credential"))),
        &unauthorized,
    )
    .await;
    let error = client(&unauthorized)
        .control_open_stream()
        .await
        .expect_err("a 401 does not open a stream");
    assert!(
        matches!(error, LeverError::Unauthenticated { .. }),
        "a 401 on the stream is Unauthenticated: {error:?}"
    );
}
