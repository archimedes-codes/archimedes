//! What a `config-update` push must carry per live session (ADR 0142).
//!
//! `push_config_update` (in `router.rs`) loops every live session and hands each
//! Worker the five live-reload fields. Three of them (file policy, web, agent
//! overrides) are already computed there. This module owns the TWO the frame
//! gained in `fulcrum-harness` 0.12.9 — the tool allowlist and the rendered
//! prompt — because both need per-session derivation that has nothing to do with
//! routing.
//!
//! WHY THIS IS A SEPARATE FILE AND NOT MORE LINES IN `router.rs`: `router.rs` is
//! on `scripts/file-size-baseline.txt` with ZERO headroom, and so are
//! `session/mod.rs`, `chat_session.rs` and `commands/settings.rs`. The size
//! instrument is `grep -vcE '^[[:space:]]*(//|\*|/\*|$)'` — it strips comments
//! and blanks, so a docblock here is FREE, but every statement costs a ledger
//! line that file does not have. Two consequences shape this module:
//!
//!   * It is a CHILD of `session`, so it reads `SessionManager`'s private row map
//!     directly with no visibility widening — the same reach `router.rs` has. That
//!     is what keeps the `router.rs` edit to ONE statement instead of a block.
//!   * The derivation is split into a PURE core ([`values_via`]) that takes the
//!     cwd map, so the tests exercise the real logic without constructing a
//!     `SessionManager` (which needs a `Db`, a config dir and a `WorkerManager`).
//!
//! THE COST RULE, and it is not optional: Settings saves the COMPLETE document on
//! EVERY control change (`SettingsPage.tsx` — "no save button, no dirty state"),
//! so a push runs when the user toggles Appearance or Web search too. The two
//! tenant values are therefore loop-invariant and computed ONCE; the main-session
//! prompt is per-session only because of `cwd`, and `discover_skills` walks the
//! filesystem, so it is memoised per `(cwd, tool-list fingerprint)`. Rendering
//! the prompt per session per save would put a filesystem walk behind every
//! keystroke-commit in Settings.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::agent::harness::{build_main_prompt, tool_specs, PromptContext};
use crate::agent::host_tools::host_tool_specs;
use crate::config::Settings;

use super::chat_session::{build_chat_system_prompt_for, effective_chat_session_tools_for};
use super::scratchpad::build_chat_scratchpad_system_prompt;

/// What one live session is pushed: the tool allowlist and the rendered prompt.
///
/// Both are `Some` on every push — this call site has no partial-pusher, so
/// "leave it alone" is never wanted here. A `None` would mean the Worker keeps
/// what it started with, which is the stale state this change exists to remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PushValues {
    /// The allowlist to push. `None` means ALL tools (the harness convention),
    /// which is what an empty `settings.enabled_tools` expands to.
    pub enabled_tools: Option<Vec<String>>,
    /// The system prompt to push, REPLACING the session's leading one.
    pub system_prompt: String,
}

/// Every live session's push values, reading the cwds from the manager's rows.
///
/// `chat_ids` is the Chat + Chat-Scratchpad set the caller already collected; it
/// decides the tenant branch. A session with no `row.live.cwd` gets no entry —
/// see [`values_via`].
pub(super) fn push_values_for(
    manager: &super::SessionManager,
    settings: &Settings,
    chat_ids: &HashSet<String>,
    ids: &[String],
) -> HashMap<String, PushValues> {
    let cwds: HashMap<String, PathBuf> = {
        let sessions = manager.sessions.lock().unwrap_or_else(|p| p.into_inner());
        sessions
            .iter()
            .filter_map(|(id, row)| row.live.as_ref().map(|l| (id.clone(), l.cwd.clone())))
            .collect()
    };
    values_via(settings, chat_ids, &cwds, ids)
}

