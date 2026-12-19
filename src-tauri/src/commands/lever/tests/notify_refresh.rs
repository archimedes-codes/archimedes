//! THE POST-PAIR NOTIFIER REFRESH: what `lever_pair` does about the `NOTIFIER` slot after
//! it writes a new credential.
//!
//! Attached to `commands/lever.rs` by a `#[path]`, the shape `engine.rs` uses for its own
//! test children: the subject is one wiring claim and the fixtures are the pair command's,
//! so the tests live beside the command rather than inside it.

use super::*;
use crate::commands::lever::tests::pair::{Fixture, TOKEN};

/// ⚠ **THE PAIR HANDS THE HOOK THE DIR IT WROTE, and the hook RUNS — which is the whole
/// of the wiring claim, and the half that does not need a settings document.**
///
/// THE DEFECT THIS PINS, in both directions: `LeverNotifier` HOLDS the `LeverClient` it
/// was built with, and `notify::install` ran ONCE in `lib.rs`'s `.setup()`. So re-pairing
/// from deployment A to B left every later `lever_notify` posting to A until the app was
/// restarted — and the reverse case was worse, because startup on an UNPAIRED device
/// skips the install (`Install::Skipped(NotPaired)`), so after the FIRST-EVER pair the
/// slot stayed EMPTY and every notify answered `lever_not_paired`.
///
/// ⚠ **THE PROOF IS THE HOOK FIRING, and the slot is deliberately NOT asserted here.**
/// `install`'s FIRST gate is `lever.enabled` in `settings.json`, which lives in the CONFIG
/// dir — a process-global directory this suite must not write to, whose flag a sibling
/// case may have turned either way. A slot assertion from this body would make the case a
/// function of that file. The slot itself is pinned in `lever/notify.rs`, where a config
/// dir is a tempdir argument.
#[test]
fn a_pair_runs_the_notifier_hook_after_it_writes_the_credential() {
    let fixture = Fixture::new();
    let owner = "usr_pair_refresh_fixture";

    // THE PAIR, with a hook that RECORDS the credential dir it was reached from instead
    // of installing anything.
    let written = fixture.credential_dir.clone();
    let seen = Arc::new(Mutex::new(None::<std::path::PathBuf>));
    let recorded = Arc::clone(&seen);
    let expected = fixture.credential_dir.clone();
    let outcome = pair_with_credential_dir(
        &fixture.credential_dir,
        "https://lever.example",
        owner,
        &None,
        TOKEN,
        move || *recorded.lock().expect("the recorder is not poisoned") = Some(written.clone()),
    )
    .expect("an owned device pairs");
    assert!(outcome.paired);
    assert_eq!(
        *seen.lock().expect("the recorder is not poisoned"),
        Some(expected),
        "the hook RAN, over the credential dir the pair wrote — a pair that never reached \
             it is the defect: the notifier kept the startup pairing for the life of the process"
    );
}

/// ⚠ **THE PRODUCTION HOOK READS THE DIR IT IS HANDED, and not one component off it** —
/// the shape that shipped once as a doubled `archimedes/` component, where a PAIRED
/// device answered `NotPaired` and no test noticed.
#[test]
fn the_pair_hook_reads_the_credential_dir_it_is_handed_and_not_a_sibling_of_it() {
    let fixture = Fixture::new();
    let owner = "usr_pair_hook_dir_fixture";
    store::save(
        &store::credential_path_in(&fixture.credential_dir),
        &store::LeverCredential {
            base_url: "https://lever.example".to_string(),
            token: TOKEN.to_string(),
            owner_hint: owner.to_string(),
            paired_at: 0,
        },
    )
    .expect("the fixture's credential writes");

    // ⚠ THE GATE'S OWN CONFIG DIR IS AN OWN TEMP DIR WITH THE INTEGRATION TURNED ON, and
    // it is BUILT from `load_settings`' own defaults rather than hand-written — the same
    // shape `lever/notify.rs`'s `ConfigDir` fixture uses. ⚠ NOTHING is written to the
    // process's REAL config dir: that document belongs to whoever runs the suite, and a
    // case that mutated it would be a case that reddens on a sibling's flag.
    let config = tempfile::tempdir().expect("a config dir");
    let config_dir = config.path().join("archimedes");
    std::fs::create_dir_all(&config_dir).expect("the config dir exists");
    let mut settings = crate::config::load_settings(&config_dir);
    settings.lever.enabled = true;
    std::fs::write(
        config_dir.join("settings.json"),
        serde_json::to_string_pretty(&settings).expect("a settings document"),
    )
    .expect("the settings document is written");

    // THE DIR ONE LEVEL UP, which holds no credential: with the gate OPEN the answer has
    // to be `NotPaired` — which proves the hook read the path it was GIVEN rather than a
    // directory it resolved for itself.
    let parent = fixture
        .credential_dir
        .parent()
        .expect("a tempdir has a parent");
    let answer = refresh_notifier_after_pair(parent, &config_dir);
    assert_eq!(
        answer,
        crate::lever::notify::Install::Skipped(crate::lever::notify::SkippedBecause::NotPaired),
        "an empty dir is the UNPAIRED answer, so the hook read the path it was handed and \
             not one component off it: {answer:?}"
    );

    // ⚠ AND THE NON-VACUITY WITNESS: the SAME gate over a dir that DOES hold the
    // credential. If the hook resolved a directory for itself, both answers would be the
    // same, and the assertion above would be measuring nothing. (`Disabled` — what an off
    // gate answers — cannot stand in for either of these.)
    let with_credential = refresh_notifier_after_pair(&fixture.credential_dir, &config_dir);
    assert_ne!(
        with_credential, answer,
        "the dir DECIDES the answer, which is the whole of the claim: {with_credential:?} \
             against {answer:?}"
    );
}
