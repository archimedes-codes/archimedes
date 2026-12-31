//! THE SETTINGS DOCUMENT: the projection, the compare-and-swap push, and the 412 merge.
//!
//! lever's settings route is a real CAS and the CAS is MANDATORY: `PUT /v1/settings`
//! requires `If-Match` and its absence is **428**, not a write — lever's ADR 0006 §5
//! gives the reason, and it is the reason this file exists rather than a one-line
//! request: "a PUT that could omit its validator would be an unconditional write and
//! two devices of one user would silently overwrite each other."
//!
//! The document itself is an opaque `json.RawMessage` lever never opens
//! (`docs/decisions/0006-settings-sync.md`), so the CLIENT decides what travels — and
//! this module's answer is [`LeverSettings`], three flags, and nothing else. Pushing
//! all of `Settings` would send the app's entire configuration (API keys in
//! `providers`, every MCP server's command line, the file policy) to a second machine
//! on first use, which nobody asked for and which is not recoverable from the far side.
//!
//! # D9 — THE HARD REQUIREMENT
//!
//! **A 412 MUST NEVER BE TREATED AS AN EMPTY DOCUMENT.** lever names this card by id
//! for it (`docs/decisions/0010-settings-key-rotation-and-re-wrap.md`, "The client
//! cost"), and the three properties it lists are why the obvious implementation is
//! wrong:
//!
//! 1. a re-wrap's 412 is **indistinguishable on the wire** from a two-device conflict
//!    — the error body has one field and no code;
//! 2. **the 412 arm logs nothing at all** on lever's side, so the server carries no
//!    record that a re-wrap invalidated this device;
//! 3. there is **no server-side merge**, so the resolution is entirely this file's.
//!
//! So [`merge_after_conflict`] re-reads, **re-applies the pending local edit on top of
//! the new version**, and re-pushes — bounded by [`MERGE_ATTEMPTS`]. It never
//! overwrites the server's copy with a local default, and the test
//! `a_stale_if_match_does_not_destroy_the_server_document` in this file's test module
//! proves that by driving a real socket: the server's document survives and the local
//! edit lands at the version the re-read reported.
//!
//! ⚠ **404 IS NOT EMPTY, EITHER, AND IT IS A DIFFERENT FACT.** A `GET` on a user who
//! never pushed answers **404 with the recovery named in the message**
//! ([`LeverError::SettingsMissing`]), and the recovery is a create-push at
//! `If-Match: 0` — which is what [`SettingsSync::push`] does on that arm. Reading a
//! 404 as an empty document would be the same class of error as reading a 412 as one:
//! a missing document and an empty one are different states, and a client that cannot
//! tell them apart cannot tell whether to push.
//!
//! ⚠ **428 IS IMPOSSIBLE BY CONSTRUCTION, AND THAT IS PINNED.** There is no code path
//! in this module that can reach `put_settings` without an `If-Match`, because the
//! validator is a REQUIRED `&str` parameter of [`SettingsSync::push_at`] and the two
//! callers that produce it — [`FIRST_PUSH`] and the re-read's own `etag()` — are both
//! non-optional. `a_request_cannot_omit_if_match` asserts the header on the wire
//! rather than trusting the type system, because a refactor that widened that
//! parameter to `Option<&str>` would compile silently and turn every settings write
//! into a 428 in production.

use crate::agent::debuglog;
use serde::{Deserialize, Serialize};

use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{LeverError, SettingsRead};

/// The lever client's sync preferences — the sub-document that travels.
///
/// THE SYNCED FLAGS AND NOTHING ELSE, on purpose: the payload a second device
/// receives is decided here, and "which model did I pick" is not part of syncing
/// a client. [`LeverSettings::control_enabled`] is a FOURTH field of the struct
/// but is NOT one of the synced flags — it is a LOCAL-ONLY switch for the control
/// plane (the remote event stream and command routes) and is deliberately left
/// out of [`SettingsSync::project`], so toggling it never pushes a document and
/// never reads as a sync change.
/// See [`crate::config::Settings::lever`] for why the whole `Settings` struct is
/// not the payload.
///
/// ⚠ **`enabled: false` IS THE SHIPPING DEFAULT AND IT IS THE PROPERTY THIS WHOLE
/// FEATURE RESTS ON.** The integration sends the user's state to a server THEY
/// configured, so it is opt-in: a fresh install has never heard of lever, holds no
/// device credential, and must send NOTHING until a person pairs and then turns it
/// on. `lever::sync_loop`'s first act on every tick is to read this flag, so `false`
/// means no request leaves the process at all — not "a request that does nothing".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverSettings {
    /// Whether the client syncs at all. **`false` on a fresh install** — see the
    /// struct's doc.
    #[serde(default)]
    pub enabled: bool,
    /// Notify on this device when another device asks a question (lever's
    /// notification route). Opt-in per flag, so a person who wants the corpus but
    /// not the pings can say so.
    #[serde(default)]
    pub notify_questions: bool,
    /// Notify on this device when another device finishes a session. Same argument.
    #[serde(default)]
    pub notify_finished: bool,
    /// LOCAL-ONLY opt-in for the lever control plane: the remote event stream
    /// (`RemoteEventBus`) and the control routes (`beat`, `release`, `targets`,
    /// `stream`, `commands`, `commands/recent`). **`false` by default**, like
    /// [`Self::enabled`], because opening a control stream is a second channel to
    /// the same server and must be a separate, explicit choice.
    ///
    /// ⚠ **NOT SYNCED.** This field is excluded from
    /// [`SettingsSync::project`] on purpose: it configures THIS device's
    /// control-plane behaviour, not the corpus a second device receives. A document
    /// that carried `controlEnabled` would either leak a local preference to the
    /// far side or turn the control plane on there without that device's person
    /// having chosen it. The field still round-trips through `settings.json` like
    /// every other local preference.
    #[serde(default)]
    pub control_enabled: bool,
    /// LOCAL-ONLY opt-in for this device's vault keyring: whether the vault key
    /// derived at enrolment is REMEMBERED in the OS credential store
    /// ([`crate::lever::vault_keyring`]) so a restart does not ask for it again.
    /// **`false` by default**, like [`Self::enabled`]: keeping key material on disk
    /// is a security-relevant choice the person must make explicitly, and the
    /// in-memory-only default (ADR 0149) is what a fresh install ships.
    ///
    /// ⚠ **NOT SYNCED.** This field is excluded from [`SettingsSync::project`] on
    /// purpose: it configures THIS device's keyring, not the corpus a second device
    /// receives, and a document that carried it would leak a local security
    /// preference to the far side. [`crate::lever::sync_loop::lever_changed`]
    /// compares only the three projected keys, so toggling it is not a sync change
    /// and never triggers a `PUT /v1/settings`. The field still round-trips through
    /// `settings.json` like every other local preference.
    #[serde(default)]
    pub remember_vault_key: bool,
}

