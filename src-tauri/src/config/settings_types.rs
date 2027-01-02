//! The settings DOCUMENT's two value types: `Settings` and `FontSettings`.
//!
//! WHY THESE LIVE HERE AND NOT IN `archimedes-codes-harness`. They used to. S5b moved them into
//! the crate for ONE production reason — `harness/launch.rs` named `Settings` outside any
//! `#[cfg(test)]` block (`override_layer` took `Option<&Settings>`, `packaged_settings`
//! built one) — and a crate file cannot name a desktop type. ADR 0122 then measured that
//! the crate reads exactly ONE of `Settings`' 28 fields (`agent_overrides`) and the seam
//! was narrowed to the `HashMap<String, AgentOverrideFields>` it always actually read.
//! Nothing in the crate names either type now, so the only thing still publishing them was
//! a version pin — and that pin made every new desktop setting cost a `cargo publish`, a
//! pin bump and a release. Thirteen pin bumps in eighteen days is what this file ends.
//! A new top-level setting is now ONE DESKTOP COMMIT.
//!
//! THE CONTRACT THIS FILE MUST NOT MOVE. The field set, the field ORDER and every serde
//! attribute are what `src/lib/tauri/types.ts`'s `AppSettings` and the `settings.json` on
//! existing users' disks are written against: 32 fields, 31 serialized camelCase keys
//! (`subagent_models` is `skip_serializing` — the only one), 29 of them REQUIRED by
//! `AppSettings` (`subagentDeadBoundSecs` is serialized but read in Rust only — the
//! `with_dead_bound_secs(...)` call in `lib.rs`'s `init_dir_deps` is what gives
//! the field its meaning, the one place that loads the document and hands the value to the
//! SessionManager builder — and it has no TS counterpart; `linux` is the interface's ONE
//! optional key, and `startAtLogin` is its last REQUIRED key). `config.rs`'s
//! `settings_round_trip_with_the_new_fields` pins the serialized key set;
//! `tests/fulcrum_seams.rs` pins the values that cross the IPC boundary. Change these
//! WITH the wire, never ahead of it.
//!
//! ⚠ THOSE FIGURES ARE RE-MEASURED AT THE `lever` FIELD'S COMMIT, and the `lever` field
//! moved two of them: 33 fields, 32 serialized camelCase keys, and STILL 29 required —
//! because `lever?` is OPTIONAL in `AppSettings`, the posture `linux?` takes and for
//! `linux?`'s stated reason (nine hand-written literals across six test files, plus the
//! fixture's `DEFAULT_SETTINGS`, plus `APP_SETTINGS_FIELDS` and its deliberate
//! `toHaveLength(28)`; a REQUIRED key reddens all of them). That is why `lever` is optional
//! there and not required here. `LeverSettings` is a NEW type declared beside the ones
//! above and re-exported from `config.rs`, so `crate::config::LeverSettings` resolves the
//! way `crate::config::Settings` does.
//!
//! ⚠ THESE THREE FIGURES WERE RE-MEASURED, NOT INCREMENTED — 28/27/26 is what this block
//! claimed before the 31/30/28 rewrite, and the struct had already grown past it without the
//! header moving
//! (a stale contract block is the silent drift this repo's ADR-archive work exists to
//! prevent, and a figure nobody re-measures is a figure that stops being a contract).
//! Measure them from the struct and the interface, never from the sentence above: the
//! field count is the number of `pub ` lines between the `Settings` braces, the
//! serialized count subtracts the `skip_serializing` attributes, and the required count is
//! the interface's keys minus its `?`-marked ones. `src/test/fixtures.test.ts`'s
//! `toHaveLength` is the frontend's own copy of the third figure.
//!
//! STILL NOT FREE — do not over-claim this file. A new `WebSettings` field still costs a
//! crate MINOR: `WebSettings` is a WIRE type (`worker_types.rs:168`, `:415`), not a
//! document field, and cannot move here. Neither can `ProviderConfig`, `OidcConfig` or
//! `AgentOverrideFields` (`worker_types.rs:225`/`:418`, `:203`/`:417`). This file makes
//! the DOCUMENT cheap. It does not make the WIRE cheap.
//!
//! The DISK stays in `config.rs` (ADR 0091): `settings_path`, `load_settings`,
//! `write_settings`, `write_settings_atomic`, `load_mutate_write`. Nothing here opens,
//! reads or writes a file.

use std::collections::HashMap;

use archimedes_codes_harness::policy::{AccessPolicy, FilePolicy};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    default_auto_compact_threshold, deserialize_auto_compact_threshold, AgentOverrideFields,
    LeverSettings, ProviderConfig, WebSettings,
};

/// Configuration for an external Agent Client Protocol (ACP) harness
/// (e.g. Antigravity via `agy acp`, Claude Code, Codex, Pi).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalHarnessConfig {
    /// Stable provider/harness identifier used as the prefix in `ModelKey`
    /// (`<id>/<modelId>`, e.g. `"antigravity"`).
    pub id: String,
    /// Human-readable display name shown in Settings and model labels
    /// (e.g. `"Antigravity"`).
    pub name: String,
    /// Executable name or path (e.g. `"agy"`).
    pub command: String,
    /// CLI arguments passed to `command` (e.g. `["acp"]`).
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional extra environment variables passed to the spawned ACP process.
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// Whether this harness is active and contributes models to the picker.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// When `true`, ACP `session/request_permission` requests are auto-approved
    /// without prompting in the UI.
    #[serde(default)]
    pub auto_approve: bool,
    /// Optional static fallback model IDs used if dynamic discovery is skipped
    /// or fails.
    #[serde(default)]
    pub models: Vec<String>,
}

/// Font settings for the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontSettings {
    /// UI font size in px (default 14).
    #[serde(default = "default_font_size")]
    pub size_px: u32,
    /// `None` = the design system's pinned sans stack (the app default —
    /// the `index.css` stack resolves to `"Noto Sans"` first, with the
    /// system tail as the offline fallback).
    #[serde(default)]
    pub ui_family: Option<String>,
    /// `None` = the design system's pinned mono stack (the app default —
    /// the `index.css` stack resolves to `"Fira Code"` first, with the
    /// system tail as the offline fallback).
    #[serde(default)]
    pub code_family: Option<String>,
}