/// The pure core: the same derivation, with the cwd map supplied.
///
/// A session absent from `cwds` gets NO entry, so the caller pushes the policy
/// and no prompt for it. That is deliberate: an empty-prompt push would be a
/// transcript record of a prompt the model never received.
fn values_via(
    settings: &Settings,
    chat_ids: &HashSet<String>,
    cwds: &HashMap<String, PathBuf>,
    ids: &[String],
) -> HashMap<String, PushValues> {
    // LOOP-INVARIANT, hoisted out of the per-session loop: every Chat and
    // Scratchpad session shares these two, and `build_chat_system_prompt_for`
    // touches no per-session state.
    let tenant_tools = effective_chat_session_tools_for(&settings.enabled_tools, &settings.chat);
    let tenant_prompt = build_chat_system_prompt_for(&settings.chat);
    // Memo for the MAIN-session prompt: the same cwd renders the same prompt for
    // every session under it, and `discover_skills` walks the filesystem.
    let mut main_cache: HashMap<(PathBuf, String), String> = HashMap::new();

    let mut out = HashMap::with_capacity(ids.len());
    for id in ids {
        if chat_ids.contains(id) {
            out.insert(
                id.clone(),
                PushValues {
                    enabled_tools: Some(tenant_tools.clone()),
                    system_prompt: tenant_prompt.clone(),
                },
            );
            continue;
        }
        // A MAIN coding session. The gate is the SAME rule as the start path: an
        // empty checkbox list means "no opinion" (`None` = all tools), never an
        // empty allowlist — see `Settings::enabled_tools_gate`.
        let enabled_tools = settings.enabled_tools_gate().map(|g| g.to_vec());
        let Some(cwd) = cwds.get(id) else {
            continue;
        };
        let system_prompt = main_prompt(cwd, enabled_tools.as_deref(), &mut main_cache);
        out.insert(
            id.clone(),
            PushValues {
                enabled_tools,
                system_prompt,
            },
        );
    }
    out
}

/// Render a MAIN session's prompt for `cwd`, memoised on (cwd, tool fingerprint).
fn main_prompt(
    cwd: &Path,
    enabled_tools: Option<&[String]>,
    cache: &mut HashMap<(PathBuf, String), String>,
) -> String {
    // The fingerprint IS the allowlist, joined: two saves that changed nothing
    // about the toolset share a key, so an unrelated Settings edit does not
    // re-walk the filesystem for every main session.
    let fingerprint = enabled_tools
        .map(|t| t.join("\u{1}"))
        .unwrap_or_else(|| "\u{0}all".to_string());
    if let Some(hit) = cache.get(&(cwd.to_path_buf(), fingerprint.clone())) {
        return hit.clone();
    }
    let rendered = render_main_prompt(cwd, enabled_tools);
    cache.insert((cwd.to_path_buf(), fingerprint), rendered.clone());
    rendered
}

/// The composition the engine's `(Fresh, None)` start arm performs, mirrored
/// Supervisor-side. `scratchpad.rs`'s `build_scratchpad_system_prompt` does the
/// same `tool_specs() ++ host_tool_specs()` then filter, so this is not a second
/// opinion about what a session's toolset is — it is the same recipe.
fn render_main_prompt(cwd: &Path, enabled_tools: Option<&[String]>) -> String {
    let agent_dir = crate::skills::home_dir()
        .map(|h| h.join(".pi/agent"))
        .unwrap_or_default();
    let skills = crate::skills::discover_skills(Some(cwd));
    let mut specs = tool_specs();
    specs.extend(host_tool_specs());
    // The allowlist filters the COMPOSED set (the harness's own ordering), so a
    // host tool the user switched off is not advertised rather than being
    // advertised-and-dead.
    if let Some(tools) = enabled_tools {
        specs.retain(|spec| tools.iter().any(|name| name == &spec.name));
    }
    build_main_prompt(&PromptContext {
        cwd,
        agent_dir: &agent_dir,
        tools: &specs,
        skills: &skills,
    })
}

