//! Test-only ADC override seam for `provider_auth::gcloud`, gated behind
//! `#[cfg(any(test, feature = "test-support"))]` so production builds never
//! compile or export process-global endpoint/file override hooks.

use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

/// A process-wide ADC file / token endpoint override, so the `gcloud_adc` arm in
/// `resolve_bearer` and the resolve spine can be driven against a `ScratchDir`
/// fixture and a `wiremock` URL.
///
/// This is the ONLY way the arm path is reachable in a test without either
/// reading the developer's real ADC file or POSTING a user's refresh token to
/// real Google — and it is deliberately a FUNCTION call from Rust test code,
/// never an environment variable: an env-configurable token endpoint would be a
/// route for a hostile environment to exfiltrate the ADC refresh token, which is
/// exactly the secret this flow is careful about.
#[derive(Debug, Clone)]
pub struct TestAdcOverride {
    /// What the flow sees INSTEAD of the real discovery (which is never run while
    /// an override is installed for it — so a test cannot reach the developer's
    /// real ADC file by accident).
    pub adc_file: AdcFileSource,
    /// The token endpoint (a `wiremock` URL). `None` = the real
    /// [`super::TOKEN_ENDPOINT`], which no test ever wants.
    pub token_endpoint: Option<String>,
}

/// Where `token()` takes the ADC file from while a test override is installed.
#[derive(Debug, Clone)]
pub enum AdcFileSource {
    /// Exactly this file — and when it is `None`, "no ADC file exists at all".
    /// This is the default a test should want: the ambient candidates are not
    /// even STAT-ed.
    Explicit(Option<PathBuf>),
    /// Run the real discovery (the `ADC_ENV_VAR` leg, then the home leg). Only
    /// for the tests that pin discovery itself, and ONLY with the env and `HOME`
    /// pointed at scratch dirs under the env lock.
    Discover,
}

/// The guard that puts the override back (restoring on panic too — the
/// `RestoreEnv` discipline).
#[doc(hidden)]
pub struct TestAdcOverrideGuard {
    previous: Option<TestAdcOverride>,
}

impl Drop for TestAdcOverrideGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        *TEST_ADC_OVERRIDE.lock().unwrap_or_else(|p| p.into_inner()) = previous;
    }
}

static TEST_ADC_OVERRIDE: LazyLock<Mutex<Option<TestAdcOverride>>> =
    LazyLock::new(|| Mutex::new(None));

pub(super) fn test_adc_override() -> Option<TestAdcOverride> {
    TEST_ADC_OVERRIDE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

/// (TEST SEAM) Install `override_` until the returned guard drops. Callers must
/// serialize against each other (hold `test_support::ENV_LOCK`) — the override is
/// process-global, exactly like the environment it replaces. Production code has
/// no reason to call this and none does.
#[doc(hidden)]
pub fn set_test_adc_override(override_: TestAdcOverride) -> TestAdcOverrideGuard {
    let mut slot = TEST_ADC_OVERRIDE.lock().unwrap_or_else(|p| p.into_inner());
    let previous = slot.clone();
    *slot = Some(override_);
    TestAdcOverrideGuard { previous }
}