fn default_font_size() -> u32 {
    14
}
fn default_sandboxed_policy() -> AccessPolicy {
    AccessPolicy::Sandboxed
}

fn default_chat_shell_policy() -> AccessPolicy {
    AccessPolicy::Ask
}

/// Dedicated file & shell access policy for Chat Sessions (Settings → Chat).
///
/// Separate from `Settings::file_policy` (coding Spaces) and deliberately
/// fail-safe on partial JSON: every missing direction defaults to a confined
/// posture (`reads: Sandboxed`, `writes: Sandboxed`, `shell: Ask`) instead of
/// `FilePolicy::default()`'s all-`Allow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatFilePolicy {
    #[serde(default = "default_sandboxed_policy")]
    pub reads: AccessPolicy,
    #[serde(default = "default_sandboxed_policy")]
    pub writes: AccessPolicy,
    #[serde(default = "default_chat_shell_policy")]
    pub shell: AccessPolicy,
}

impl Default for ChatFilePolicy {
    fn default() -> Self {
        Self {
            reads: default_sandboxed_policy(),
            writes: default_sandboxed_policy(),
            shell: default_chat_shell_policy(),
        }
    }
}

impl ChatFilePolicy {
    /// Convert to the engine's `FilePolicy` with no global coding path rules.
    pub fn to_file_policy(&self) -> FilePolicy {
        FilePolicy {
            reads: self.reads,
            writes: self.writes,
            shell: self.shell,
            rules: Vec::new(),
        }
    }
}

/// User-configurable options for Chat Mode (Settings → Chat).
///
/// Safe by default: all elevated capabilities (`allow_file_edits`, `allow_shell`,
/// `allow_codemode`, `allow_subagents`, `allow_mcp`) ship `false`, model and
/// thinking defaults fall back to the app defaults (`None`), and `file_policy`
/// starts at `reads: Sandboxed, writes: Sandboxed, shell: Ask`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSettings {
    /// Default model for fresh Chat Sessions (`"provider/id"`). `None` falls
    /// back to `Settings::default_model` → catalog default.
    #[serde(default)]
    pub default_model: Option<String>,
    /// Default thinking level for fresh Chat Sessions. `None` falls back to
    /// the standard model/app thinking chain.
    #[serde(default)]
    pub default_thinking_level: Option<String>,
    /// Opt-in: include `write` and `edit` in Chat Sessions' allowlist.
    #[serde(default)]
    pub allow_file_edits: bool,
    /// Opt-in: include `bash` in Chat Sessions' allowlist.
    #[serde(default)]
    pub allow_shell: bool,
    /// Opt-in: include `codemode` in Chat Sessions' allowlist.
    #[serde(default)]
    pub allow_codemode: bool,
    /// Opt-in: include `subagent` in Chat Sessions' allowlist and enable subagent dispatch.
    #[serde(default)]
    pub allow_subagents: bool,
    /// Opt-in: include `mcp` in Chat Sessions' allowlist and expose configured MCP servers.
    #[serde(default)]
    pub allow_mcp: bool,
    /// Dedicated Chat file & shell access policy (independent of coding Spaces).
    #[serde(default)]
    pub file_policy: ChatFilePolicy,
    /// Whether the Chat tenant injects its memory digest. `true` — the feature
    /// ships ON, like `chat_enabled`.
    #[serde(default = "default_true")]
    pub memory_enabled: bool,
}

/// HAND-WRITTEN (do NOT `#[derive(Default)]`).
///
/// A derived `Default` would give `memory_enabled: false`, because `bool`'s own
/// default is `false` — and the `#[serde(default = "default_true")]` on the field
/// CANNOT reach it: that attribute governs DESERIALISATION only, so it decides what
/// a settings file with no `memoryEnabled` key reads as, and never what
/// `ChatSettings::default()` hands a caller. The two would then disagree, and the
/// digest tests that build their settings from `ChatSettings::default()` would be
/// testing a switch the shipped app never has. This is the same reason
/// `Settings` derives no `Default` and writes `chat_enabled: true` by hand.
impl Default for ChatSettings {
    fn default() -> Self {
        Self {
            default_model: None,
            default_thinking_level: None,
            allow_file_edits: false,
            allow_shell: false,
            allow_codemode: false,
            allow_subagents: false,
            allow_mcp: false,
            file_policy: ChatFilePolicy::default(),
            // ON, unlike every capability switch above: granting a verb widens what
            // Chat may do, while this only declines to inject memories this install
            // already holds. See the field's doc comment.
            memory_enabled: true,
        }
    }
}

impl ChatSettings {
    /// Effective `FilePolicy` sent to a Chat Worker for the given live tool set.
    ///
    /// `reads` always uses `self.file_policy.reads` because read tools are
    /// always enabled. For `writes` and `shell`, `archimedes-codes-harness` evaluates the
    /// pre-dispatch `FilePolicy` gate BEFORE `is_tool_enabled`, so a confined
    /// tier (`Ask` / `Sandboxed`) on a verb the Worker does NOT advertise would
    /// block waiting on a permission prompt (or hang in tests) for a disabled
    /// tool. Passing `AccessPolicy::Allow` for any inactive verb lets
    /// `is_tool_enabled` reject it immediately without prompting.
    ///
    /// **Subagent delegation**: a Chat session with `subagent` enabled can hand
    /// `write`, `edit`, or `bash` to a child via the explicit `tools` argument,
    /// and children inherit the parent's `FilePolicy`. Whenever `subagent` is
    /// active, BOTH `writes` and `shell` keep `self.file_policy` even if the
    /// parent itself lacks `write`/`edit`/`bash`.
    ///
    /// * When `enabled_tools` is `None` (no live Worker allowlist supplied),
    ///   activity follows `self.allow_subagents` / `self.allow_file_edits` /
    ///   `self.allow_shell`.
    /// * When `enabled_tools` is `Some(tools)` (at start/resume, or when pushing
    ///   a config update to a live Worker whose `enabled_tools` are fixed for
    ///   its lifetime), activity follows whether the Worker actually holds
    ///   `subagent`, `write`/`edit`, or `bash`. That prevents all three hazards:
    ///   a Worker without `bash` or `subagent` never hangs on a permission
    ///   prompt, a Worker started WITH `bash` or `subagent` never widens to
    ///   `Allow` when toggles are turned off mid-session, and a Worker that can
    ///   delegate tools to children never hands them relaxed `Allow` policies.
    pub fn effective_file_policy_for_tools(&self, enabled_tools: Option<&[String]>) -> FilePolicy {
        let subagents_active = match enabled_tools {
            Some(tools) => tools.iter().any(|t| t == "subagent"),
            None => self.allow_subagents,
        };
        let writes_active = subagents_active
            || match enabled_tools {
                Some(tools) => tools.iter().any(|t| t == "write" || t == "edit"),
                None => self.allow_file_edits,
            };
        let shell_active = subagents_active
            || match enabled_tools {
                Some(tools) => tools.iter().any(|t| t == "bash"),
                None => self.allow_shell,
            };
        FilePolicy {
            reads: self.file_policy.reads,
            writes: if writes_active {
                self.file_policy.writes
            } else {
                AccessPolicy::Allow
            },
            shell: if shell_active {
                self.file_policy.shell
            } else {
                AccessPolicy::Allow
            },
            rules: Vec::new(),
        }
    }