/// The Chat-Scratchpad prompt. Exposed so a caller can pick the scratchpad
/// renderer rather than the tenant one; `push_values_for` treats every member of
/// `chat_ids` as a tenant, and the scratchpad distinction is the caller's.
#[allow(dead_code)]
pub(super) fn scratchpad_prompt(settings: &Settings) -> String {
    build_chat_scratchpad_system_prompt(&settings.chat)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn cwds_for(ids: &[&str]) -> HashMap<String, PathBuf> {
        ids.iter()
            .map(|id| (id.to_string(), std::env::temp_dir()))
            .collect()
    }

    /// The tenant allowlist comes from the Chat capabilities, not from a stored
    /// per-row snapshot — which is the whole point of pushing.
    #[test]
    fn a_tenant_session_gets_the_chat_capability_allowlist() {
        let mut settings = Settings::default();
        settings.chat.allow_shell = true;
        let mut chat_ids = HashSet::new();
        chat_ids.insert("chat-1".to_string());

        let values = values_via(
            &settings,
            &chat_ids,
            &cwds_for(&["chat-1"]),
            &ids(&["chat-1"]),
        );
        let pushed = values.get("chat-1").expect("a value for the tenant");
        let tools = pushed.enabled_tools.as_deref().expect("a tenant allowlist");
        assert!(
            tools.iter().any(|t| t == "bash"),
            "allow_shell must reach the live session: {tools:?}"
        );
        assert!(
            !pushed.system_prompt.is_empty(),
            "and a rendered tenant prompt"
        );
    }

    /// An empty global allowlist means ALL tools (`None`), never an empty list.
    /// Getting this backwards would refuse every dispatch on a fresh install.
    #[test]
    fn an_empty_global_allowlist_pushes_none_not_an_empty_list() {
        let settings = Settings::default();
        assert!(settings.enabled_tools.is_empty(), "the fixture's premise");
        let values = values_via(
            &settings,
            &HashSet::new(),
            &cwds_for(&["main-1"]),
            &ids(&["main-1"]),
        );
        let pushed = values.get("main-1").expect("a value for the main session");
        assert_eq!(
            pushed.enabled_tools, None,
            "empty settings means no opinion = ALL tools"
        );
    }

    /// A non-empty global allowlist is pushed verbatim to a main session.
    #[test]
    fn a_global_allowlist_is_pushed_verbatim_to_a_main_session() {
        let settings = Settings {
            enabled_tools: vec!["read".to_string(), "grep".to_string()],
            ..Default::default()
        };
        let values = values_via(
            &settings,
            &HashSet::new(),
            &cwds_for(&["main-1"]),
            &ids(&["main-1"]),
        );
        let pushed = values.get("main-1").expect("a value");
        assert_eq!(
            pushed.enabled_tools.as_deref(),
            Some(&["read".to_string(), "grep".to_string()][..]),
            "the gate's non-empty branch"
        );
    }

    /// A session with no recorded cwd is skipped rather than pushed an empty
    /// prompt — an empty `<tools>`-bearing prompt would record a prompt the model
    /// never received.
    #[test]
    fn a_main_session_without_a_cwd_is_skipped() {
        let settings = Settings::default();
        let values = values_via(
            &settings,
            &HashSet::new(),
            &HashMap::new(),
            &ids(&["ghost"]),
        );
        assert!(
            values.is_empty(),
            "no cwd = nothing to render, nothing pushed"
        );
    }

    /// THE COST PIN. Five sessions sharing one cwd must render the prompt ONCE:
    /// `discover_skills` walks the filesystem and Settings saves on every control
    /// change. Asserted on the cache, which is the mechanism, not on timing.
    #[test]
    fn one_cwd_renders_the_main_prompt_once_for_many_sessions() {
        let mut cache: HashMap<(PathBuf, String), String> = HashMap::new();
        let tools = Some(&["read".to_string()][..]);
        let first = main_prompt(std::env::temp_dir().as_path(), tools, &mut cache);
        assert_eq!(cache.len(), 1, "the first render populated the cache");
        for _ in 0..5 {
            let again = main_prompt(std::env::temp_dir().as_path(), tools, &mut cache);
            assert_eq!(again, first, "the same render comes back");
        }
        assert_eq!(cache.len(), 1, "five sessions, one cwd, ONE cache entry");

        // A DIFFERENT allowlist must not hit the memo — that is what the
        // fingerprint is for.
        let other = main_prompt(
            std::env::temp_dir().as_path(),
            Some(&["grep".to_string()][..]),
            &mut cache,
        );
        assert_ne!(other, first, "a changed toolset re-renders");
        assert_eq!(cache.len(), 2, "and lands beside the first, not over it");
    }
}