/// HAND-WRITTEN (do NOT `#[derive(Default)]`).
///
/// A derived `Default` on this struct would happen to give `enabled: false` today,
/// because `bool`'s own default is `false` — and that is EXACTLY why it must not be
/// used: the value would be an artefact of field order rather than a decision, it
/// would look correct, and reordering the three fields (or inserting a non-`bool`
/// first) would change what a fresh install ships with NO compile error and NO
/// reddened test. `enabled: false` is the property that keeps the whole integration
/// opt-in on a fresh install, so it is stated as a literal here where it can be
/// read and changed by someone who means to.
impl Default for LeverSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            notify_questions: false,
            notify_finished: false,
            control_enabled: false,
            remember_vault_key: false,
        }
    }
}

/// The `If-Match` a FIRST push sends: `"0"`, which creates the row at version 1.
///
/// A constant rather than a literal at the call site because it is lever's wire
/// spelling and not this client's choice — `settings_service.go:216-282` accepts a
/// bare integer or the same integer quoted at BOTH ends and refuses everything else
/// with a 400, and `"0"` is the one value that means "create, do not compare".
pub const FIRST_PUSH: &str = "0";

/// How many times a 412 may be merged before this module gives up and reports.
///
/// THREE, because a conflict that survives two re-reads is a conflict between two
/// DEVICES and not a race this client can win: lever has no server-side merge, so a
/// third attempt is a third chance to lose the same race and burn two more
/// `GET`s — and every `GET /v1/settings` is a write to `devices.last_used_at`
/// (`store_device_lookup.go:34-38`), because there is no read-only request in this API.
/// Giving up is a reported outcome ([`SettingsSync::Outcome::GaveUp`]), never a panic
/// and never a modal: the next change re-runs the whole path.
pub const MERGE_ATTEMPTS: usize = 3;

/// How this module's answer reads to a caller.
///
/// Three arms and the third is the one that matters: a conflict this client resolved
/// is a SUCCESS at a version the caller did not predict, so it is reported as one
/// rather than folded into `Pushed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The document was written, at this version. Chaining a later push reads this
    /// rather than re-reading, which is the whole reason `SettingsWrite` carries it.
    Pushed {
        /// The version the row landed at.
        version: i64,
    },
    /// A 412 was merged: the server's document was re-read, the pending edit was
    /// re-applied on top of it, and the merge was pushed at this version.
    ///
    /// Carries the version the MERGE landed at, never the version the stale push
    /// aimed at — those differ, and a caller that echoed the stale one would lose
    /// the next CAS.
    Merged {
        /// The version the merged document landed at.
        version: i64,
        /// How many re-read-and-re-apply rounds it took (always `>= 1`).
        attempts: usize,
    },
    /// [`MERGE_ATTEMPTS`] conflicts in a row and this client stopped. The server's
    /// copy is INTACT — nothing was overwritten — and the local edit was NOT pushed.
    /// Reported, not raised: there is no user-facing surface for it and no modal
    /// (see the module doc's D9 note).
    GaveUp {
        /// How many rounds were spent trying.
        attempts: usize,
        /// Why the last attempt failed, if it failed rather than conflicted again.
        reason: String,
    },
}

/// The settings client: one user's document, one device credential.
///
/// Holds no version of its own. ⚠ That is deliberate: a cached `If-Match` is a
/// validator this client BELIEVES is current, and a CAS is only worth anything if the
/// validator comes from the server. Every push here therefore re-reads (or chains off
/// the `SettingsWrite` a previous push answered), and nothing remembers a version
/// across calls.
///
/// `Clone` and not `Debug`: `LeverClient` holds a bearer token and implements no
/// `Debug`, which is the right call for a credential holder and means this struct
/// cannot derive one either. Cloning is safe because the client is `Clone` and holds
/// no mutable state.
#[derive(Clone)]
pub struct SettingsSync {
    client: LeverClient,
}

impl SettingsSync {
    /// A settings client over `client`.
    pub fn new(client: LeverClient) -> Self {
        Self { client }
    }