    /// Effective `FilePolicy` derived solely from this `ChatSettings` snapshot.
    pub fn effective_file_policy(&self) -> FilePolicy {
        self.effective_file_policy_for_tools(None)
    }
}

fn default_theme() -> String {
    "dark".to_string()
}

/// Linux-only compatibility switches (Settings → General, shown on Linux only).
///
/// These become process env vars (`GDK_BACKEND`, `WEBKIT_*`) that GTK / WebKitGTK
/// read ONCE at startup, so the values are applied by `crate::linux_env` before
/// Tauri initialises and a change needs a restart. Permissive strings read
/// VERBATIM (the `primary_mode` rule): anything unrecognised means the default,
/// judged at the use site, so a typo cannot fail the whole settings load.
///
/// * `display_backend`: `"auto"` | `"x11"` (`GDK_BACKEND=x11`, i.e. XWayland).
/// * `webkit_renderer`: `"default"` | `"shm"` (`WEBKIT_DMABUF_RENDERER_FORCE_SHM`)
///   | `"disable-dmabuf"` (`WEBKIT_DISABLE_DMABUF_RENDERER`). ONE choice, because
///   the two DMABUF variables are hierarchical, never both (README → Linux
///   Rendering).
/// * `disable_compositing`: `WEBKIT_DISABLE_COMPOSITING_MODE=1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinuxSettings {
    #[serde(default = "default_display_backend")]
    pub display_backend: String,
    #[serde(default = "default_webkit_renderer")]
    pub webkit_renderer: String,
    #[serde(default)]
    pub disable_compositing: bool,
}

fn default_display_backend() -> String {
    "auto".to_string()
}

fn default_webkit_renderer() -> String {
    "default".to_string()
}

impl Default for LinuxSettings {
    fn default() -> Self {
        Self {
            display_backend: default_display_backend(),
            webkit_renderer: default_webkit_renderer(),
            disable_compositing: false,
        }
    }
}

/// The serde missing-field default for `primary_mode`: `"spaces"`. A named
/// function for the same reason as `default_theme` — `#[serde(default)]` on a
/// `String` would mean the EMPTY string, which is neither mode.
fn default_primary_mode() -> String {
    "spaces".to_string()
}

/// The serde missing-field default for `attention_alert_sound`: `"alert"`. A named
/// function for the same reason as `default_primary_mode` — `#[serde(default)]` on a
/// `String` would mean the EMPTY string, which is no preset at all.
fn default_attention_sound() -> String {
    "alert".to_string()
}

/// The serde missing-field default for a `true`-by-default bool (the shape of
/// `default_theme` / `default_font_size`: a non-`false` default needs a
/// named function, `#[serde(default)]` alone would mean `false`).
fn default_true() -> bool {
    true
}

/// The serde missing-field default for `attention_alert_delay_secs`: 15 s —
/// half of pi-archimedes' 30 s terminal default, affordable here because the
/// desktop also gates the alert on window focus (ADR 0038). SECONDS, not
/// millis: the value crosses the IPC boundary as `delaySecs`.
fn default_attention_delay_secs() -> u64 {
    15
}

/// The serde missing-field default for `subagent_dead_bound_secs`: 1800 s (the
/// 30 minutes the ADR 0055 **Dead bound** shipped with). SECONDS, not millis —
/// the same unit rule as `attention_alert_delay_secs`.
fn default_subagent_dead_bound_secs() -> u64 {
    1800
}

