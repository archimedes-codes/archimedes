//! What a `config-update` push must carry per live session (ADR 0142).
//!
//! `push_config_update` (in `router.rs`) loops every live session and hands each
//! Worker the five live-reload fields. Three of them (file policy, web, agent
//! overrides) are already computed there. This module owns the TWO the frame
//! gained in `archimedes-codes-harness` 0.12.9 — the tool allowlist and the rendered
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
use crate::storage::ChatMemoryRow;

// THE COMPOSER'S IMPORT, not `build_chat_system_prompt_for`: the Chat-tenant arm
// below composes the prompt the same way the start path does, so the constant AND
// the digest arrive together. `build_chat_system_prompt_for` is still imported, but
// at TEST scope (see `mod tests` below) — the non-test code no longer calls it,
// because both hoisted prompts moved to the composers in `chat_memory`.
use super::chat_memory::build_chat_scratchpad_system_prompt_with_memory;
use super::chat_memory::build_chat_system_prompt_with_memory;
use super::chat_tools::effective_chat_session_tools_for;
use super::task_assistant::{build_task_assistant_system_prompt, effective_task_assistant_tools};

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
/// THE TENANT MAP IS THE POINT (Greptile #281, the two P1s): `chat_ids` alone
/// decides Chat vs coding, and the OTHER narrowed tenants — Task Assistant and
/// Space Scratchpad — are NOT in `chat_ids`, so a derivation that treated "not
/// Chat" as "main" handed a Task Assistant session the coding toolset and prompt. `tenant_of` classifies from the markers the
/// session's own start path wrote; `read_tenant_ids` collects them in one
/// blocking pass. `async` like `live_chat_session_ids` because the marker reads
/// are blocking SQLite and the caller is already on a tokio worker — a
/// `block_on` inside a runtime panics ("cannot start a runtime from within a
/// runtime"). A session with no `row.live.cwd` gets no entry — see
/// [`values_via`].
pub(super) async fn push_values_for(
    manager: &super::SessionManager,
    settings: &Settings,
    chat_ids: &HashSet<String>,
    ids: &[String],
) -> HashMap<String, PushValues> {
    // The cwd map carries the EXECUTION directory for main sessions
    // (the accepted directory the Worker actually runs at) and the
    // identity directory for narrowed tenants (whose execution ==
    // identity). A session with no row gets no entry.
    let cwds: HashMap<String, PathBuf> = {
        let sessions = manager.sessions.lock().unwrap_or_else(|p| p.into_inner());
        sessions
            .iter()
            .filter_map(|(id, row)| {
                row.live.as_ref().map(|l| {
                    let exec = row
                        .directory
                        .as_ref()
                        .map(|d| d.execution_cwd.clone())
                        .unwrap_or_else(|| l.cwd.clone());
                    (id.clone(), exec)
                })
            })
            .collect()
    };
    let (task, scratch, memories) = read_tenant_ids(manager).await;
    let live: HashSet<String> = ids.iter().cloned().collect();
    let tenant_ids = TenantIds {
        chat_scratchpad: scratch
            .intersection(chat_ids)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .collect(),
        space_scratchpad: scratch
            .difference(chat_ids)
            .filter(|id| live.contains(*id))
            .cloned()
            .collect(),
        task_assistant: task.intersection(&live).cloned().collect(),
    };
    values_via(settings, chat_ids, &tenant_ids, &cwds, ids, &memories)
}