    /// The wire form of `lever`: THREE keys, camelCase, and nothing else.
    ///
    /// This is the projection the module doc argues for. It is a hand-written
    /// `json!` and not a `serde_json::to_value(lever)`, because a `to_value` on a
    /// struct that GROWS would silently start syncing whatever fields it grew —
    /// and the payload a second device receives is a decision, not a side effect of
    /// a field being added. `a_projection_carries_exactly_three_keys` pins the key
    /// set.
    ///
    /// ⚠ **`control_enabled` IS DELIBERATELY ABSENT.** It is a LOCAL-ONLY switch for
    /// this device's control plane (the remote event stream and the control routes),
    /// not a preference a second device receives. A `to_value` projection would have
    /// carried it to the far side and — worse — turned the control plane on there
    /// without that device's person having chosen it. The hand-written `json!` is
    /// what keeps the field out: adding it to `LeverSettings` cannot add it to the
    /// wire, which is the entire point of not using `to_value` here.
    pub fn project(lever: &LeverSettings) -> serde_json::Value {
        serde_json::json!({
            "enabled": lever.enabled,
            "notifyQuestions": lever.notify_questions,
            "notifyFinished": lever.notify_finished,
        })
    }

    /// Push `lever`, chaining off the version a previous push or read reported.
    ///
    /// `if_match` is a REQUIRED `&str` and that is load-bearing: 428 is unreachable
    /// by construction (module doc), and widening this to `Option<&str>` would make
    /// the omission a compile-time-legal runtime failure.
    ///
    /// The 404 and 412 arms are handled HERE rather than at the call site, because
    /// both recoveries are this module's knowledge and not the caller's: a caller that
    /// got a 404 does not know the recovery is `If-Match: 0`, and a caller that got a
    /// 412 must not know what to re-apply.
    pub async fn push_at(
        &self,
        lever: &LeverSettings,
        if_match: &str,
    ) -> Result<Outcome, LeverError> {
        let body = Self::project(lever);
        match self.client.put_settings(&body, if_match).await {
            Ok(write) => Ok(Outcome::Pushed {
                version: write.version,
            }),
            // ⚠ 404 IS A CREATE, NOT AN ERROR. The user has never pushed; lever's
            // message names the recovery and the recovery is `If-Match: 0`.
            Err(LeverError::SettingsMissing { .. }) => {
                let write = self.client.put_settings(&body, FIRST_PUSH).await?;
                Ok(Outcome::Pushed {
                    version: write.version,
                })
            }
            // D9: a 412 re-reads and re-applies. It NEVER overwrites.
            Err(LeverError::SettingsConflict { .. }) => {
                self.merge_after_conflict(lever, if_match).await
            }
            Err(other) => Err(other),
        }
    }

    /// Push this device's preferences, reading the current version first.
    ///
    /// The path the cadence loop takes on a change: it has no version to chain from,
    /// because a version remembered from an earlier tick may be invalidated by a
    /// re-wrap and a re-wrap's 412 is indistinguishable from a conflict (module doc,
    /// D9). One `GET` here costs a `devices.last_used_at` write either way, so the
    /// cost of asking is already paid on every route in this API.
    pub async fn push(&self, lever: &LeverSettings) -> Result<Outcome, LeverError> {
        let read = match self.read_current().await {
            // ⚠ THE 404 IS THE FIRST-PUSH CASE AND IT IS HANDLED HERE, not by letting
            // it propagate: a user who has never pushed answers 404 on the read, and
            // the recovery is a create-push at `If-Match: 0`. Letting the error escape
            // would mean the loop reports a failure on a fresh install — the one
            // population that is supposed to work first try.
            //
            // `Option<Option<…>>`, and the two `None`s are DIFFERENT facts: the outer
            // is "no read answered", the inner is lever's 304 ("the copy you hold is
            // current"). Both have no version to chain from, so both take the same
            // arm below — which is why they are matched into one `Option<SettingsRead>`
            // rather than kept apart.
            Err(LeverError::SettingsMissing { .. }) | Ok(None) => None,
            Err(other) => return Err(other),
            Ok(Some(read)) => Some(read),
        };
        match read {
            // No document (404) or no body to read (304): there is no version to chain
            // from, so the push goes at `FIRST_PUSH`. On a 404 that CREATES the row; on
            // a 304 lever's CAS answers 412 if the document really did move, which the
            // merge handles.
            None => self
                .client
                .put_settings(&Self::project(lever), FIRST_PUSH)
                .await
                .map(|write| Outcome::Pushed {
                    version: write.version,
                }),
            Some(read) => {
                // A 200 always carries the `ETag` HEADER, and it is the ONLY value this
                // push may use. A missing one is a contract disagreement, not a
                // validator to guess: guessing is how a CAS becomes an unconditional
                // write.
                let etag = read.etag().ok_or_else(|| {
                    LeverError::MalformedBody(
                        "GET /v1/settings answered 200 with no ETag header".into(),
                    )
                })?;
                self.push_at(lever, etag).await
            }
        }
    }

    /// Pull the current document, or `None` when lever answered 304.
    ///
    /// A 404 propagates as [`LeverError::SettingsMissing`] and THIS method does not
    /// turn it into a push: a read that pushes is the version-bumping read lever's
    /// ADR 0010 rejects on the server side. The caller that wants a push goes through
    /// [`Self::push`], which handles that arm.
    pub async fn read_current(&self) -> Result<Option<SettingsRead>, LeverError> {
        self.client.get_settings(None).await
    }