/// The persisted app settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// `"system" | "dark" | "light"` (default `"dark"`).
    #[serde(default = "default_theme")]
    pub theme: String,
    /// (ADR 0027) The color scheme: `"zai" | "dracula"`. `None` = `"zai"` (a
    /// pre-feature file — `#[serde(default)]`, no migration). Orthogonal to
    /// `theme` (the light/dark mode): we ship Dracula's dark variant only (a
    /// scope decision), so `dracula` PINS the app dark and the mode is ignored
    /// — the spec's light reading, Alucard Classic, is deferred, not impossible.
    #[serde(default)]
    pub palette: Option<String>,
    /// Free-form pane layout state (owned by the frontend).
    #[serde(default)]
    pub pane_layout: Value,
    /// Whether to trust new Spaces by default.
    #[serde(default)]
    pub default_trust_new_spaces: bool,
    /// (ADR 0030) The per-direction file-access policies. `#[serde(default)]`
    /// — a pre-feature file parses to `FilePolicy::default()` (all `Allow`),
    /// so no migration runs. NOTE: that default is WIDER than the pre-feature
    /// hardcoded behavior — out of the box a session reads and writes anywhere
    /// and runs `bash` with no prompt, including in an untrusted Space (this
    /// makes ADR 0010's prompt opt-in). Intentional; see ADR 0030 Deviation 2.
    #[serde(default)]
    pub file_policy: FilePolicy,
    /// The web tools' configuration (ADR-less; see `docs/roadmap/web-search-and-fetch.md`).
    /// `#[serde(default)]` — a pre-feature file parses to `WebSettings::default()`
    /// (all empty ⇒ only the keyless `duckduckgo` Search provider is available).
    #[serde(default)]
    pub web: WebSettings,
    /// `"provider/id"`; `None` = system default.
    #[serde(default)]
    pub default_model: Option<String>,
    /// The per-app thinking-level seed (the native session start's last
    /// rung: remembered > stored > this > `None`); `None` = the model's
    /// own default. `#[serde(default)]` — a pre-feature file parses to
    /// `None` (no migration needed).
    #[serde(default)]
    pub default_thinking_level: Option<String>,
    /// The harness-level tool filter: `[]` = all tools enabled (the native
    /// `AgentLoop` maps an empty list to `None` = all). `#[serde(default)]`
    /// — a pre-feature file parses to `[]` (no migration needed).
    #[serde(default)]
    pub enabled_tools: Vec<String>,
    /// User-managed providers (default `[]`).
    #[serde(default)]
    pub providers: Vec<ProviderConfig>,
    /// (ADR 0019) The user-managed MCP servers: `name → entry` in pi's
    /// `mcpServers` entry shape VERBATIM (an entry copy-pastes between the
    /// two files). Merged into the harness's effective set at global
    /// precedence (project > desktop > pi-global). `#[serde(default)]` —
    /// a pre-feature file parses to `{}` (no migration).
    #[serde(default)]
    pub mcp_servers: HashMap<String, Value>,
    /// Font settings.
    #[serde(default)]
    pub font: FontSettings,
    /// (ADR 0015) The per-model remembered thinking level: the composed
    /// model key (`"<provider>/<id>"`) → the last EXPLICITLY chosen level.
    /// `#[serde(default)]` — a pre-feature file parses to an empty map.
    #[serde(default)]
    pub default_thinking_levels: HashMap<String, String>,
    /// (ADR 0023 — RETIRED by ADR 0066) The per-agent subagent model map:
    /// agent name → model key. READ-ONLY from here on — `load_settings` folds
    /// its values into [`Settings::agent_overrides`] and clears it, and
    /// `skip_serializing` (UNCONDITIONAL, not `skip_serializing_if =
    /// "HashMap::is_empty"`) is what makes the dead key disappear from the
    /// file on the next save, permanently. The two spellings are equivalent
    /// for anything reaching a save through `load_settings` (the fold clears
    /// the map); the unconditional form also survives a writer that builds a
    /// `Settings` literal by hand, which is the one path where a retired key
    /// could leak back onto the wire.
    ///
    /// Honouring the legacy key on READ is what makes the upgrade a
    /// non-loss: the models a user pinned in Settings keep applying.
    #[serde(default, skip_serializing)]
    pub subagent_models: HashMap<String, String>,
    /// (ADR 0066) Global Agent overrides keyed by agent NAME — the one
    /// override layer between the explicit `subagent` params and an Agent
    /// definition's frontmatter (ADR 0067's chain: explicit > override >
    /// frontmatter > parent). There is NO per-Space map: the Space decides
    /// which definitions get listed, never which overrides apply (ADR 0066's
    /// *Deferred: per-Space* is the only door back to a second map, and it
    /// re-opens additively).
    ///
    /// Serialized camelCase like every other key in this file —
    /// `agentOverrides: { "scout": { "model": … } }` — and matched
    /// CASE-INSENSITIVELY by name, exactly as ADR 0023's map was (the stored
    /// key is never rewritten; the UI writes `def.name` verbatim).
    ///
    /// `#[serde(default)]` and deliberately **NOT** `skip_serializing_if`:
    /// every map field in this struct serializes an EMPTY map as `"key": {}`
    /// (`mcpServers`, `defaultThinkingLevels`), and the TypeScript
    /// `AppSettings` declares each of them required. Dropping the key when
    /// empty would hand the renderer `undefined` for a required field and make
    /// the Agents modal throw for every user who has never pinned anything.
    /// Pinned by
    /// `agent_overrides_default_to_an_empty_map_that_still_serializes`.
    #[serde(default)]
    pub agent_overrides: HashMap<String, AgentOverrideFields>,
    /// The working-indicator spinner style (the `braille-loader` variant name,
    /// e.g. `"typing"` / `"pendulum"`): the animation the chat's top working
    /// indicator runs while the agent is busy. `None` = the frontend's
    /// `random` default (a pre-feature file — `#[serde(default)]`, no
    /// migration). The frontend resolves the default, not here: the value is
    /// stored verbatim so an out-of-vocabulary string survives the round trip.
    #[serde(default)]
    pub spinner_style: Option<String>,
    /// The **Transcript**'s empty-state animation: `"off"` / `"static"` /
    /// `"animated"`. `None` = the frontend's `"animated"` default (a
    /// pre-feature file — `#[serde(default)]`, no migration). `prefers-reduced-motion`
    /// can pin `"animated"` to `"static"` but can never un-`off` a deliberate
    /// `"off"` (ADR 0070).
    #[serde(default)]
    pub empty_state_animation: Option<String>,
    /// Session naming (ported from pi-archimedes' `session-name`): the master
    /// switch for the post-first-exchange title request. `#[serde(default =
    /// "default_true")]` — pi ships naming ON, so a pre-feature file reads as
    /// enabled (unlike the `#[serde(default)]` bools above, whose default is
    /// `false`).
    #[serde(default = "default_true")]
    pub session_naming_enabled: bool,
    /// The model used for title generation: the composed key
    /// (`"provider/id"`, or a hand-edited `"provider/id:<level>"`). `None` /
    /// blank = the session's own model (pi's `model` setting).
    #[serde(default)]
    pub session_naming_model: Option<String>,
    /// The thinking level for the title request. Honoured ONLY when the chosen
    /// model advertises it; `None` = omit the `reasoning_effort` key (the
    /// default — `ModelOptions.reasoning_effort: None` already means "no
    /// thinking" here, so pi's `minimal` default would ADD cost). JSON-only:
    /// there is no settings row for it.
    #[serde(default)]
    pub session_naming_reasoning: Option<String>,
    /// Attention alerts (ADR 0038/0039): the master switch for the OS
    /// notification raised when a session has been paused on the user
    /// (finished, or waiting on a gate) for longer than
    /// `attention_alert_delay_secs`. `#[serde(default = "default_true")]` — the
    /// feature ships ON, so a pre-feature file reads as enabled (the
    /// `session_naming_enabled` pattern, not the `#[serde(default)]`-false one).
    #[serde(default = "default_true")]
    pub attention_alerts_enabled: bool,
    /// The delay between an attention trigger and the alert, in SECONDS.
    /// `#[serde(default = "default_attention_delay_secs")]` = 15 — half of
    /// pi-archimedes' 30 s terminal default, affordable here because the desktop
    /// also gates on window focus. There is no clamping LAYER on purpose: the
    /// Settings select is the only producer, and the only bound is the
    /// sanity ceiling in `commands::attention`.
    #[serde(default = "default_attention_delay_secs")]
    pub attention_alert_delay_secs: u64,
    /// The clip an Attention alert plays: `"system" | "none" | "pop" | "chime" |
    /// "alert"`, plus any other string a hand-edited `settings.json` holds. A
    /// permissive string read VERBATIM — the `primary_mode` rule: the judgement
    /// (what an unrecognisable id plays) lives at the USE site, so a typo in
    /// `settings.json` cannot fail the whole settings load.
    ///
    /// `"pop"` is the default, and that IS a deliberate change for existing users:
    /// the alert is NOT silent today on Linux — an empty hint map means "server
    /// default", so the desktop's own notification sound plays — so upgrading
    /// replaces whatever the desktop was cueing with one clip every install shares.
    /// That is acceptable because an alert nobody hears is the failure this feature
    /// exists to fix: one consistent cue beats a cue that may be nothing.
    ///
    /// This DEPARTS from `mail_mode_enabled`'s "a default must not change anyone's
    /// behaviour" rule — the argument is recorded there and the field is a DEAD
    /// GATE now (ADR 0145 deleted Mail Mode; the Rust field and its serde shape
    /// stayed), but the two were never the same case: `mailModeEnabled` gated
    /// a SURFACE reachable only through that switch, so anyone using Mail already
    /// wrote the field and no default can surprise them. The sound is applied to an
    /// event every user already receives, so there is no population that merely
    /// "never opted in" — the only question is which clip they hear.
    #[serde(default = "default_attention_sound")]
    pub attention_alert_sound: String,
    /// The ADR 0055 **Dead bound**: SECONDS a **Subagent session** may stay
    /// silent with no tool execution outstanding before it is reaped as Dead.
    /// It bounds UNEXPLAINED SILENCE **as the Supervisor observes it** (the gap
    /// between frames the pump actually read — a parent starved of CPU can
    /// observe a gap a live child never stopped producing into), never the length
    /// of the delegation — an **Active Subagent** (producing frames, or holding an
    /// outstanding `tool_call_id`) has no timeout of any kind, so no value here
    /// can cut a working child. 1800 s: the provider layer already self-bounds a
    /// stalled stream at a 5-minute idle `read_timeout`, so silence past twice
    /// that with nothing in flight is a wedged Worker, not a slow model.
    /// `settings.json`-only (no Settings-UI control, deliberately — the
    /// `session_naming_reasoning` precedent).
    #[serde(default = "default_subagent_dead_bound_secs")]
    pub subagent_dead_bound_secs: u64,
    /// **DEAD AS A GATE, ALIVE AS A SERDE FIELD — do not read this as a live claim
    /// about Mail Mode.** ADR 0145 (the email strip) deleted the surface this field
    /// gated: there is no Mail segment in the switcher, no `mailModeEnabled` key in
    /// `src/lib/tauri/types.ts`, and nothing in `src/` that reads the value. The Rust
    /// field was DELIBERATELY KEPT — see below — so what follows is the record of a
    /// rule this field used to make, not a gate that still runs.
    ///
    /// WHY IT SURVIVED, and why the deletion is SAFER for having kept it. This is a
    /// persisted-settings contract and the file's header calls it fixed, so removing
    /// the field would change the serde shape for every existing `settings.json`
    /// (and `config.rs`'s `settings_round_trip_with_the_new_fields` holds an
    /// EXHAUSTIVE `Settings { … }` literal with no `..Settings::default()` base, so
    /// the field cannot be removed without a coordinated edit there too) — for a
    /// field no user can reach. Keeping it means an upgrader's `"mailModeEnabled"`
    /// key is still READ and still EMITTED: the key round-trips unchanged, no
    /// migration is needed, and the byte-level shape of the document a previous
    /// build wrote is preserved exactly. That is the argument for the deletion's
    /// safety, and it is STRONGER than removal would be — removal is the one option
    /// under which the key is silently dropped from every file it appears in.
    ///
    /// SCOPE OF THAT LAST SENTENCE, because it is the one that can be over-read.
    /// "Removal drops the key" is true of the FIELD, not of a save: this field
    /// carries no `skip_serializing`, `Settings` derives `Serialize` beside
    /// `Deserialize`, and `write_settings` / `write_settings_atomic` rewrite the
    /// WHOLE document from the struct — so KEPT, the key is re-emitted on every
    /// settings save, and it is REMOVED, the field simply stops existing in the
    /// struct the writer serializes. Both readings were checked against the tree
    /// rather than assumed: a file seeded `"mailModeEnabled": true` still carries
    /// the key after a full `load_settings` → `write_settings` → read-back cycle,
    /// on the plain and the atomic path alike. The asymmetry is therefore about
    /// the SHIP, not about the next write: removal would change what the writer
    /// emits for every existing `settings.json` on the first save after the
    /// upgrade, and keeping it changes nothing at all. (The one way a KEPT key is
    /// lost is a writer that rebuilds the document field-by-field instead of
    /// round-tripping it — the frontend's `patch` spreads `{ ...settings, …changes }`
    /// and so preserves keys the TS type never declared, which is why this key
    /// reaches the writer at all despite being absent from `AppSettings`.)
    ///
    /// The rule the field used to enforce, recorded because it is the repo's fullest
    /// written argument for default-OFF and other docs cite it as such (see
    /// `docs/research/tray-presence-feasibility.md`, which names this as the
    /// precedent to copy):
    ///
    /// OFF WAS STABLE PERMANENTLY. A plain `#[serde(default)]` — so `false`: Mail
    /// was something a person turns on in Settings rather than something that
    /// appears under them. And the obvious-seeming reason to flip it to
    /// `default_true` once Mail ships is WRONG, so do not "correct" it now or in
    /// any branch that brings a mail surface back. The argument for flipping is
    /// that a released build shows the button, so a `false` default would hide a
    /// feature an upgrading person is using — and that is the same reasoning
    /// `session_naming_enabled` and `attention_alerts_enabled` use, which is what
    /// makes it look authoritative. It fails here because those two were ON for
    /// people who never wrote the field, whereas Mail is reachable ONLY through
    /// this switch: anyone using it has `"mailModeEnabled": true` written
    /// explicitly in their `settings.json`, because this field is serialized
    /// unconditionally (no `skip_serializing`; pinned by the round-trip below,
    /// which asserts the key is emitted even when the value is `false`). A serde
    /// default is consulted only for a MISSING field, so it can never override a
    /// stored `true`, and no upgrade can hide Mail from someone who enabled it.
    /// `default_true` would change the behaviour of exactly one population —
    /// people who never opted in.
    ///
    /// The gate itself — the switcher segment, `App`'s launch-mode effect, and the
    /// Space-to-Mail thread handoff — went with the surface and does NOT come back
    /// with the field. A stored `true` therefore means nothing today, which is the
    /// whole reason this docblock has to say so.
    #[serde(default)]
    pub mail_mode_enabled: bool,
    /// Which of the workspace modes the switcher renders FIRST and the app opens
    /// in: `"spaces" | "mail" | "chat"` — **`"mail"` is no longer a mode** (ADR
    /// 0145 deleted the email surface; `AppMode` is now `"spaces" | "chat"`), and
    /// the spelling is left as the history of the rule rather than a live union.
    /// A stored `"mail"` is still a permissive read that lands on Spaces — see the
    /// USE-site rule below and `modeForLaunch`'s kept fallback.
    /// `#[serde(default = "default_primary_mode")]` = `"spaces"`, the mode the
    /// app has opened in since before Mail Mode existed, so the default
    /// preserves today's behaviour exactly.
    ///
    /// **Settings is always the LAST segment** and is not expressible here —
    /// this key chooses between the WORKSPACE modes only.
    ///
    /// A permissive string read VERBATIM, the `theme` / `empty_state_animation`
    /// rule (no clamping layer): anything outside the three known values means
    /// Spaces, and that judgement lives at the USE site so a hand-edited typo
    /// cannot fail the whole settings load.
    #[serde(default = "default_primary_mode")]
    pub primary_mode: String,
    /// Whether the Chat segment is offered at all. Defaults to **`true`**.
    ///
    /// Deliberately the OPPOSITE default from `mail_mode_enabled`, which shipped
    /// `false` because Mail is unusable without live JMAP credentials and a
    /// button into an unconfigured feature is a trap. Chat needs nothing: its
    /// workspace directory is `create_dir_all`'d on first use and its tool
    /// allowlist is fixed. A feature that ships switched off is a feature that
    /// did not ship. (`mail_mode_enabled` is a DEAD GATE since ADR 0145 deleted
    /// Mail Mode; it is kept for its serde shape only, and this field's argument
    /// is the contrast it was written against.)
    ///
    /// The `true` default is safe for the reason `mail_mode_enabled`'s `false`
    /// is: a serde default is consulted ONLY for a missing key, so anyone who
    /// turns Chat off has `"chatEnabled": false` written to disk — and this
    /// field carries no `skip_serializing_if`, so the off-switch persists.
    ///
    /// LAST in the struct so the field order matches `src/lib/tauri/types.ts`'s
    /// `AppSettings`, whose last key is `chatEnabled`: that file's header makes
    /// the order contractual, and this branch had put the Rust field between
    /// `mail_mode_enabled` and `primary_mode` while the TS key went last.
    #[serde(default = "default_true")]
    pub chat_enabled: bool,
    /// Per-mode Chat configuration: model/thinking defaults, opt-in capabilities
    /// (file edits, shell, codemode, subagents, MCP), and dedicated file/shell
    /// access policy. Defaults to the safe sandboxed posture.
    #[serde(default)]
    pub chat: ChatSettings,
    /// Explicit ordering of workspace modes in the switcher (`["spaces", "mail", "chat"]`).
    /// `None` preserves pre-feature `primaryMode`-first ordering.
    #[serde(default)]
    pub mode_order: Option<Vec<String>>,
    /// Linux-only compatibility env vars (see [`LinuxSettings`]).
    #[serde(default)]
    pub linux: LinuxSettings,
    /// Whether pressing the window's Close button HIDES the app to the system tray
    /// instead of quitting it. **Opt-in: `false` by default.**
    ///
    /// WHY THE DEFAULT IS `false`, and why the answer to "should this be `true`?" is
    /// no even once a tray ships. This changes an interaction every user already
    /// has — the Close button — so the guideline the platform publishers write is
    /// the deciding authority, and Microsoft's Notification Area guidance is
    /// explicit: minimise-to-tray "is no longer recommended", it must be "optional
    /// and users must opt in", and apps should use the Minimize button rather than
    /// Close. D5 inherits all three clauses. A `true` default would make an upgrade
    /// silently repurpose a button that means "quit this window" in every other app
    /// on the desktop, on the strength of a checkbox nobody ticked — and the
    /// fail-closed probe behind it (`commands::tray`'s StatusNotifier table) means a
    /// desktop without a watcher would still quit, so the default would be a
    /// behaviour that differs per machine for no user-visible reason.
    ///
    /// **A serde `default` is consulted ONLY for a MISSING key, so it can never
    /// override a stored `true`.** That is what makes `false` here safe forever
    /// rather than merely safe until someone ships a tray: a person who turns the
    /// switch on has `"closeToTray": true` WRITTEN into `settings.json`, the key is
    /// emitted unconditionally (no `skip_serializing_if`, pinned by
    /// `config.rs`'s exhaustive round-trip literal), and every later load reads the
    /// stored value and never reaches this default. The default governs exactly one
    /// population — people who never touched the switch — which is the same argument
    /// `mail_mode_enabled`'s `false` and `chat_enabled`'s `true` both make from
    /// opposite ends.
    ///
    /// LAST in the struct so the field order matches `AppSettings`, whose LAST key
    /// is `closeToTray`: that file's header makes the order contractual between the
    /// two, and `chat_enabled`'s doc records what happens when the two drift.
    #[serde(default)]
    pub close_to_tray: bool,
    /// Whether the app registers itself to launch at login, and — on macOS and
    /// Windows — comes up in the system tray instead of on screen (Settings →
    /// General). **Opt-in: `false` by default.**
    ///
    /// WHY THE DEFAULT IS `false`, in the strongest form this struct has: turning
    /// it on writes an entry into the user's LOGIN ITEMS — a LaunchAgent plist under
    /// `~/Library/LaunchAgents` on macOS, a Run key under HKCU on Windows, an
    /// autostart desktop entry on Linux — and that entry **outlives the app**. Every
    /// other setting here is a fact ABOUT this document; this one is a fact about the
    /// desktop that survives uninstalling Archimedes. So a `true` default would
    /// register the app at login on a machine where nobody asked for it, and it
    /// would do it with a side effect no in-app control removes: this repo has NO
    /// uninstall path, so nothing in the app can clean up the entry after the fact.
    /// Turning it off DOES remove the entry (`disable()` is the whole removal
    /// story), which is why the switch has to be a switch and not a constant — but a
    /// default-ON value would mean most people never learn that, having never turned
    /// anything on.
    ///
    /// Corollary worth stating because it is the shape of this app's FIRST
    /// irreversible OS side effect: every setting here rolls back cleanly, because
    /// the only persisted change is a key in `settings.json` this app owns. This one
    /// does not. Reverting the switch leaves the entry behind on macOS and Linux and
    /// on every non-HKCU Windows install mode, so the default-OFF posture is what
    /// makes that a consequence of an explicit choice rather than of an upgrade.
    ///
    /// **A serde `default` is consulted ONLY for a MISSING key, so it can never
    /// override a stored `true`.** A person who turns it on has `"startAtLogin":
    /// true` WRITTEN into `settings.json`, the key is emitted unconditionally (no
    /// `skip_serializing_if`, and pinned in the bytes by
    /// `start_at_login_ships_off_so_a_pre_feature_file_launches_normally`'s clause
    /// (e)), and every later load reads the stored value and never reaches this
    /// default. No future release can unregister the app for someone who opted in.
    ///
    /// LAST in the struct so the field order matches `AppSettings`, whose LAST key
    /// will be `startAtLogin`: that file's header makes the order contractual
    /// between the two, and `chat_enabled`'s doc records what happens when the two
    /// drift. `#[serde(default)]` means a pre-feature file — no `startAtLogin` key at
    /// all — parses to OFF, so an upgrade registers nothing by itself.
    #[serde(default)]
    pub start_at_login: bool,
    /// Tokens remaining before the context window is full when automatic
    /// compaction starts. Missing and explicit-null values select 32k.
    #[serde(
        default = "default_auto_compact_threshold",
        deserialize_with = "deserialize_auto_compact_threshold"
    )]
    pub auto_compact_threshold_tokens: Option<u32>,
    /// Configured external ACP harnesses (e.g. Antigravity via `agy acp`).
    /// Each enabled harness contributes its models into the unified model
    /// catalog under `<harness.id>/<modelId>`.
    #[serde(default)]
    pub external_harnesses: Vec<ExternalHarnessConfig>,
    /// The lever client's OWN sub-document (Settings → Sync), and the ONLY part of
    /// `Settings` that syncs.
    ///
    /// WHY A SUB-DOCUMENT AND NOT THE WHOLE STRUCT. lever stores this value as an
    /// opaque `json.RawMessage` it never opens — "lever is a dumb store here and
    /// stays one… it is the CLIENT's boundary" — so the client chooses what to
    /// travel, and choosing everything would push the app's entire configuration
    /// (API keys in `providers`, every MCP server's command line, the file policy)
    /// to a second machine on FIRST use, which is not what anyone asked for and is
    /// not recoverable from the far side. [`LeverSettings`] is the whole of it.
    ///
    /// LAST in the struct so the field order matches `src/lib/tauri/types.ts`'s
    /// `AppSettings`, whose last key is `externalHarnesses`: that file's header
    /// makes the order contractual between the two, and it is OPTIONAL THERE
    /// (`lever?: LeverSettings`) for the same reason `linux?` is — nine
    /// hand-written `AppSettings` literals across six test files, plus
    /// `DEFAULT_SETTINGS` in the fixture, and a required key reddens all of them
    /// plus two ratchets whose failure message is a key-set mismatch rather than a
    /// count mismatch.
    #[serde(default)]
    pub lever: LeverSettings,
}

