<div align="center">

<img src="public/app-icon-large.png" alt="Archimedes Desktop" width="96" height="96" />

# Archimedes

**Turn rough ideas into shipped code with structured AI workflows — a native desktop workspace with a built-in Task Board, visual agent pipelines, and parallel coding sessions.**

[![Latest Release](https://img.shields.io/github/v/release/archimedes-codes/archimedes?style=flat-square&label=release)](https://github.com/archimedes-codes/archimedes/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS-blue?style=flat-square)](#download--install)
[![Built with Tauri 2 + Rust](https://img.shields.io/badge/built%20with-Tauri%202%20%2B%20Rust-orange?style=flat-square)](https://tauri.app)
[![License: MIT](https://img.shields.io/badge/license-MIT-green?style=flat-square)](LICENSE)

[Download](#download--install) · [Structured Workflows](#from-idea-to-shipped-code-not-just-another-chat-box) · [Providers & Tools](#bring-any-model-any-tool) · [The Engine](#the-engine-archimedes-codes-harness) · [Build from Source](#build-from-source)

</div>

---

Most AI coding tools drop you into a blank chat box and hope for the best. You paste a vague idea, watch the agent wander off into your codebase, lose the spec twenty messages up, and start over in another terminal tab.

**Archimedes** gives you a **structured way to build with AI agents**. Instead of improvising every feature in an ephemeral chat thread, you guide ideas through a **Kanban Task Board** wired to a **Visual Workflow Pipeline** — moving work deliberately from rough thought, to research, to an approved spec, to implementation, to review, with the right agent, model, skill, and guardrails at every stage.

And under the hood, it's a fast, lightweight **native Rust + Tauri 2 desktop app** powered by **[Archimedes Codes Harness](#the-engine-archimedes-codes-harness)** — the agent engine this repo builds and ships itself: seven Rust crates, no Electron, no external agent CLI to install, and complete control over your models, keys, and local data.

---

## See It Running

<p align="center">
  <img src="docs/screenshots/board-v0.23.png" alt="The Archimedes Task Board: cards moving through Backlog, Research, Specify, Implement and Done, with a card in Implement carrying a live agent session, its session count and the cost that session has spent" width="960">
</p>

Cards move left to right through the stages you configure. Each one carries the sessions running against it and what they have cost — so a card in *Implement* shows its agent, its token spend and the button that advances it.

*Renders the app's real UI against synthetic data. [How these are made](docs/screenshots/) and refreshed per release.*

---

## From Idea to Shipped Code (Not Just Another Chat Box)

```mermaid
flowchart LR
    A["Backlog\nCapture the idea"] --> B["Research\nExplore codebase & options"]
    B --> C["Spec & Plan\nAttach durable spec to card"]
    C --> D["Implement\nBuild & test in Space"]
    D --> E["Review\nVerify diff & edge cases"]
    E --> F["Done"]
```

*An example pipeline — stages, transitions and bound skills are all yours to edit. Onboarding's **Default** workflow is **Backlog → Research → Specify → Implement → Done → Archive**, with Research, Specify and Implement set to *Continue when finished*; a Space you skip that step for starts from the seeded **Backlog → Research → Approved → Doing → Done → Archive** with every column manual.*

### Visual Workflow Pipelines & Automation
Design how you actually want software built — then let Archimedes run the playbook for you:
- **Node-based Workflows Canvas**: Lay out your own stages and allowed transitions on a visual graph. Bind each stage to a `$skill` that a Session launched from that column loads, plus an extra prompt prepended before it.
- **Automated stage handoffs**: Configure stages to auto-advance when an agent completes its work (`mark_done`), automatically handing the card off to the next stage's agent without babysitting every step.
- **Guardrails you control**: Turn on **Strict Workflow** mode to prevent cards from skipping required stages (no jumping to code before a spec exists), and set **auto-chain step caps and USD spend ceilings** per Space. Both are bounded even when you set nothing: an unconfigured Space gets **20 auto-advances and $10.00 per chain**, and a step bound of `0` refuses the first advance outright. One honest limit, stated in the editor too: the ceiling counts reported session cost, so a chain whose provider reports no figure is stopped by the step bound rather than the dollar one.
- **Reusable workflow library**: **Save** the pipeline you settled on as a preset, **Apply** it to another Space in one click, and **Export** / **Import** it as a `.workflow.json` you can put in a repo or send to a teammate.

### A Kanban Task Board Built for Agents
Your backlog, your specs, and your live agent runs live in one place — never scattered across sticky notes, chat scrollback, and browser tabs:
- **Drag a card, launch the stage**: Drag a task into *Research*, *Spec* or *Implement* and Archimedes launches a dedicated session carrying the card's title, body and artifact keys as a `<task>` block, plus the column's own skill and extra prompt — so the agent starts from the card, not from a blank prompt.
- **Durable task artifacts**: Research findings, design specs, implementation plans, and review notes attach directly to the task card as structured artifacts — so every downstream agent starts from the approved truth, not a noisy 100-message transcript.
- **Live status at a glance**: See directly on every card whether an agent is actively working, paused waiting for your input, or finished and ready for you to review and advance.

---

## Built to Back Up Your Workflow

### First-Class Specialist Subagents
Keep each stage's main context clean by delegating focused work to named specialists (`@explore`, `@reviewer`, or your own custom agent definitions) with dedicated prompts, model overrides, and tight per-agent tool allowlists:
- **Live visibility without clutter**: Active subagents appear nested right beneath their parent session in the sidebar with working, waiting, and queue badges.
- **Dedicated workspace**: Click any subagent to open its full-width view, inspect its stream, answer permission or clarifying-question prompts inline, queue follow-ups, or stop it cleanly.
- **Clean results in context**: Finished subagents render their full formatted findings directly inside the parent thread — and follow-ups sent in a finished subagent seamlessly route back to the parent session.

### Multi-Project Spaces & True Parallelism
- **Sandboxed Spaces**: Open every repository as its own Space with its own Task Board, workflow rules, file-access sandbox, trust policy, and session history.
- **Work in parallel across repos**: Run multiple live sessions simultaneously across different cards and projects. Switching tabs never pauses an in-flight agent — every live session runs in its own isolated Rust worker process.
- **Persistent, resumable & compact**: Full transcripts, tool calls, inline unified diffs, token counts, and live session cost persist in local SQLite. Automatic context compaction keeps long tasks moving smoothly, and prompt queuing lets you stack follow-up instructions while an agent is still working. A side panel beside every transcript keeps the running numbers in view — **cost**, **active agent time**, the branch you are on with its staged/unstaged/untracked counts, and the agent's own **Todos** checklist.

### Fast, Native & Safe by Default
- **Everything built in**: File reading, editing with inline unified diffs, search, shell execution, sandboxed JavaScript codemode, and web fetch/search all run natively through [Archimedes Codes Harness](#the-engine-archimedes-codes-harness) — no external CLI wrappers to juggle.
- **Granular permissions & sandboxing**: File writes stay confined to the Space folder, sensitive tool calls ask before running, elevated commands use an explicit sudo prompt, and trusted spaces can be toggled per project.
- **Quiet until you're needed**: Native OS attention notifications pull you back only when an unfocused session finishes or needs your decision.
- **Crafted to live in**: 8 curated palettes across 15 light/dark readings (**Default, Dracula, Everforest, Catppuccin, Ayu, Rosé Pine, Kanagawa, Material Expressive** — Dracula ships dark-only), syntax-highlighted code blocks, unified diffs, and a guided 5-step onboarding flow on first launch.

---

## Bring Any Model, Any Tool

Archimedes is model- and gateway-agnostic. Bring your own API keys, corporate gateways, or local models — and mix different models per session or per subagent, complete with per-model reasoning/thinking-effort controls.

| Capability | Supported Out of the Box |
| --- | --- |
| **Model Providers** | OpenAI, Anthropic, xAI, OpenRouter, DeepSeek, Kimi, MiniMax, Z.ai, BigModel, Alibaba Cloud, Xiaomi MiMo, OpenCode Go/Zen, plus **any LiteLLM or custom OpenAI-/Anthropic-compatible endpoint** |
| **Authentication** | API keys, OAuth / OIDC login, Google Cloud ADC, and custom shell credential helpers |
| **Inline Mentions** | Type `$` for reusable skills, `@` for specialist agents, `#` for MCP servers, and `?` for Space files & directories |
| **Skills, Agents & Workflow Packs** | Install, update, and remove skill/agent/workflow repositories straight from Git URLs in **Settings → Skills** and **Settings → Agents** — onboarding offers the [Archimedes starter kit](https://github.com/archimedes-codes/workflows), whose managed kit can include skills, agents, and workflow documents |
| **MCP Servers** | Connect local stdio or remote HTTP Model Context Protocol servers in **Settings → MCP** — config is also read from `~/.pi/agent/mcp.json` and `<project>/.pi/mcp.json`, project winning |
| **Web Search & Fetch** | Built-in keyless web search (DuckDuckGo) plus Brave, Tavily, Perplexity, SearXNG and Keenable in **Settings → Web search** |
| **External Harnesses** | Prefer an outside agent? Add any ACP-speaking CLI (presets for `agy acp` and `codex-acp`) in **Settings → Models** — its models join the same picker and its permission requests land in the same UI |

---

## The Engine: Archimedes Codes Harness

Everything above runs on an agent engine that lives **in this repo**, under `crates/` — not behind an API, not in a node_modules folder, not shelled out to a CLI. Seven Rust crates, 181 source files and **98,646 lines of Rust** (comments and blanks stripped), MIT-licensed and published to crates.io as `archimedes-codes-harness*` 0.12.x. It is the part people who evaluate desktop AI tools usually cannot see, and it is the part that decides what the app can honestly promise.

### What it is

The **tool loop, the provider clients, the tools, the sandbox and the MCP client** — and nothing else. It knows no windows, no tray and no UI: it decides what an agent does and streams back what happened. That split is not a style preference, it is a compile-time fact with a test behind it:

| Crate | What it owns |
| --- | --- |
| `…-core` | The in-process agent loop, the three provider wires, credentials & budgets, compaction, events, persistence traits |
| `…-web` | `web_search` / `fetch_content` / `get_search_content`, SSRF-safe fetch, PDF & content extraction |
| `…-coding` | The file/shell tools, the boundary + policy + permission gate, the Landlock sandbox, skills & agent discovery |
| `…-codemode` | The embedded QuickJS VM and its bridge — the sandboxed JavaScript the model writes |
| `…-mcp` | The MCP client: stdio + streamable HTTP, OAuth 2.1 with PKCE, server manager, proxy tool |
| `…-worker` | The out-of-process Supervisor↔Worker runtime, subagent orchestration, the desktop's full loop |
| `…-harness` | The umbrella: re-exports all six behind one name |

**No crate in that list depends on `tauri`, `rusqlite`, or the desktop package** — and the claim is enforced, not asserted. `crates/archimedes-codes-harness/tests/boundary_pins.rs` walks every engine crate's *code* (comments stripped) and fails on a single reference to the desktop's settings document, its UI framework, the SQLite driver or the desktop package — plus a manifest-level pin that fails if any of them is ever *declared* as a dependency, and a meta-pin that proves the search needles can actually match. Twelve tests, run at this commit:

```
running 12 tests
test no_code_reads_the_desktop_settings_file ... ok
test no_code_names_the_desktop_ui_framework ... ok
test no_code_names_the_sqlite_driver_or_the_desktop_package ... ok
test the_manifest_declares_no_forbidden_dependency ... ok
…
test result: ok. 12 passed; 0 failed
```

What the engine cannot do itself arrives as a trait the host implements, and every one of them has a real implementation in this repo — so none of these is a promise about a future API:

| Seam | Who satisfies it |
| --- | --- |
| `Store` — transcript & display persistence | `SessionStore` (desktop SQLite) and `IpcStore` (frames every call to the Supervisor, the sole writer) |
| `FulcrumPersistence` — durable rows | `Db` and `BatchingPersistence` |
| `Dispatcher` — subagent dispatch | `WorkerManager` |
| `TrustSource` — "is this Space trusted?" | `SqliteTrustSource` |
| `ProviderSource` — provider config & budget | `SettingsProviderSource` (reads `settings.json`; the engine never opens it) |
| `RenderRequester` — open a webview | `IpcRenderRequester` (forwards over Worker stdio) |
| `OpenRequester` — hand a URL to the OS | `DesktopOpenRequester` |

**That table is the whole reason the same engine can run headless, inside a mobile app, or in a test.** The two crates a mobile host builds on, `archimedes-codes-harness-core` and `archimedes-codes-harness-web`, are pinned here to declare no desktop or subprocess dependency. The seams whose drift would be silent are pinned by construction, not by signature comparison — `src-tauri/tests/fulcrum_seams.rs` builds a real `Db`, a real `WorkerManager` and a real `SqliteTrustSource` and asserts the trait is satisfied, because an impl nobody instantiates proves nothing.

### Why you should care, if you are deciding whether to download

- **It is the reason there is nothing else to install.** The 29 tools a Session sees are compiled into the binary you downloaded: `read` `write` `edit` `find` `grep` `ls` `bash` `sudo_exec` `codemode` `mcp` `subagent` `list_agents` `list_skills` `read_skill` `ask` `manage_todo_list` `web_search` `fetch_content` `get_search_content` `specstream_search`, plus the ten board/artifact verbs (`list_board` `get_task` `create_task` `edit_task` `move_task` `get_artifact` `write_artifact` `mark_done` `tag_task`). No `npx`, no plugin manager, no sidecar daemon.
- **It is why a session is a process, not a tab.** Each live session gets its own Worker process speaking JSONL over stdio, so switching tabs never pauses an agent and a crash takes down one session, not your work.
- **It is why the sandbox is real.** `bash` under the `Sandboxed` posture runs inside a **Landlock** ruleset installed in the child only (Linux), deny-by-default and add-only, with the kernel's access-right table pinned against `/usr/include/linux/landlock.h` at test time. `codemode` scripts run in QuickJS under a 256 MiB memory cap, a 256 KiB stack cap and a 300-second wall clock, and every nested tool call they make passes the same permission gate as a direct call.
- **It is why your keys stay yours.** No telemetry, no analytics, no crash reporting in the dependency graph. Everything — transcripts, diffs, token counts, cost — lands in one local SQLite file.

### Try it yourself

The engine is a normal Rust library, and the smallest honest program that drives a turn is short. This is **not** pseudocode: it was compiled and run against the published `archimedes-codes-harness-core` 0.12.12 from a scratch crate in `/tmp`, and the assertion at the end passes.

```toml
# Cargo.toml — the crates.io route, no path and no git pin
[dependencies]
archimedes-codes-harness-core = "0.12.12"
async-trait = "0.1"
futures-util = "0.3"
serde_json = "1"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

```rust
use archimedes_codes_harness_core::harness::{
    build_provider, CompactionConfig, FinishReason, Model, ModelCatalog, ModelRequest, NoopStore,
    Provider, ProviderError, ProviderEvent, RetryPolicy, ToolSpec, Usage,
};
use archimedes_codes_harness_core::{CoreAgentLoop, RpcEvent, ToolContext, ToolResult};
use futures_util::stream::BoxStream;

/// A scripted model: one text delta, then done. Swap this for `build_provider(&model)`
/// to talk to a real endpoint — same trait, wire chosen from `Model.api`.
struct ScriptedProvider;

#[async_trait::async_trait]
impl Provider for ScriptedProvider {
    async fn complete(
        &self,
        _req: &ModelRequest,
    ) -> Result<BoxStream<'static, ProviderEvent>, ProviderError> {
        Ok(Box::pin(futures_util::stream::iter(vec![
            ProviderEvent::TextDelta("hello from the engine".into()),
            ProviderEvent::Usage(Usage { input_tokens: 12, output_tokens: 5 }, Some(0.00012)),
            ProviderEvent::Done(FinishReason::Stop),
        ])))
    }
}

/// One tool the model may call. `ScriptAccess::Excluded` keeps it out of the
/// codemode sandbox's tool list; `Allowed` would expose it to scripts too.
struct ShoutTool;

impl archimedes_codes_harness_core::CoreToolExecutor for ShoutTool {
    fn execute(
        &self,
        _ctx: &ToolContext,
        params: serde_json::Value,
    ) -> futures_util::future::BoxFuture<'static, ToolResult> {
        let text = params["text"].as_str().unwrap_or("").to_string();
        Box::pin(async move { ToolResult::ok_text(format!("SHOUT: {text}"), None) })
    }
}

#[tokio::main]
async fn main() {
    let model = Model {
        id: "demo-model".into(),
        provider: "demo".into(),
        base_url: "https://example.invalid/v1".into(),
        api_key: String::new(),
        context_window: 128_000,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: false,
        thinking_levels: vec![],
        api: Some("openai-completions".into()),
    };
    let catalog = ModelCatalog {
        models: vec![model.clone()],
        default_model: Some("demo/demo-model".into()),
        compaction: CompactionConfig::default(),
    };

    // `NoopStore` drops the transcript; a real host passes its own `Store`
    // (the desktop's is SQLite) and resumes a session where it left off.
    let (session, mut handles) = CoreAgentLoop::builder(
        "demo-session", model.clone(), Box::new(ScriptedProvider), catalog,
    )
    .store(std::sync::Arc::new(NoopStore))
    .system_prompt("You are a terse assistant.")
    .retry(RetryPolicy::default())
    .tool(archimedes_codes_harness_core::CoreToolEntry::new(
        ToolSpec {
            name: "shout".into(),
            description: "Return the text in caps.".into(),
            parameters: serde_json::json!({"type":"object"}),
        },
        std::sync::Arc::new(ShoutTool),
        archimedes_codes_harness_core::ScriptAccess::Excluded("demo"),
    ))
    .build();

    let task = tokio::spawn(session.run());
    handles.send_prompt("Say hello.", vec![]).await.unwrap();

    // Wait for the turn to settle, then drain what it emitted.
    handles.settle_rx.changed().await.unwrap();
    let mut reply = String::new();
    while let Ok(event) = handles.events_rx.try_recv() {
        if let RpcEvent::message_update { assistant_message_event, .. } = event {
            if let Some(delta) = assistant_message_event["delta"].as_str() {
                reply.push_str(delta);
            }
        }
    }
    handles.close();
    task.await.unwrap();

    println!("{reply}");
    assert_eq!(reply, "hello from the engine");

    // …and the same construction against a REAL endpoint: this one line is the
    // only change between the fake above and a live model.
    let _live = build_provider(&model);
}
```

```console
$ cargo run
hello from the engine
```

Exit 0, assertion included. On stderr cargo prints its own two lines plus one the
engine logs when it resolves a wire — the same line a real session prints when it
picks its endpoint:

```console
harness: provider wire=openai-completions model=demo-model base=https://example.invalid/v1
```

Two things worth noticing in that snippet, because they are the engine's whole design in miniature: the **provider is a trait you implement** (so a corporate gateway, a local model or a test double are all the same code path), and the **loop is driven by channels you own** (`send_prompt`, `settle_rx`, `events_rx`, `cancel`), so hosting it is a queue-and-a-drain, not a framework.

Rustdoc for every published crate is on [docs.rs](https://docs.rs/archimedes-codes-harness-core/latest/archimedes_codes_harness_core/), and the crate's own `//!` module docs are where the non-obvious decisions live — why `rusqlite` is not a dependency, why the sandbox is installed in the child, why a `None` cost is never rendered as `$0.00`.

The engine is developed here and published from here — see [`docs/agents/publishing-crates.md`](docs/agents/publishing-crates.md) for the ceremony, and note that **the engine's `0.12.x` line and the app's own version line are independent on purpose**: `scripts/check-versions.sh` asserts every version-bearing engine crate under `crates/` agrees with the others and the app's three files agree with each other, and **refuses to compare the two**.

---

## Download & Install

**One command, macOS and Linux** — it detects your platform, downloads the right
asset, and on rpm hosts imports the release signing key so the in-app updater
works afterwards:

```sh
curl -fsSL https://raw.githubusercontent.com/archimedes-codes/archimedes/main/scripts/install.sh | bash
```

Read it before you run it — [`scripts/install.sh`](scripts/install.sh) is the whole
script, and it is deliberately *not* `curl | sudo sh`: root is requested once, for
a named command, after the download. To see the plan without touching the system,
add `--dry-run` (pin a version with `ARCHIMEDES_VERSION=vX.Y.Z` to stay fully
offline; unpinned, it makes one request to resolve `latest`).

Prefer to install by hand? The assets are below.

Grab the latest installer from [**GitHub Releases**](https://github.com/archimedes-codes/archimedes/releases/latest):

| Platform | Available Installers | Notes |
| --- | --- | --- |
| **Linux** | `.AppImage`, `.deb`, `.rpm` | Ready to run; see [Linux Rendering & Troubleshooting](#linux-rendering--troubleshooting) if you hit a WebKitGTK GPU issue |
| **Windows** | `.exe` (NSIS installer) | Unsigned in current builds — click **More info → Run anyway** if SmartScreen prompts |
| **macOS** | `.dmg` + `.app` (universal) | Signed with a Developer ID certificate and notarized; one **universal** binary runs on Apple silicon and Intel. Updates in place via `.app.tar.gz` |

### First Launch
On first start, Archimedes opens a **5-step guided onboarding flow** — *Models* (connect a provider) → *Theme* → *Workflows* (how Tasks & Workflows work) → *Skills & Agents* (install the starter pack) → *First Space* (open your repo). You can re-run it anytime with **Settings → General → Run onboarding**.

### Signed In-App Updates
Open **Settings → Updates** and click **Check for updates** whenever you want to check for a new release, or leave **Check for updates automatically** on (its default) and Archimedes checks quietly every 12 hours, 5 seconds after launch. An update is **never downloaded or installed without your click** — the check is a request to the release endpoint and nothing else. Every payload that does get installed is cryptographically verified with **minisign** before installation.

Turn the automatic check off in **Settings → Updates** (the row reads *Check for updates automatically*); it is stored locally, and no telemetry, analytics or crash reporting is bundled or sent anywhere.

#### Fedora / other rpm hosts: import the signing key once

`install.sh` above does this for you, verifying the fingerprint as it goes. This
section is for installing by hand.

The `.rpm` carries a second, **OpenPGP** signature of its own — distinct from the minisign `.sig` above, which signs the *download*. Fedora 45 and later set `%_pkgverify_level all`, so `rpm -U` — the exact command the in-app updater runs — refuses a package whose key it does not already trust, and the update fails with:

```
install-failed:rpm:package archimedes-… does not verify: no signature (exit 1)
```

Import the release key once and the in-app updater works like any other platform:

```sh
curl -fsSL -o /tmp/archimedes-rpm-key.asc \
  https://raw.githubusercontent.com/archimedes-codes/archimedes/main/keys/archimedes-rpm-key.asc
sudo rpmkeys --import /tmp/archimedes-rpm-key.asc
```

The `sudo` is not optional — rpm's keyring is `/usr/lib/sysimage/rpm/pubkeys/`, root-owned, so an unprivileged import fails with a permission error and the update still will not work.

The key is committed at [`keys/archimedes-rpm-key.asc`](keys/archimedes-rpm-key.asc) — a public key is meant to be public, and a raw URL is stable where a release asset's is not.

Verify what you imported before trusting it — `rpmkeys --list` prints the fingerprint, and it must be **`F3BC616FF837A07568B9AB1742BC78DD4DB3549A`** (`Archimedes Release Signing <rpm-signing@archimedes.codes>`). Until you do, install updates with `dnf install ./Archimedes-<version>-1.<arch>.rpm`, which skips the local-package check; the `.deb` and `.AppImage` paths need no key at all.

---

## Build from Source

### Prerequisites
- **Rust** — version is automatically pinned by [`rust-toolchain.toml`](rust-toolchain.toml) at the repo root (`rustup` installs it automatically)
- **Node.js ≥ 22.22.2** and **[pnpm](https://pnpm.io)** — the floor is `jsdom` 30's (`^22.22.2 || ^24.15.0 || >=26.0.0`), which `pnpm test` needs; `vite` 8 alone would accept 20.19 or 22.12. CI installs Node 22 on all three legs.
- **Platform dependencies**:
  - **Linux (Debian/Ubuntu)**: `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf xdg-utils`
  - **Linux (Fedora)**: `webkit2gtk4.1-devel gtk3-devel librsvg2-devel patchelf xdg-utils`
  - **macOS**: Xcode Command Line Tools
  - **Windows**: [Tauri Windows prerequisites](https://tauri.app/start/prerequisites/) (WebView2, MSVC build tools)

### Quick Commands

Everything runs from the repository root (both `pnpm` and the Cargo workspace live at the root):

```sh
# Install JS dependencies (and desktop icons/entry on Linux)
make setup

# Run the desktop app in dev mode (Vite HMR + Rust backend)
make dev

# Run the full validation bar (fmt, clippy, Rust tests, frontend build & tests)
make check

# Build an unsigned local installer bundle → target/release/bundle/
pnpm tauri build --no-sign

# Linux: build an unsigned AppImage and install it to ~/AppImages/archimedes.appimage
make install
```

> [!TIP]
> On Linux, `make install` preserves any existing `~/.local/share/applications/archimedes.desktop` so custom launcher flags survive upgrades. Pass `make install FORCE_DESKTOP=1` to regenerate it.

> [!NOTE]
> Looking for the project's architecture, terminology, or design decisions? See [`CONTEXT.md`](CONTEXT.md), [`AGENTS.md`](AGENTS.md), and [`docs/decisions/`](docs/decisions/).

---

## Linux Rendering & Troubleshooting

### GPU / WebKitGTK DMABUF Workarounds
If the window crashes on startup or stutters on Linux, WebKitGTK's DMABUF renderer is usually the culprit. Set **only one** variable matching your GPU:

| GPU | Variable | What it does |
| --- | --- | --- |
| **NVIDIA** | `WEBKIT_DISABLE_DMABUF_RENDERER=1` | Disables the DMABUF renderer entirely (fixes driver crashes) |
| **AMD / Intel** | `WEBKIT_DMABUF_RENDERER_FORCE_SHM=1` | Keeps hardware acceleration while switching buffer transport to shared memory |

```sh
# NVIDIA
WEBKIT_DISABLE_DMABUF_RENDERER=1 ~/AppImages/archimedes.appimage

# AMD / Intel (fall back to WEBKIT_DISABLE_DMABUF_RENDERER=1 if needed)
WEBKIT_DMABUF_RENDERER_FORCE_SHM=1 ~/AppImages/archimedes.appimage
```

To apply the variable to desktop-launched windows (not just terminal launches), persist it in systemd's user environment and log out/in:

```sh
mkdir -p ~/.config/environment.d
echo 'WEBKIT_DMABUF_RENDERER_FORCE_SHM=1' >> ~/.config/environment.d/archimedes.conf
# After re-login, verify the desktop session sees it:
systemctl --user show-environment | grep -E 'WEBKIT|ARCHIMEDES_DEBUG'
```

<details>
<summary>Technical details: why never both variables, and Fedora 41+ AppImage builds</summary>

- **Hierarchy, not equals**: WebKit checks `WEBKIT_DISABLE_DMABUF_RENDERER` first and returns early before reading `WEBKIT_DMABUF_RENDERER_FORCE_SHM`, so setting `DISABLE` makes `FORCE_SHM` dead code.
- **Any non-`"0"` value counts as enabled**: even an empty value (`WEBKIT_DISABLE_DMABUF_RENDERER=`) enables the switch. To disable explicitly, set `=0`.
- **Resolved once per UI process**: export the variable before launching Archimedes; changing it while running has no effect.
- **Filing a rendering bug**: reproduce with neither variable set first, then note whether setting the workaround or `=0` changes behavior.
- **Building AppImages on Fedora 41+**: `linuxdeploy`'s bundled `strip` cannot parse newer `.relr.dyn` ELF sections. `make appimage` / `make install` auto-set `NO_STRIP=1` on Fedora; when invoking Tauri directly, run `NO_STRIP=1 pnpm tauri build --no-sign`.

</details>

---

## Diagnostics

All application data and diagnostic files live in a single platform directory:

| Platform | Directory |
| --- | --- |
| **Linux** | `~/.local/share/archimedes` (or `$XDG_DATA_HOME/archimedes`; settings in `~/.config/archimedes`) |
| **Windows** | `%APPDATA%\archimedes` (`C:\Users\<you>\AppData\Roaming\archimedes`) |
| **macOS** | `~/Library/Application Support/archimedes` |

Inside that directory:
- **`archimedes.db`** — local SQLite database (Spaces, sessions, messages, task board). Private — do not attach publicly.
- **`diagnostics.log`** — lightweight always-on channel recording anomalies such as discarded tool calls or silent settlements (no conversation transcripts).
- **`crash-<timestamp>-<supervisor|worker>-<pid>.log`** — automatic panic backtraces (retained 30 days / max 50 files).
- **`supervisor.log`** (+ `.old`, rotated at 5 MB) — verbose Worker IPC and stderr protocol log, **only created when `ARCHIMEDES_DEBUG=1` is set before launch**.

```sh
# Linux / macOS
ARCHIMEDES_DEBUG=1 ~/AppImages/archimedes.appimage
```

```powershell
# Windows PowerShell
$env:ARCHIMEDES_DEBUG = "1"
Start-Process Archimedes
```

> [!CAUTION]
> **`supervisor.log` contains your conversation prompts, file paths, and resumed transcripts verbatim.** Review and redact sensitive lines before attaching it to a public issue.

<details>
<summary>Platform notes for Windows, Linux systemd sessions, and macOS</summary>

- **Linux desktop launches**: add `ARCHIMEDES_DEBUG=1` to `~/.config/environment.d/archimedes.conf` and re-login so icon launches inherit it.
- **Windows**: `FOLDERID_RoamingAppData` ignores a redirected `%APPDATA%` env var; release builds use the GUI subsystem (no console), so `crash-*-supervisor-*.log` is the panic trail.
- **macOS**: launch the binary inside the bundle (`ARCHIMEDES_DEBUG=1 /Applications/Archimedes.app/Contents/MacOS/Archimedes`) so shell env vars are inherited.
- **Older crash logs** (v0.3.0–v0.3.1) omitted `-<pid>` in their filename; search for `crash-*.log` to find all crash files.

</details>

---

## Codex via ACP

In **Settings → Models**, open **Add connection** if you already have connections,
then choose **Add Codex (codex-acp)**. Archimedes downloads and verifies pinned
copies of Node.js, the ACP adapter and Codex CLI in its local app data directory.
No global Node.js, npm or Codex installation is required. The first setup needs
internet access and several hundred MB of disk space.

Archimedes reuses your Codex login or starts browser sign-in. Once setup finishes,
pick a `codex-acp/<model>` in the session. Auto-approval starts off.

Select **Update or sign in to Codex** in the connection editor to install the
versions pinned by your current Archimedes release or sign in again. The same
version is reused. To use your own CLI, enter its absolute path in **Codex
executable override** (`CODEX_PATH`). Clear the field to restore the managed CLI.
Existing custom ACP connections keep their own commands.

## Releasing

> [!NOTE]
> The automated/agent-executable release procedure lives in [`docs/agents/releasing.md`](docs/agents/releasing.md). This section covers the human-owned signing setup, updater architecture, and local unsigned builds.

The app version lives in **three** files — `package.json`, `src-tauri/Cargo.toml`, and `src-tauri/tauri.conf.json` — and CI rejects any PR where they disagree (`scripts/check-versions.sh`).

**Release pipeline order**:
1. Bump all three version files and tag `vX.Y.Z` on a green `main`.
2. `.github/workflows/release.yml` creates a **draft** release and builds Windows (`.exe`) and Linux (`.AppImage`, `.deb`, `.rpm`) bundles alongside their `.sig` minisign signatures.
3. The `publish` job verifies every installer asset has a matching `.sig` (`scripts/check-release-signatures.sh`), generates release notes (`scripts/release-notes.sh`), composes and uploads `latest.json`, and publishes the release **last** (drafts 404 from `/releases/latest/download/latest.json`).
4. Do a final human pass over the GitHub release notes and refresh `latest.json`'s `notes` field so **Settings → Updates** displays the same summary.

<details>
<summary>Updater keypair setup, GitHub secrets, and pre-tag verification</summary>

With `createUpdaterArtifacts: true` in `src-tauri/tauri.conf.json`, every installer *is* its own updater payload (each ships with a sibling `.sig`; macOS uses `Archimedes_<version>_universal.app.tar.gz` — the CLI names the file on disk `Archimedes.app.tar.gz` and `tauri-action` renames the upload with the target it built — while `.dmg` has no `.sig` and is never an updater payload).

1. **Generate the minisign keypair**:
   ```sh
   pnpm tauri signer generate -w ~/.archimedes/archimedes-updater.key
   ```
   The password becomes `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Keep both halves safe — losing them breaks in-place updates for all installed copies.

2. **Commit the public key**: copy the entire contents of `~/.archimedes/archimedes-updater.key.pub` into `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`.

3. **Upload the two repository secrets**:
   ```sh
   gh secret set TAURI_SIGNING_PRIVATE_KEY < ~/.archimedes/archimedes-updater.key
   gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD
   ```

4. **Verify the keypair before tagging** (a mismatch is **warn-only** in CI and will publish unverifiable signatures):
   ```sh
   # Confirm the password decrypts the key:
   TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.archimedes/archimedes-updater.key)" \
   TAURI_SIGNING_PRIVATE_KEY_PASSWORD=… \
     pnpm tauri signer sign some-scratch-file

   # Confirm the key id matches the committed pubkey:
   base64 -d ~/.archimedes/archimedes-updater.key.pub | head -n1
   jq -r .plugins.updater.pubkey src-tauri/tauri.conf.json | base64 -d | head -n1

   # Confirm the signature embeds the same key id (bytes 2..9, little-endian):
   sed -n 2p some-scratch-file.sig | base64 -d | od -An -tx1 | head -n1
   ```

5. **The rpm signing key** — a SECOND keypair, and not interchangeable with the minisign one above. Minisign signs the *download* (the `.sig` in `latest.json`); OpenPGP signs the *package header*, which is what `rpm -U` verifies on Fedora 45+ (`%_pkgverify_level all`). Without it the rpm builds, publishes, downloads and verifies perfectly and then fails to install on every rpm host:

   ```sh
   # A dedicated key, no passphrase (CI reads the key itself, and a passphrase
   # would have to live in a second secret for no gain):
   gpg --batch --passphrase '' --quick-gen-key \
     "Archimedes Release Signing <rpm-signing@archimedes.codes>" rsa3072 sign never

   # The PRIVATE half is the secret — `gh secret set` has no --body-file, so the
   # file goes through command substitution and never through the terminal:
   gh secret set TAURI_SIGNING_RPM_KEY --repo <owner>/<repo> \
     -b "$(cat ~/.archimedes/archimedes-rpm-key.asc)"

   # The PUBLIC half is committed — a public key is meant to be public, and a raw
   # URL is stable where a per-release asset URL is not:
   gpg --armor --export <fingerprint> > keys/archimedes-rpm-key.asc
   # verify it is the PUBLIC block and not the private one before committing:
   grep -q "BEGIN PGP PUBLIC KEY BLOCK" keys/archimedes-rpm-key.asc
   ```

   `.github/workflows/release.yml` passes `TAURI_SIGNING_RPM_KEY` (and `TAURI_SIGNING_RPM_KEY_PASSPHRASE`, when the key has one) to the build job, and `tauri-bundler` signs the rpm during `tauri build` — before the minisign signature is computed over the final bytes, so nothing is re-signed afterwards. The publish job then **refuses** a release whose rpm is still unsigned (`compose-updater-manifest.sh --require-rpm-payload`), because an unsigned rpm is a release that looks complete and installs nowhere.

6. **Local unsigned builds**: run `pnpm tauri build --no-sign` (short-circuits before reading signing keys and emits no `.sig` files), or `make appimage` / `make install` on Linux.

7. **macOS releases** — signed and notarized on the `macos-latest` matrix row, which builds `--target universal-apple-darwin`. Six secrets, and the names matter more than usual because two of them are not what they look like:

   ```sh
   # The Developer ID certificate, base64'd. Export the .p12 WITH its private key
   # from Keychain Access ("My Certificates" → expand the entry → right-click the
   # KEY, not the certificate → Export), then:
   #   openssl base64 -A -in Certificates.p12
   #
   # ⚠ IF YOU EXPORT THE .P12 WITH OPENSSL INSTEAD OF KEYCHAIN ACCESS, ADD
   #   -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1
   # OpenSSL 3 and 4 default to PBES2 / PBKDF2 / AES-256-CBC with a SHA-256 MAC,
   # and macOS `Security.framework` cannot parse that container. `security import`
   # reports it as `SecKeychainItemImport: MAC verification failed during PKCS12
   # import (wrong password?)` — a WRONG DIAGNOSIS, and the reason this survives
   # every local check: `openssl pkcs12 -info` reads the AES container happily, so
   # the password verifies fine on the machine that made it. Hit live on the
   # v0.16.1 tag run, 25 minutes into the macOS build, after both arches had
   # compiled. Keychain Access exports the legacy shape, which is why the
   # recipe above is the safe one. Check a file you already have with:
   #   openssl pkcs12 -in Certificates.p12 -info -noout
   # `Shrouded Keybag: PBES2, PBKDF2, AES-256-CBC` is the bad shape;
   # `pbeWithSHA1And3-KeyTripleDES-CBC` is what the runner can import.
   # If the password that encrypted it is lost, the key and certificate can be
   # re-exported from the PEM pair without it — see docs/agents/releasing.md.
   gh secret set APPLE_CERTIFICATE < certificate.base64
   gh secret set APPLE_CERTIFICATE_PASSWORD   # the password you chose on export

   # The identity string, e.g. "Developer ID Application: Daniel Cherubini (TEAMID)".
   # Optional to the bundler (it infers it from APPLE_CERTIFICATE) but worth setting:
   # when present the bundler compares it against the imported identity and FAILS on
   # a mismatch, so a wrong certificate is a red build, not a mis-signed .app.
   # "Optional" is the bundler's view only — release.yml's skip gate tests all six
   # secrets and sets enabled=false if ANY is unset, so leaving this one out does
   # not get you an inferred identity, it gets you a green macOS job that builds
   # nothing and ships no Apple asset at all.
   gh secret set APPLE_SIGNING_IDENTITY

   # Notarization by App Store Connect API key. APPLE_API_KEY is the 10-character
   # KEY ID from the filename — NOT the key contents:
   gh secret set APPLE_API_KEY        # e.g. A3J8K7MK8N
   gh secret set APPLE_API_ISSUER     # the Issuer ID from App Store Connect
   # …and the .p8 body itself, under a name this repo invented (Tauri has no such
   # variable — it wants a PATH). The workflow writes this secret to
   # $RUNNER_TEMP/AuthKey_<APPLE_API_KEY>.p8 and exports APPLE_API_KEY_PATH.
   gh secret set APPLE_API_KEY_CONTENT < AuthKey_A3J8K7MK8N.p8
   ```

   If any of the five is unset the macOS job **skips and stays green** — no macOS asset means no secrets, not a failed build; the run prints which names are missing. To rehearse the macOS compile without touching a key, use `workflow_dispatch` (build-only mode appends `--no-sign`).

</details>