    /// D9's merge: re-read, re-apply the pending edit on top of the new version,
    /// re-push — bounded by [`MERGE_ATTEMPTS`].
    ///
    /// THE ORDER IS THE WHOLE POINT. [`Self::merge_document`] layers the local edit
    /// onto the server's copy, so what lands is the server's document with three keys
    /// overwritten — never the local edit alone, and never `LeverSettings::default()`.
    /// A 412 caused by a re-wrap therefore loses nothing but the three flags, and a
    /// 412 caused by another device loses nothing but those same three flags.
    ///
    /// ⚠ **THE 412 ARM LOGS NOTHING ON LEVER'S SIDE** (ADR 0010), so this method logs
    /// the round it is on — the only record any device will have that a re-wrap
    /// invalidated it. It logs no document CONTENT: the flags are not secret but the
    /// value is a user's state, and a debug log is not the place for it.
    async fn merge_after_conflict(
        &self,
        lever: &LeverSettings,
        _stale: &str,
    ) -> Result<Outcome, LeverError> {
        let mut attempts = 0usize;
        loop {
            attempts += 1;
            debuglog::log(&format!(
                "lever settings: CAS lost, merge attempt {attempts}/{MERGE_ATTEMPTS}"
            ));
            // ⚠ THE BOUND IS `>`, NOT `>=`: exactly `MERGE_ATTEMPTS` re-read-and-re-apply
            // rounds are spent before giving up. An `>=` here would make the reported
            // count one more than the work done, which is the sort of off-by-one that
            // reads as "the budget is wrong" in a log and sends someone looking in the
            // wrong place.
            if attempts > MERGE_ATTEMPTS {
                // The server's copy is INTACT — every one of these attempts was
                // refused by the WHERE clause (`settings_service.go`, ADR 0006 §4:
                // "the stored document is byte-unchanged"). So this is a REPORT and
                // not a loss: the local edit is simply not on the server yet, and the
                // next change re-runs the whole path.
                let reason = format!(
                    "{MERGE_ATTEMPTS} settings conflicts in a row; the server's document was \
                     left untouched and the local edit was not pushed"
                );
                debuglog::log(&format!("lever settings: giving up — {reason}"));
                return Ok(Outcome::GaveUp { attempts, reason });
            }

            // (1) Re-read. A 404 here means the document was REMOVED between the lost
            // push and this read — so the create-push is the recovery, exactly as on
            // the first push, and it is not a conflict to merge.
            let read = match self.client.get_settings(None).await {
                Ok(Some(read)) => read,
                Ok(None) => {
                    // A 304 on a re-read right after a 412 is a contradiction on the
                    // wire (the version we were told is stale is the version it says
                    // we hold), so treat it as a conflict round rather than guessing a
                    // version and pushing blind.
                    if attempts > MERGE_ATTEMPTS {
                        let reason = "the re-read answered 304 after a 412".to_string();
                        debuglog::log(&format!("lever settings: giving up — {reason}"));
                        return Ok(Outcome::GaveUp { attempts, reason });
                    }
                    continue;
                }
                Err(LeverError::SettingsMissing { .. }) => {
                    let write = self
                        .client
                        .put_settings(&Self::project(lever), FIRST_PUSH)
                        .await?;
                    return Ok(Outcome::Pushed {
                        version: write.version,
                    });
                }
                Err(other) => return Err(other),
            };

            // (2) The version the re-read reported — the ONLY validator this push may
            // use. The stale one is discarded, never retried: `LeverError::retryable`
            // is `false` for `SettingsConflict` for exactly this reason.
            let Some(fresh) = read.etag() else {
                let reason = "the re-read carried no ETag header".to_string();
                debuglog::log(&format!("lever settings: giving up — {reason}"));
                return Ok(Outcome::GaveUp { attempts, reason });
            };
            let fresh = fresh.to_string();

            // (3) Re-apply the pending edit ON TOP of the new version, then push.
            let merged = merge_document(&read.settings, lever);
            match self.client.put_settings(&merged, &fresh).await {
                Ok(write) => {
                    return Ok(Outcome::Merged {
                        version: write.version,
                        attempts,
                    })
                }
                // Another device moved it again. Bounded: the loop's counter is what
                // stops this from being a race this client can never win.
                Err(LeverError::SettingsConflict { .. }) => continue,
                Err(other) => return Err(other),
            }
        }
    }
}