impl Settings {
    /// The resolver's `enabled_tools` argument: `[]` means ALL, so an empty
    /// checkbox list is "no opinion" (`None`), never an empty allowlist.
    ///
    /// THE `None` IS THE WHOLE METHOD. The harness's convention is that an
    /// EMPTY `enabled_tools` list expands to every tool (the expansion lives in
    /// `subagent_flow.rs`'s `None` arm), so a user who has ticked nothing has
    /// not restricted anything — and handing the resolver `Some(&[])` would say
    /// the opposite: `narrow_gated` reads a non-empty `Some(list)` as an
    /// allowlist, intersects the definition's `tools:` against it, empties, and
    /// REFUSES the dispatch. Every Agent definition in the app would refuse on a
    /// fresh install. That is why this folds the empty case to `None` rather
    /// than passing the list through.
    ///
    /// DELIBERATELY NOT WIRED INTO `session/mod.rs`'s `StartEnv` mapping (the
    /// `if settings.enabled_tools.is_empty() { None } else { Some(…) }` at the
    /// native session start). That site is the SAME rule expressed inline, and it
    /// is a DIFFERENT leg — the `StartEnv` wire field, not the resolver's
    /// parameter — in a file ratcheted at zero headroom on code lines, where
    /// routing it through here would be a size-ledger diff for ZERO behaviour
    /// change. Do not "unify" the two to save three lines: the equality of these
    /// two normalisations is pinned by the tests on each leg, not by sharing a
    /// call. This method exists because the Agents modal leg needed the rule at
    /// all — it previously passed no gate whatsoever.
    pub fn enabled_tools_gate(&self) -> Option<&[String]> {
        (!self.enabled_tools.is_empty()).then_some(&self.enabled_tools)
    }