/// Collect the narrowed tenants' marker ids AND the Chat memory digest in ONE
/// blocking pass.
///
/// A refused read degrades to an EMPTY set rather than aborting the whole push:
/// the consequence is that the affected sessions are pushed the coding values
/// (the `chat_ids`-only behaviour this module shipped with), and the push is
/// best-effort by `save_settings`' own contract. The marker reads are the same
/// cheap indexed selects `live_chat_session_ids` already does per save.
///
/// THE THIRD ELEMENT IS THE MEMORY ROWS, and they ride the SAME `spawn_blocking`
/// rather than a second one: one key per Chat tenant installation means one
/// indexed select, and a push that spawned twice to read a table of at most
/// `MAX_CHAT_MEMORIES` rows would pay two pool round-trips per Settings save.
///
/// A failed memory read degrades to an EMPTY vec and is LOGGED rather than shouted
/// about like the marker failure below, and the two degradations differ for a
/// reason worth stating: the marker reads decide WHICH POLICY a Worker gets, so
/// their failure widens a security window and is printed to stderr; a memory read
/// fetches TEXT to render INTO a prompt and hides no tenant, so its failure is one
/// push's digests going missing and belongs in the debug log with the rest of the
/// best-effort failures this push already absorbs.
async fn read_tenant_ids(
    manager: &super::SessionManager,
) -> (HashSet<String>, HashSet<String>, Vec<ChatMemoryRow>) {
    let db = manager.driver.db.clone();
    // THE KEY COMES FROM THE DOOR THAT OWNS THE SCOPE, resolved here and OUTSIDE the
    // blocking task — the same one the start path, the Scratchpad re-attach and the
    // panel's commands go through, so a push cannot read a scope nothing else reads.
    let memory_key = manager.chat_memory_workspace_key();
    tauri::async_runtime::spawn_blocking(move || {
        let task = db
            .as_ref()
            .and_then(|db| db.task_assistant_session_ids().ok())
            .unwrap_or_default();
        let scratch = db
            .as_ref()
            .and_then(|db| db.scratchpad_session_ids().ok())
            .unwrap_or_default();
        let memories = match (&db, memory_key.as_deref()) {
            (Some(db), Some(key)) => db.list_chat_memories(key).unwrap_or_else(|e| {
                crate::agent::debuglog::log(&format!(
                    "push_values: chat memory digest query failed, pushing this push's Chat \
                     sessions without one: {e}"
                ));
                Vec::new()
            }),
            // No data dir means no Chat workspace was ever resolved, so there is no
            // scope to read and an empty digest is the truth rather than a failure.
            _ => Vec::new(),
        };
        (task, scratch, memories)
    })
    .await
    .unwrap_or_else(|e| {
        eprintln!(
            "push_values: the tenant marker snapshot task died ({e}); \
             Task Assistant / Space Scratchpad sessions degrade to the \
             coding push values for this push"
        );
        // The memory read rode this task, so its rows go the same way: every Chat
        // session in this push is pushed the constant prompt and no digest.
        (HashSet::new(), HashSet::new(), Vec::new())
    })
}

/// Which narrowed tenant a live id belongs to. `chat_ids` is checked FIRST
/// because the Chat Scratchpad carries BOTH markers: it is in `chat_ids` (the
/// union `live_chat_session_ids` collects) AND in `scratchpad_sessions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tenant {
    Chat,
    ChatScratchpad,
    SpaceScratchpad,
    TaskAssistant,
    Main,
}

#[derive(Debug, Clone, Default)]
struct TenantIds {
    chat_scratchpad: HashSet<String>,
    space_scratchpad: HashSet<String>,
    task_assistant: HashSet<String>,
}

fn tenant_of(id: &str, chat_ids: &HashSet<String>, tenant_ids: &TenantIds) -> Tenant {
    if tenant_ids.chat_scratchpad.contains(id) {
        return Tenant::ChatScratchpad;
    }
    if chat_ids.contains(id) {
        return Tenant::Chat;
    }
    if tenant_ids.space_scratchpad.contains(id) {
        return Tenant::SpaceScratchpad;
    }
    if tenant_ids.task_assistant.contains(id) {
        return Tenant::TaskAssistant;
    }
    Tenant::Main
}