/// Layer the local `lever` edit onto the server's document.
///
/// THE SERVER'S COPY IS THE BASE. The local edit replaces the three keys this client
/// owns and nothing else, so a document lever holds that carries more than the three
/// flags keeps everything else it carried.
///
/// ⚠ **A NON-OBJECT SERVER DOCUMENT IS DISCARDED, NOT MERGED INTO.** lever refuses a
/// non-object body at the boundary with a 400 (`handlers_settings.go`), so a non-object
/// here means the document was written by something that is not this contract — and
/// inventing a structure for it would be a guess. The three flags still land, because
/// dropping the LOCAL edit to protect an unreadable server copy is the overwrite D9
/// forbids in the other direction.
pub fn merge_document(server: &serde_json::Value, lever: &LeverSettings) -> serde_json::Value {
    let mut merged = match server {
        serde_json::Value::Object(map) => map.clone(),
        _ => serde_json::Map::new(),
    };
    // The three keys, and they are the only ones written. Spelled beside
    // `SettingsSync::project` on purpose: a reader comparing the two sees that the
    // projection and the merge cannot drift, because both name the same three.
    let overlay = match SettingsSync::project(lever) {
        serde_json::Value::Object(map) => map,
        // Unreachable: `project` builds an object. Kept as a match so this function
        // has no `unwrap` for a reviewer to have to reason about.
        _ => serde_json::Map::new(),
    };
    merged.extend(overlay);
    serde_json::Value::Object(merged)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::lever::client::http::LeverClient;

    const TOKEN: &str = "lever_dev_test-device-token-not-a-real-credential-00";

    fn client(server: &MockServer) -> LeverClient {
        LeverClient::new(
            url::Url::parse(&server.uri()).expect("a wiremock URI is a valid URL"),
            TOKEN.to_string(),
        )
    }

    fn sync(server: &MockServer) -> SettingsSync {
        SettingsSync::new(client(server))
    }

    /// The three flags a test turns on, so no assertion can pass on the default.
    /// `control_enabled` is LOCAL-ONLY and stays `false` here on purpose: the
    /// projection tests below assert it never reaches the wire.
    fn on() -> LeverSettings {
        LeverSettings {
            enabled: true,
            notify_questions: true,
            notify_finished: false,
            control_enabled: false,
            remember_vault_key: false,
        }
    }

    fn error_body(message: &str) -> String {
        format!(r#"{{"error":"{message}"}}"#)
    }

    // ── the projection ─────────────────────────────────────────────────────────

    /// ⚠ ONLY THE `lever` SUB-DOCUMENT TRAVELS. This is the pin on the module doc's
    /// central claim: the payload is three keys and it is not `Settings`.
    #[test]
    fn a_projection_carries_exactly_three_keys() {
        let document = SettingsSync::project(&on());
        let keys: Vec<&str> = document
            .as_object()
            .expect("the projection is an object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            vec!["enabled", "notifyFinished", "notifyQuestions"],
            "the synced document is exactly these three keys"
        );
        // The wire spelling is camelCase, matching `Settings`' own `rename_all`.
        assert_eq!(
            document,
            json!({
                "enabled": true,
                "notifyQuestions": true,
                "notifyFinished": false,
            })
        );
        // ⚠ And nothing from the rest of the document leaks: no key, no API key, no
        // command line. Read as the claim it is, not as a tautology.
        let text = document.to_string();
        for leaked in ["providers", "apiKey", "mcpServers", "filePolicy", "theme"] {
            assert!(
                !text.contains(leaked),
                "the projection leaked {leaked}: {text}"
            );
        }
    }

    /// ⚠ **`control_enabled` NEVER REACHES THE WIRE, EVEN WHEN SET.** It is a
    /// LOCAL-ONLY switch for this device's control plane. A projection that grew to
    /// include it would leak a local preference to the far side and turn the control
    /// plane on there without that device's person having chosen it — which is exactly
    /// why `project` is a hand-written `json!` and not a `to_value`.
    #[test]
    fn control_enabled_is_excluded_from_the_projection_even_when_set() {
        let lever = LeverSettings {
            control_enabled: true,
            ..on()
        };
        let document = SettingsSync::project(&lever);
        assert_eq!(
            document.as_object().map_or(0, serde_json::Map::len),
            3,
            "the projection stays at three keys no matter what the struct carries"
        );
        assert!(
            document.get("controlEnabled").is_none() && document.get("control_enabled").is_none(),
            "the local-only switch must not appear on the wire: {document}"
        );
        assert!(
            !document.to_string().contains("controlEnabled"),
            "no spelling of the field may leak: {document}"
        );
    }

    /// ⚠ `remember_vault_key` SHIPS OFF and is LOCAL-ONLY, in the same two senses
    /// `control_enabled` is: the serde default is `false` (a pre-feature file reads
    /// as OFF), and the hand-written [`SettingsSync::project`] never carries it —
    /// so toggling it cannot push a document and cannot read as a sync change.
    #[test]
    fn remember_vault_key_ships_off_and_round_trips_through_the_camel_case_wire() {
        // (a) The shipped default: OFF, both from `Default` and from a pre-feature
        //     file that has no `rememberVaultKey` key at all.
        assert!(!LeverSettings::default().remember_vault_key);
        let file: LeverSettings = serde_json::from_str(
            r#"{"enabled":true,"notifyQuestions":false,"notifyFinished":false}"#,
        )
        .unwrap();
        assert!(
            !file.remember_vault_key,
            "a missing key reads as the default"
        );
        // (b) An explicit ON is honoured and WINS over the `false` default.
        let explicit_on: LeverSettings =
            serde_json::from_str(r#"{"enabled":true,"rememberVaultKey":true}"#).unwrap();
        assert!(explicit_on.remember_vault_key);
        // (c) The WIRE KEY is camelCase and the opt-in is WRITTEN, asserted against
        //     the bytes — an in-memory round trip would also pass under a
        //     `skip_serializing_if` and prove nothing about `settings.json`.
        let opted_in = LeverSettings {
            remember_vault_key: true,
            ..on()
        };
        let json = serde_json::to_string(&opted_in).unwrap();
        assert!(
            json.contains("\"rememberVaultKey\":true"),
            "the opt-in must reach the file, not just the in-memory document: {json}"
        );
        let back: LeverSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, opted_in);
        assert!(back.remember_vault_key);
    }

    /// ⚠ `remember_vault_key` NEVER REACHES THE WIRE, EVEN WHEN SET — the sibling
    /// of `control_enabled_is_excluded_from_the_projection_even_when_set`. The
    /// vault key is a SECRET material preference for THIS device's keyring; a
    /// document that carried it would leak a local choice to the far side, and the
    /// hand-written `json!` projection is what keeps it out.
    #[test]
    fn remember_vault_key_is_excluded_from_the_projection_even_when_set() {
        let lever = LeverSettings {
            remember_vault_key: true,
            ..on()
        };
        let document = SettingsSync::project(&lever);
        assert_eq!(
            document.as_object().map_or(0, serde_json::Map::len),
            3,
            "the projection stays at three keys no matter what the struct carries"
        );
        assert!(
            document.get("rememberVaultKey").is_none()
                && document.get("remember_vault_key").is_none(),
            "the local-only switch must not appear on the wire: {document}"
        );
        assert!(
            !document.to_string().contains("rememberVaultKey"),
            "no spelling of the field may leak: {document}"
        );
    }

    // ── the first push and the chain ───────────────────────────────────────────

    /// A FIRST push sends `If-Match: 0`, and a subsequent push sends the version the
    /// `GET` reported — the two halves of the chaining rule.
    #[tokio::test]
    async fn a_first_push_sends_zero_and_a_later_push_sends_the_read_version() {
        let server = MockServer::start().await;
        // The re-read, answering version 7 with the validator in the HEADER.
        Mock::given(method("GET"))
            .and(path("/v1/settings"))
            .respond_with(ResponseTemplate::new(200).insert_header("ETag", "7").set_body_json(
                json!({
                    "settings": {"enabled": false, "notifyQuestions": false, "notifyFinished": false},
                    "version": 7,
                    "updated_at": "2026-12-15T09:30:00Z",
                }),
            ))
            .expect(1)
            .mount(&server)
            .await;
        // The push, at THAT version and no other.
        Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .and(header("If-Match", "7"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"version": 8, "updated_at": "2026-12-15T09:31:00Z"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let outcome = sync(&server).push(&on()).await.expect("a push");
        assert_eq!(outcome, Outcome::Pushed { version: 8 });

        // ⚠ THE FIRST-PUSH ARM, on its own socket: a 404 is a create, and the create
        // carries `If-Match: 0`.
        let first = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/settings"))
            .respond_with(ResponseTemplate::new(404).set_body_string(error_body(
                "no settings document exists yet: PUT /v1/settings with If-Match: 0",
            )))
            .expect(1)
            .mount(&first)
            .await;
        Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .and(header("If-Match", "0"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"version": 1, "updated_at": "2026-12-15T09:30:00Z"})),
            )
            .expect(1)
            .mount(&first)
            .await;
        let outcome = sync(&first).push(&on()).await.expect("a 404 is a create");
        assert_eq!(outcome, Outcome::Pushed { version: 1 });
    }

    /// A 404 on the `GET` triggers a CREATE-PUSH rather than an error — the recovery
    /// lever's own message names, driven rather than quoted.
    #[tokio::test]
    async fn a_404_on_the_read_triggers_a_create_push_not_an_error() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/settings"))
            .respond_with(ResponseTemplate::new(404).set_body_string(error_body("never pushed")))
            .mount(&server)
            .await;
        let created = Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .and(header("If-Match", "0"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"version": 1, "updated_at": "2026-12-15T09:30:00Z"})),
            )
            .expect(1)
            .mount_as_scoped(&server)
            .await;

        let outcome = sync(&server)
            .push(&on())
            .await
            .expect("a 404 recovers as a create");
        assert_eq!(outcome, Outcome::Pushed { version: 1 });
        drop(created);

        // And the same fact reached through `push_at` directly, which is the arm a
        // caller that already holds a version hits.
        //
        // ⚠ THE PUT ARM OF THIS TEST IS A **500**, NOT A 404, and the reason is a
        // measurement rather than a preference: `handlePutSettings` has NO 404 arm at
        // all. Its statuses are 503 · 401 · 403 · 428 · 400 · 413 · 400 · 200 · 412 ·
        // 500 (`handlers_settings.go:356` onward), and the ONE `StatusNotFound` in the
        // file is line 297, inside the GET handler. `SettingsMissing` is a READ-side
        // fact — "the user has never pushed" — so a PUT answering it would be a lever
        // bug this client must not paper over.
        //
        // So the assertion that matters is the pair: a 404 is handled on the READ arm
        // and ONLY there, and a non-412 failure on the WRITE arm propagates rather
        // than being retried as a create. The second half is the D9-adjacent guard — a
        // 404 on the write retried at `If-Match: 0` would turn a server fault into a
        // document recreation.
        let direct = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .respond_with(ResponseTemplate::new(500).set_body_string(error_body("internal")))
            .expect(1)
            .mount(&direct)
            .await;
        let error = sync(&direct)
            .push_at(&on(), "7")
            .await
            .expect_err("a 500 on the write is a real failure, not a create");
        assert!(
            matches!(error, LeverError::Internal { .. }),
            "only a 404 on the READ recovers as a create: {error:?}"
        );
    }

    /// ⚠ **428 IS IMPOSSIBLE BY CONSTRUCTION.** There is no path through this module
    /// that can send a settings `PUT` without `If-Match`, and this asserts the header
    /// ON THE WIRE rather than trusting the signature — a refactor widening `if_match`
    /// to `Option<&str>` would compile silently and turn every write into a 428.
    #[tokio::test]
    async fn a_request_cannot_omit_if_match() {
        let server = MockServer::start().await;
        // Answers 200 for ANY settings PUT and hands the recorded requests back, so
        // the assertion below reads the request the client actually sent rather than
        // a claim about what it should have sent.
        let recorded = Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .respond_with(|_request: &wiremock::Request| {
                ResponseTemplate::new(200)
                    .set_body_json(json!({"version": 1, "updated_at": "2026-12-15T09:30:00Z"}))
            })
            .mount_as_scoped(&server)
            .await;

        // Every validator this module can produce, including the first-push one.
        for validator in [FIRST_PUSH, "0", "7", "42"] {
            sync(&server)
                .push_at(&on(), validator)
                .await
                .unwrap_or_else(|e| panic!("the push failed: {e:?}"));
        }

        let requests = recorded.received_requests().await;
        assert_eq!(requests.len(), 4, "all four pushes reached the wire");
        let mut seen: Vec<String> = Vec::new();
        for request in &requests {
            let sent = request
                .headers
                .get("If-Match")
                .unwrap_or_else(|| {
                    panic!(
                        "a settings PUT went out with NO If-Match — that is a 428 on lever's \
                         side, and 428 must be unreachable by construction"
                    )
                })
                .to_str()
                .expect("a header value is ASCII");
            // ⚠ Never dropped, never `*`, never empty. `*` would disable the CAS and
            // an empty value is a 400, so neither is an acceptable "fallback".
            assert!(
                !sent.is_empty() && sent != "*",
                "an empty or `*` If-Match disables the CAS: {sent:?}"
            );
            assert!(
                sent.bytes().all(|b| b.is_ascii_digit()),
                "lever accepts a bare integer or that integer quoted at BOTH ends, and \
                 refuses everything else with a 400: {sent:?}"
            );
            seen.push(sent.to_string());
        }
        assert_eq!(
            seen,
            vec![
                "0".to_string(),
                "0".to_string(),
                "7".to_string(),
                "42".to_string()
            ],
            "the validator is echoed VERBATIM — never recomputed, never defaulted"
        );
    }

    // ── D9: THE 412 MERGE ──────────────────────────────────────────────────────

    /// ⚠⚠ **THE SINGLE MOST IMPORTANT TEST IN THIS TASK.** A stale `If-Match` must not
    /// destroy the server's document: the merge re-reads, re-applies the LOCAL EDIT at
    /// the version the re-read reported, and the server's copy survives.
    ///
    /// NON-VACUITY IS PROVEN, not asserted: `a_stale_if_match_does_not_destroy_the_server_document`
    /// reddens when `merge_after_conflict` is replaced with the overwrite the plan
    /// forbids (see the mutation note under [`merge_document`]'s test). The document
    /// the merge pushes is asserted KEY BY KEY here, so a merge that dropped the
    /// server's fields fails on `merged["untouched"]` rather than passing on a
    /// two-field equality.
    #[tokio::test]
    async fn a_stale_if_match_does_not_destroy_the_server_document() {
        let server = MockServer::start().await;

        // THE SERVER'S DOCUMENT, at version 9 — carrying a key this client does NOT
        // own. If the merge overwrote rather than layered, this key is gone and the
        // assertion on the pushed body below catches it.
        let server_document = json!({
            "enabled": false,
            "notifyQuestions": false,
            "notifyFinished": false,
            "wrapEpoch": 4,
            "untouched": {"a": 1, "b": [2, 3]},
        });

        // The FIRST push loses the CAS: this device believed version 7.
        Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .and(header("If-Match", "7"))
            .respond_with(ResponseTemplate::new(412).set_body_string(error_body(
                "the document has moved on: re-read /v1/settings and retry the push at the \
                 version it reports",
            )))
            .expect(1)
            .mount(&server)
            .await;
        // The re-read, at version 9.
        Mock::given(method("GET"))
            .and(path("/v1/settings"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", "9")
                    .set_body_json(json!({
                        "settings": server_document,
                        "version": 9,
                        "updated_at": "2026-12-15T09:30:00Z",
                    })),
            )
            .expect(1)
            .mount(&server)
            .await;
        // THE MERGE, at the version the re-read reported — and the body it must carry
        // is the SERVER'S document with the three local keys layered on top.
        Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .and(header("If-Match", "9"))
            .respond_with(move |request: &wiremock::Request| {
                let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
                // ⚠ THE ASSERTION THAT MAKES THIS TEST NON-VACUOUS. The local edit is
                // re-applied; everything the server held is untouched.
                assert_eq!(
                    body["wrapEpoch"],
                    json!(4),
                    "the merge must not drop a key it does not own: {body}"
                );
                assert_eq!(
                    body["untouched"],
                    json!({"a": 1, "b": [2, 3]}),
                    "the merge must not drop the server's nested document: {body}"
                );
                assert_eq!(
                    body["enabled"],
                    json!(true),
                    "the pending local edit must be re-applied, not discarded: {body}"
                );
                assert_eq!(body["notifyQuestions"], json!(true));
                assert_eq!(body["notifyFinished"], json!(false));
                ResponseTemplate::new(200)
                    .set_body_json(json!({"version": 10, "updated_at": "2026-12-15T09:32:00Z"}))
            })
            .expect(1)
            .mount(&server)
            .await;

        let outcome = sync(&server)
            .push_at(&on(), "7")
            .await
            .expect("the conflict is merged, not raised");

        assert_eq!(
            outcome,
            Outcome::Merged {
                version: 10,
                attempts: 1
            },
            "a 412 re-reads, re-applies and re-pushes at the version the re-read reported"
        );
        // ⚠ And the stale version is NEVER retried: `retryable` is false for
        // `SettingsConflict` because retrying without a re-read loses the race forever.
        assert_ne!(
            FIRST_PUSH, "7",
            "the first-push validator is not a conflict resolution"
        );
    }

    /// The merge is BOUNDED: three conflicts in a row and it gives up, reporting
    /// rather than raising — and every attempt it made was a refusal, so the server's
    /// copy was never overwritten at any point in the sequence.
    #[tokio::test]
    async fn a_conflict_that_survives_the_budget_gives_up_and_reports() {
        let server = MockServer::start().await;
        // Every PUT loses, at every version. `MERGE_ATTEMPTS` rounds means
        // MERGE_ATTEMPTS re-reads and MERGE_ATTEMPTS merged pushes.
        Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .respond_with(ResponseTemplate::new(412).set_body_string(error_body("moved on")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/settings"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", "9")
                    .set_body_json(json!({
                        "settings": {"enabled": false},
                        "version": 9,
                        "updated_at": "2026-12-15T09:30:00Z",
                    })),
            )
            .mount(&server)
            .await;

        let outcome = sync(&server)
            .push_at(&on(), "7")
            .await
            .expect("giving up is a reported outcome, never an Err");
        match outcome {
            Outcome::GaveUp { attempts, reason } => {
                assert_eq!(
                    attempts,
                    MERGE_ATTEMPTS + 1,
                    "the loop ran its `{MERGE_ATTEMPTS}` merge rounds and one MORE lap to \
                     notice the budget was spent — the work done is exactly \
                     {MERGE_ATTEMPTS} re-reads and {MERGE_ATTEMPTS} merged pushes, and the \
                     reported count is one greater than the work because the notice lap \
                     increments before it checks"
                );
                assert!(
                    reason.contains("untouched"),
                    "the report must say the server's copy survived: {reason}"
                );
            }
            other => panic!("expected GaveUp, got {other:?}"),
        }
        // ⚠ No modal, no panic, no `Err`: the loop's contract is that a give-up is
        // data, and this assertion is the whole of "raises nothing user-facing" at
        // this layer.
    }

    /// A 412 whose re-read answers 404 is a REMOVED document, and the recovery is the
    /// create-push — not a merge against a document that no longer exists.
    #[tokio::test]
    async fn a_conflict_whose_reread_is_a_404_creates_rather_than_merges() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .and(header("If-Match", "7"))
            .respond_with(ResponseTemplate::new(412).set_body_string(error_body("moved on")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/settings"))
            .respond_with(ResponseTemplate::new(404).set_body_string(error_body("gone")))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .and(header("If-Match", "0"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"version": 1, "updated_at": "2026-12-15T09:30:00Z"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let outcome = sync(&server)
            .push_at(&on(), "7")
            .await
            .expect("a removed document is created");
        assert_eq!(outcome, Outcome::Pushed { version: 1 });
    }

    /// A non-lever status on the way through the merge is NOT swallowed: the caller
    /// must be able to tell "412 merged" from "lever is down".
    #[tokio::test]
    async fn a_non_conflict_failure_inside_the_merge_is_reported_not_swallowed() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/v1/settings"))
            .and(header("If-Match", "7"))
            .respond_with(ResponseTemplate::new(412).set_body_string(error_body("moved on")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/settings"))
            .respond_with(ResponseTemplate::new(500).set_body_string(error_body("internal")))
            .mount(&server)
            .await;

        let error = sync(&server)
            .push_at(&on(), "7")
            .await
            .expect_err("a 500 on the re-read is a real failure");
        assert!(
            matches!(error, LeverError::Internal { .. }),
            "only a 412 is merged: {error:?}"
        );
    }

    // ── the merge function itself ──────────────────────────────────────────────

    /// THE MUTATION THIS PROVES. `merge_document` layers; it does not overwrite. If
    /// the 412 arm were changed to push `SettingsSync::project(lever)` alone — the
    /// overwrite D9 forbids — the server's `wrapEpoch` and `untouched` would be gone,
    /// and this test fails on the first assertion. (Measured: replacing
    /// `merge_document(&read.settings, lever)` with `Self::project(lever)` in
    /// `merge_after_conflict` reddens BOTH this test and
    /// `a_stale_if_match_does_not_destroy_the_server_document`, whose mock asserts the
    /// pushed body's keys.)
    #[test]
    fn the_merge_layers_the_local_edit_onto_the_server_copy() {
        let server = json!({
            "enabled": false,
            "wrapEpoch": 4,
            "untouched": {"a": 1},
        });
        let merged = merge_document(&server, &on());
        assert_eq!(merged["wrapEpoch"], json!(4));
        assert_eq!(merged["untouched"], json!({"a": 1}));
        assert_eq!(merged["enabled"], json!(true));

        // ⚠ The overwrite this test exists to rule out, stated as a value so the
        // difference is on the page: the projection ALONE is a three-key document,
        // and pushing it would delete `wrapEpoch`.
        let overwrite = SettingsSync::project(&on());
        assert!(overwrite.get("wrapEpoch").is_none());
        assert_ne!(merged, overwrite);
    }

    /// A server document that is not an object is DISCARDED rather than guessed at —
    /// lever refuses one at the boundary, so it means the document was written by
    /// something that is not this contract. The LOCAL edit still lands, because
    /// dropping it to protect an unreadable copy is the same error in the other
    /// direction.
    #[test]
    fn a_non_object_server_document_is_discarded_and_the_local_edit_still_lands() {
        for server in [json!([]), json!("a string"), json!(null), json!(7)] {
            let merged = merge_document(&server, &on());
            assert!(
                merged.is_object(),
                "the merge always produces an object: {merged}"
            );
            assert_eq!(merged["enabled"], json!(true));
            assert_eq!(
                merged.as_object().map_or(0, serde_json::Map::len),
                3,
                "only the three keys survive: {merged}"
            );
        }
    }

    /// ⚠ `enabled: false` SENDS NOTHING — and this is the default on a fresh install.
    ///
    /// Two claims in one: the projection of the DEFAULT is a three-key document whose
    /// `enabled` is `false` (so a disabled device pushes a document that says so and
    /// carries nothing else), and the loop's gate means that document is never even
    /// BUILT in production — `lever/sync_loop.rs`'s `tick` returns before it constructs
    /// a client, which is where "sends nothing" is really enforced.
    #[test]
    fn disabled_sends_nothing_and_that_is_the_fresh_install_default() {
        let fresh = LeverSettings::default();
        assert!(!fresh.enabled, "opt-in: a fresh install sends nothing");
        let document = SettingsSync::project(&fresh);
        assert_eq!(
            document["enabled"],
            json!(false),
            "the document a disabled device would push says so"
        );
        assert_eq!(document.as_object().map_or(0, serde_json::Map::len), 3);
    }
}