    /// Normalize legacy and hand-edited fields right after deserializing
    /// `settings.json` in [`crate::config::load_settings`].
    pub(crate) fn normalize_after_load(&mut self) {
        // A hand-edited file may carry a blank level (the frontend never
        // SAVES `""`): a blank level is "no level" — the same as `null`.
        if self.default_thinking_level.as_deref() == Some("") {
            self.default_thinking_level = None;
        }
        // The naming override follows the same rule but is deliberately
        // WIDER: an ALL-WHITESPACE key is blank too, so a hand-typed
        // value with a stray space is read as "no override" instead of a
        // model id that misses the catalog.
        if self
            .session_naming_model
            .as_deref()
            .is_some_and(|model| model.trim().is_empty())
        {
            self.session_naming_model = None;
        }
        // (ADR 0066) Fold the retired `subagentModels` map (ADR 0023) into
        // `agentOverrides` when `agentOverrides` is empty, then clear it.
        if self.agent_overrides.is_empty() && !self.subagent_models.is_empty() {
            self.agent_overrides = self
                .subagent_models
                .drain()
                .map(|(name, model)| {
                    (
                        name,
                        AgentOverrideFields {
                            model: Some(model),
                            thinking: None,
                            tools: None,
                        },
                    )
                })
                .collect();
        }
        self.subagent_models.clear();
        // Migrate renamed tool names (`mark_done` -> `mark_session_done`) in
        // saved tool allowlists so upgrading users keep session completion.
        migrate_renamed_tool_list(&mut self.enabled_tools);
        for override_fields in self.agent_overrides.values_mut() {
            if let Some(tools) = override_fields.tools.as_mut() {
                migrate_renamed_tool_list(tools);
            }
        }
    }
}