/// The pure core: the same derivation, with the cwd map supplied.
///
/// A session absent from `cwds` gets NO entry, so the caller pushes the policy
/// and no prompt for it. That is deliberate: an empty-prompt push would be a
/// transcript record of a prompt the model never received.
///
/// `memories` is the SIXTH argument and it is ONE slice for the whole
/// `Tenant::Chat | Tenant::ChatScratchpad` arm, which is a property of the tenant
/// and not a shortcut: `chat_memories` is scoped by `workspace_key` and there is
/// one key per Chat tenant INSTALLATION, so every live Chat and Chat-Scratchpad
/// session shares the same digest. A reader will assume a per-session prompt
/// implies a per-session READ — the neighbouring P1 below is exactly that shape of
/// bug — so the reason this function has no `SessionManager` and no way to resolve
/// a per-session key is recorded here rather than left to be rediscovered.
fn values_via(
    settings: &Settings,
    chat_ids: &HashSet<String>,
    tenant_ids: &TenantIds,
    cwds: &HashMap<String, PathBuf>,
    ids: &[String],
    memories: &[ChatMemoryRow],
) -> HashMap<String, PushValues> {
    // LOOP-INVARIANT, hoisted out of the per-session loop: the ALLOWLIST is the one
    // value every Chat and Chat-Scratchpad session genuinely shares — it is
    // `settings.enabled_tools` intersected with the tenant's toggles and nothing
    // else. The two PROMPTS are NOT hoisted any more, because the memory digest is
    // text this push read and rendering it per session is what lets a memory
    // learned while a chat is already open reach that chat without a resume.
    let tenant_tools = effective_chat_session_tools_for(&settings.enabled_tools, &settings.chat);
    // Memo for the MAIN-session prompt: the same cwd renders the same prompt for
    // every session under it, and `discover_skills` walks the filesystem.
    let mut main_cache: HashMap<(PathBuf, String), String> = HashMap::new();

    let mut out = HashMap::with_capacity(ids.len());
    for id in ids {
        // ONE lookup per session, bound before the dispatch: the arm below and the
        // prompt picker nested inside it read the SAME value, so the two cannot
        // disagree and the scan runs once.
        let tenant = tenant_of(id, chat_ids, tenant_ids);
        match tenant {
            Tenant::Chat | Tenant::ChatScratchpad => {
                // BOTH prompts are composed HERE, per session, through the same two
                // composers the start path and the Scratchpad re-attach use — so a
                // push cannot drift from what a fresh start would have rendered.
                let system_prompt = match tenant {
                    Tenant::ChatScratchpad => {
                        build_chat_scratchpad_system_prompt_with_memory(&settings.chat, memories)
                    }
                    _ => build_chat_system_prompt_with_memory(&settings.chat, memories),
                };
                out.insert(
                    id.clone(),
                    PushValues {
                        enabled_tools: Some(tenant_tools.clone()),
                        system_prompt,
                    },
                );
            }
            // THE SAME NARROWING THE START PATH APPLIES (Greptile #281 P1): the
            // allowlist is the tenant's const list intersected with the global
            // gate (ADR 0127), never the global list verbatim — otherwise one
            // Settings save hands a Task Assistant session `bash` / `write` /
            // `edit`. Its prompt is a start-time constant carrying the Space path
            // and the board snapshot, so the push REPLACES it with that constant
            // rather than the coding prompt.
            Tenant::TaskAssistant => {
                out.insert(
                    id.clone(),
                    PushValues {
                        enabled_tools: Some(effective_task_assistant_tools(
                            &settings.enabled_tools,
                        )),
                        system_prompt: build_task_assistant_system_prompt(
                            cwds.get(id)
                                .map(|p| p.display().to_string())
                                .as_deref()
                                .unwrap_or(""),
                            None,
                        ),
                    },
                );
            }
            // A Space Scratchpad keeps the Scratchpad guidance section appended
            // to the main prompt (Greptile #281 P2) — the same composition
            // `build_scratchpad_system_prompt` performs on re-attach — and its
            // allowlist follows the same gate as a main session.
            Tenant::SpaceScratchpad => {
                let Some(cwd) = cwds.get(id) else {
                    continue;
                };
                let enabled_tools = settings.enabled_tools_gate().map(|g| g.to_vec());
                // THE CACHE HOLDS THE SHARED MAIN PROMPT ONLY, and the section
                // is appended OUTSIDE it (Greptile round 3 P2): a main session
                // and a Space Scratchpad sharing a folder would otherwise
                // collide on one `(cwd, fingerprint)` key and whichever ran
                // second would hand the other the wrong kind of prompt — a
                // coding session told it is an unlisted Scratchpad, or a
                // Scratchpad stripped of its persistence guidance.
                let base = main_prompt(cwd, enabled_tools.as_deref(), &mut main_cache);
                let system_prompt = base + &scratchpad_section(cwd);
                out.insert(
                    id.clone(),
                    PushValues {
                        enabled_tools,
                        system_prompt,
                    },
                );
            }
            Tenant::Main => {
                // A MAIN coding session. The gate is the SAME rule as the start
                // path: an empty checkbox list means "no opinion" (`None` = all
                // tools), never an empty allowlist — see
                // `Settings::enabled_tools_gate`.
                let enabled_tools = settings.enabled_tools_gate().map(|g| g.to_vec());
                let Some(cwd) = cwds.get(id) else {
                    continue;
                };
                // THE EMPTY-SETTINGS CASE IS EXPLICIT, NOT `None` (Greptile
                // #281 P1): `None` on the wire means "leave the running
                // allowlist alone", so a session previously restricted to
                // `read` would stay restricted while its replacement prompt
                // described ALL tools. The render is per-CWD and memoised —
                // project skills are discovered from the session's own cwd
                // (Greptile round 2 P1: a sentinel empty path would drop
                // every project skill), and sessions sharing a cwd share one
                // render, which is what keeps the cost rule intact.
                let system_prompt = main_prompt(cwd, enabled_tools.as_deref(), &mut main_cache);
                out.insert(
                    id.clone(),
                    PushValues {
                        enabled_tools,
                        system_prompt,
                    },
                );
            }
        }
    }
    out
}