fn migrate_renamed_tool_list(tools: &mut Vec<String>) {
    let mut has_new = tools.iter().any(|t| t == "mark_session_done");
    let mut i = 0;
    while i < tools.len() {
        if tools[i] == "mark_done" {
            if has_new {
                tools.remove(i);
                continue;
            }
            tools[i] = "mark_session_done".to_string();
            has_new = true;
        }
        i += 1;
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            palette: None,
            pane_layout: Value::Object(Default::default()),
            default_trust_new_spaces: false,
            file_policy: FilePolicy::default(),
            web: WebSettings::default(),
            default_model: None,
            default_thinking_level: None,
            enabled_tools: Vec::new(),
            providers: Vec::new(),
            mcp_servers: HashMap::new(),
            font: FontSettings::default(),
            default_thinking_levels: HashMap::new(),
            subagent_models: HashMap::new(),
            agent_overrides: HashMap::new(),
            spinner_style: None,
            empty_state_animation: None,
            session_naming_enabled: true,
            session_naming_model: None,
            session_naming_reasoning: None,
            attention_alerts_enabled: true,
            attention_alert_delay_secs: default_attention_delay_secs(),
            attention_alert_sound: default_attention_sound(),
            subagent_dead_bound_secs: default_subagent_dead_bound_secs(),
            mail_mode_enabled: false,
            // `true` — the opposite of `mail_mode_enabled` above, for the
            // reasons on the field: Chat needs no credentials to be useful.
            chat_enabled: true,
            primary_mode: default_primary_mode(),
            chat: ChatSettings::default(),
            mode_order: None,
            linux: LinuxSettings::default(),
            // OFF, like `mail_mode_enabled` above and for a related reason: it
            // changes an interaction people already have, so it is opted into
            // rather than acquired on upgrade. See the field's doc comment for the
            // Notification Area guidance D5 inherits.
            close_to_tray: false,
            // OFF, and harder than either one above: this is the only field here
            // whose `true` value writes an artefact OUTSIDE the app's own data —
            // an OS login entry that survives this app. See the field's doc comment.
            start_at_login: false,
            auto_compact_threshold_tokens: Some(
                archimedes_codes_harness::catalog::DEFAULT_AUTO_COMPACT_HEADROOM_TOKENS,
            ),
            external_harnesses: Vec::new(),
            // THE THIRD EDIT SITE, and omitting it is a COMPILE ERROR rather than
            // a silently wrong default: `Settings` deliberately does NOT
            // `#[derive(Default)]`, so this literal is exhaustive and a new field
            // cannot be added to the struct without a line here. See the field's
            // doc for why it is a sub-document and why `enabled: false` is the
            // shipping default.
            lever: LeverSettings::default(),
        }
    }
}

/// HAND-WRITTEN (do NOT `#[derive(Default)]` — a derived `Default` would
/// give `size_px: 0`, a second "default" that diverges from the serde
/// missing-field default of 14):
impl Default for FontSettings {
    fn default() -> Self {
        Self {
            size_px: default_font_size(),
            // The app default (a fresh settings file): Noto Sans for the
            // UI, Fira Code for code — both the `index.html` Google Fonts
            // families (the quoted CSS family names the frontend's
            // `applySettingsFont` splices into the `--font-sans` /
            // `--font-mono` stacks).
            ui_family: Some("\"Noto Sans\"".to_string()),
            code_family: Some("\"Fira Code\"".to_string()),
        }
    }
}

#[cfg(test)]
#[path = "tests/settings_document_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/settings_font_tests.rs"]
mod settings_font_tests;

#[cfg(test)]
#[path = "tests/settings_threshold_tests.rs"]
mod settings_threshold_tests;