/// The `<scratchpad>` guidance section a Space Scratchpad's prompt carries —
/// built by the SAME function `scratchpad.rs` uses on re-attach, so the push
/// cannot drift from it. `format!` over ONE argument is safe even though the
/// template carries literal braces: the argument is interpolated, the template
/// has no other `{}`.
fn scratchpad_section(space: &Path) -> String {
    format!(
        "\n\n<scratchpad>\n\
         You are in a Scratchpad — a persistent session inside this Space.\n\
         \n\
         Important context:\n\
         - This conversation IS stored and survives an app restart. It is NOT listed \
         in the session history, so it is only reachable from this Space's Scratchpad.\n\
         - You have full access to this Space's tools to explore, answer questions, run checks, \
         brainstorm, and prototype freely.\n\
         - If the user asks for substantial file writes, code edits, or multi-step implementation \
         work, briefly ask whether they would like to promote this Scratchpad into a durable, \
         listed, findable, titled Session (using the \"Save Session\" button) or create a Task \
         card instead, unless they explicitly want to keep working right here in the \
         Scratchpad.\n\
         \n\
         Active Space path: {space}\n\
         </scratchpad>",
        space = space.display()
    )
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

// (The old dead `scratchpad_prompt` wrapper is GONE: the Chat-Scratchpad
// branch in `values_via` derives its prompt through
// `chat_memory::build_chat_scratchpad_system_prompt_with_memory` directly — the
// composer that appends the memory digest and then the `<scratchpad>` note, and
// which replaced the note-only builder this module used to import from
// `scratchpad.rs` — which is what Greptile #281 P2 asked for. A wrapper nothing
// called would not compile under `-D warnings` anyway.)

#[cfg(test)]
mod tests {
    use super::*;
    // `build_chat_system_prompt_for` is imported HERE and not at the top of the
    // file: the push path composes both its prompts through the two composers in
    // `chat_memory`, so the constant builder is now read by the PINS only — three
    // of them below, which pin "the pushed prompt rides AFTER the constant" and
    // "the constant byte for byte, with no empty tag". The absolute spelling is the
    // one this crate uses for a sibling of the module a `#[cfg(test)]` block sits
    // in; `super::` from here would name `push_values` itself.
    use crate::agent::session::chat_session::build_chat_system_prompt_for;

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn cwds_for(ids: &[&str]) -> HashMap<String, PathBuf> {
        ids.iter()
            .map(|id| (id.to_string(), std::env::temp_dir()))
            .collect()
    }

    fn no_tenants() -> TenantIds {
        TenantIds::default()
    }

    /// ONE memory row, the shape `Db::list_chat_memories` answers with. The
    /// timestamp is a fixed constant rather than a clock reading so the fixture is
    /// reproducible; the digest renders in the order it is GIVEN and never sorts,
    /// so the field is inert here.
    fn memory(body: &str) -> ChatMemoryRow {
        ChatMemoryRow {
            id: 1,
            body: body.to_string(),
            created_at: 1_700_000_000_000,
        }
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
            &no_tenants(),
            &cwds_for(&["chat-1"]),
            &ids(&["chat-1"]),
            &[],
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
            &no_tenants(),
            &cwds_for(&["main-1"]),
            &ids(&["main-1"]),
            &[],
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
            &no_tenants(),
            &cwds_for(&["main-1"]),
            &ids(&["main-1"]),
            &[],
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
            &no_tenants(),
            &HashMap::new(),
            &ids(&["ghost"]),
            &[],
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

    /// The same P1 for the Task Assistant tenant.
    #[test]
    fn a_task_assistant_session_keeps_its_narrowed_allowlist_and_prompt_on_push() {
        let settings = Settings {
            enabled_tools: vec![
                "create_task".to_string(),
                "bash".to_string(),
                "edit".to_string(),
            ],
            ..Default::default()
        };
        let mut tenant_ids = TenantIds::default();
        tenant_ids.task_assistant.insert("ta-1".to_string());

        let values = values_via(
            &settings,
            &HashSet::new(),
            &tenant_ids,
            &cwds_for(&["ta-1"]),
            &ids(&["ta-1"]),
            &[],
        );
        let pushed = values.get("ta-1").expect("a value for the sidecar");
        assert_eq!(
            pushed.enabled_tools.as_deref(),
            Some(&["create_task".to_string()][..]),
            "the tenant intersection, `bash` / `edit` gone"
        );
        assert!(
            pushed.system_prompt.contains("Task Assistant"),
            "the push keeps the Task Assistant prompt, not the coding one"
        );
    }

    /// THE GREPTILE #281 P2 (scratchpads lose their instructions): a Space
    /// Scratchpad's pushed prompt carries the `<scratchpad>` guidance section,
    /// composed exactly the way `build_scratchpad_system_prompt` composes it —
    /// the same main render plus the same section text.
    #[test]
    fn a_space_scratchpad_keeps_its_scratchpad_section_on_push() {
        let settings = Settings::default();
        let mut tenant_ids = TenantIds::default();
        let space = std::env::temp_dir();
        tenant_ids.space_scratchpad.insert("sp-1".to_string());

        let values = values_via(
            &settings,
            &HashSet::new(),
            &tenant_ids,
            &cwds_for(&["sp-1"]),
            &ids(&["sp-1"]),
            &[],
        );
        let pushed = values.get("sp-1").expect("a value for the scratchpad");
        assert!(
            pushed.system_prompt.contains("<scratchpad>"),
            "the guidance section survives a Settings save"
        );
        assert!(
            pushed.system_prompt.contains("Save Session"),
            "with its promote guidance: {}",
            &pushed.system_prompt[..200.min(pushed.system_prompt.len())]
        );
        // The composition parity: main render + section, byte-for-byte.
        let expected = super::render_main_prompt(&space, None) + &scratchpad_section(&space);
        assert_eq!(pushed.system_prompt, expected);
    }

    /// THE GREPTILE #281 ROUND-2 P1 (scratchpads lose coding tools): the
    /// scratch-marker split is by `chat_ids`, NOT by the live set — a Space
    /// Scratchpad carries a `scratchpad_sessions` marker and is NOT in
    /// `chat_ids`, so intersecting the marker with the live ids alone would
    /// classify it as a Chat Scratchpad and replace its coding toolset with
    /// the Chat allowlist. The split itself lives in `push_values_for`; this
    /// pins the classification it feeds.
    #[test]
    fn a_space_scratchpad_is_classified_by_chat_membership_not_by_liveness() {
        // The split, expressed the way `push_values_for` expresses it: the
        // Chat Scratchpad is the scratch marker INTERSECTED with `chat_ids`,
        // the Space Scratchpad the marker MINUS `chat_ids`.
        let mut chat_ids = HashSet::new();
        chat_ids.insert("cs-1".to_string());
        let mut scratch = HashSet::new();
        scratch.insert("cs-1".to_string());
        scratch.insert("sp-1".to_string());
        let live: HashSet<String> = ["cs-1", "sp-1"].iter().map(|s| s.to_string()).collect();

        let chat_scratchpad: HashSet<String> = scratch
            .intersection(&chat_ids)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .collect();
        let space_scratchpad: HashSet<String> = scratch
            .difference(&chat_ids)
            .filter(|id| live.contains(*id))
            .cloned()
            .collect();

        assert!(
            chat_scratchpad.contains("cs-1"),
            "the Chat Scratchpad (BOTH markers) is the Chat kind"
        );
        assert!(
            space_scratchpad.contains("sp-1"),
            "the Space Scratchpad keeps the coding kind even though it IS live — \
             the bug this pins classified it Chat and stripped `bash`/`write`/`edit`"
        );
        assert!(
            !chat_scratchpad.contains("sp-1"),
            "and never the other way round"
        );
    }

    /// THE CACHE HOLDS THE SHARED MAIN PROMPT ONLY (Greptile round 3 P2): a
    /// main session and a Space Scratchpad sharing a folder must NOT collide
    /// on the memo — the Scratchpad appends its section OUTSIDE the cache, so
    /// the main render stays byte-identical whether the Scratchpad ran first
    /// or second, and the Scratchpad keeps its guidance section.
    #[test]
    fn a_shared_cwd_does_not_leak_the_scratchpad_section_into_the_main_prompt() {
        let mut cache: HashMap<(PathBuf, String), String> = HashMap::new();
        let space = std::env::temp_dir();
        let tools = Some(&["read".to_string()][..]);

        // The Scratchpad branch composes base + section; the main branch must
        // get the untouched base afterwards, in EITHER order.
        let base_first = main_prompt(&space, tools, &mut cache);
        let scratch_first = base_first.clone() + &scratchpad_section(&space);
        let base_after = main_prompt(&space, tools, &mut cache);
        assert_eq!(
            base_first, base_after,
            "the main render is unaffected by a Scratchpad sharing the cwd"
        );
        assert!(
            scratch_first.starts_with(&base_first),
            "the Scratchpad prompt IS the main prompt plus the section"
        );
        assert!(
            !base_after.contains("<scratchpad>"),
            "and the cached main prompt never carries the section: {}",
            &base_after[..200.min(base_after.len())]
        );
        assert_eq!(
            cache.len(),
            1,
            "one (cwd, fingerprint) key holds the shared render, not two kinds"
        );
    }

    /// A Chat Scratchpad (BOTH markers: in `chat_ids` AND in
    /// `scratchpad_sessions`) keeps the Chat-Scratchpad prompt — the plain
    /// tenant prompt would drop the persistence guidance (Greptile #281 P2).
    #[test]
    fn a_chat_scratchpad_keeps_its_scratchpad_prompt_on_push() {
        let settings = Settings::default();
        let mut chat_ids = HashSet::new();
        chat_ids.insert("cs-1".to_string());
        let mut tenant_ids = TenantIds::default();
        tenant_ids.chat_scratchpad.insert("cs-1".to_string());

        let values = values_via(
            &settings,
            &chat_ids,
            &tenant_ids,
            &cwds_for(&["cs-1"]),
            &ids(&["cs-1"]),
            &[],
        );
        let pushed = values.get("cs-1").expect("a value for the chat scratchpad");
        assert!(
            pushed.system_prompt.contains("Chat Scratchpad"),
            "the scratchpad kind is preserved when selecting the renderer"
        );
        assert!(
            pushed
                .enabled_tools
                .as_deref()
                .is_some_and(|t| t.contains(&"ask".to_string())),
            "and the tenant allowlist, unchanged"
        );
    }

    // ── THE DIGEST ON THE PUSH PATH ───────────────────────────────────────────
    //
    // Four pins for the half of this feature that a Settings save can reach, and
    // they are here rather than in `agent/session/tests/chat_settings.rs` because
    // NONE of them needs a manager: `values_via` is the pure core, so a memory is
    // a fixture slice and the whole claim is one function call. The end-to-end
    // half — a row written through the `remember` verb while a chat is open — is
    // the start path's read plus this one, and the composer in `chat_memory.rs`
    // owns the text either way.

    /// A memory learned AFTER a session started reaches that session on the next
    /// push, which is D5's whole content: the engine re-renders every live Chat
    /// prompt and sends it in one frame, and this is the half of that which knows
    /// about memory.
    ///
    /// THE FIXTURE IS THE POINT: the session is in `chat_ids` from the moment it
    /// started and the rows arrive with it, so what is asserted is that the push
    /// path does not carry a prompt frozen at start.
    #[test]
    fn a_memory_stored_after_a_chat_started_is_pushed_to_that_chat() {
        let settings = Settings::default();
        let mut chat_ids = HashSet::new();
        chat_ids.insert("chat-1".to_string());
        let memories = [memory("the deploy key lives in 1Password")];
        let constant = build_chat_system_prompt_for(&settings.chat);

        let values = values_via(
            &settings,
            &chat_ids,
            &no_tenants(),
            &cwds_for(&["chat-1"]),
            &ids(&["chat-1"]),
            &memories,
        );
        let pushed = values.get("chat-1").expect("a value for the tenant");
        assert!(
            pushed
                .system_prompt
                .contains("the deploy key lives in 1Password"),
            "the memory body is in the pushed prompt, which is the memory a session \
             learned mid-conversation never seeing it until a resume: {}",
            &pushed.system_prompt[..200.min(pushed.system_prompt.len())]
        );
        assert!(
            pushed.system_prompt.starts_with(&constant),
            "and it rides AFTER the constant rather than replacing it"
        );
        assert!(
            pushed.system_prompt.contains("<chat_memory>"),
            "inside the digest's own tag, so the model is told the text is data"
        );
    }

    /// NO ROWS means NO EMPTY TAG: the pushed prompt is the CONSTANT, byte for
    /// byte. Equality and not containment, because a composer that appended
    /// `<chat_memory>\n\n</chat_memory>` would satisfy a `contains`-based test and
    /// would tell the model this person has no stored facts, which is a different
    /// claim from "none were rendered".
    #[test]
    fn no_memories_pushes_the_constant_and_no_empty_digest_tag() {
        let settings = Settings::default();
        let mut chat_ids = HashSet::new();
        chat_ids.insert("chat-1".to_string());
        let constant = build_chat_system_prompt_for(&settings.chat);

        let values = values_via(
            &settings,
            &chat_ids,
            &no_tenants(),
            &cwds_for(&["chat-1"]),
            &ids(&["chat-1"]),
            &[],
        );
        let pushed = values.get("chat-1").expect("a value for the tenant");
        assert_eq!(
            pushed.system_prompt, constant,
            "no rows: the constant itself, with no empty `<chat_memory>` tag"
        );
        assert!(
            !pushed.system_prompt.contains("<chat_memory>"),
            "and the tag is nowhere in it"
        );
    }

    /// THE OFF SWITCH ON THE PUSH PATH, and it is the D10 pair with the test above:
    /// rows PRESENT and the switch OFF, and the prompt is still the constant. The
    /// gate lives in the composer, so this asserts that the push path reaches it —
    /// a switch held anywhere per-caller would leave exactly this case red.
    #[test]
    fn memory_disabled_pushes_the_constant_even_with_memories_present() {
        let mut settings = Settings::default();
        settings.chat.memory_enabled = false;
        let mut chat_ids = HashSet::new();
        chat_ids.insert("chat-1".to_string());
        let memories = [memory("the deploy key lives in 1Password")];
        let constant = build_chat_system_prompt_for(&settings.chat);

        let values = values_via(
            &settings,
            &chat_ids,
            &no_tenants(),
            &cwds_for(&["chat-1"]),
            &ids(&["chat-1"]),
            &memories,
        );
        let pushed = values.get("chat-1").expect("a value for the tenant");
        assert_eq!(
            pushed.system_prompt, constant,
            "switch off: the rows are read and rendered nowhere"
        );
        assert!(
            !pushed.system_prompt.contains("<chat_memory>"),
            "no digest tag reaches the Worker either"
        );
    }

    /// A Chat Scratchpad's pushed prompt carries BOTH halves: the digest AND the
    /// `<scratchpad>` note. This is the tenant the two compositions meet in, and
    /// the pin that says the de-hoist did not cost the note its section — the
    /// Scratchpad used to get a hoisted constant string, and now it gets the
    /// composer that appends the digest in front of the same note.
    #[test]
    fn a_chat_scratchpad_push_carries_both_the_digest_and_the_scratchpad_note() {
        let settings = Settings::default();
        let mut chat_ids = HashSet::new();
        chat_ids.insert("cs-1".to_string());
        let mut tenant_ids = TenantIds::default();
        tenant_ids.chat_scratchpad.insert("cs-1".to_string());
        let memories = [memory("the deploy key lives in 1Password")];

        let values = values_via(
            &settings,
            &chat_ids,
            &tenant_ids,
            &cwds_for(&["cs-1"]),
            &ids(&["cs-1"]),
            &memories,
        );
        let pushed = values.get("cs-1").expect("a value for the chat scratchpad");
        assert!(
            pushed.system_prompt.contains("<chat_memory>"),
            "the digest is there, so a memory learned before the re-attach is not \
             lost by the Scratchpad branch: {}",
            &pushed.system_prompt[..200.min(pushed.system_prompt.len())]
        );
        assert!(
            pushed
                .system_prompt
                .contains("the deploy key lives in 1Password"),
            "and the body itself, not only the tag"
        );
        assert!(
            pushed.system_prompt.contains("<scratchpad>")
                && pushed.system_prompt.contains("\"Save Chat\""),
            "beside the note that says what a Chat Scratchpad IS"
        );
        // THE ORDER, asserted because the two are independent appends and either
        // could have gone first: the digest sits between the constant and the note,
        // so the note is the LAST section and the DATA sentence still governs the
        // lines directly under it.
        let digest_at = pushed.system_prompt.find("<chat_memory>").expect("digest");
        let note_at = pushed.system_prompt.rfind("<scratchpad>").expect("note");
        assert!(
            digest_at < note_at,
            "the digest precedes the note: {}",
            pushed.system_prompt
        );
    }
}
