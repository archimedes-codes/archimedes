<div align="center">

<img src="public/app-icon-large.png" alt="Archimedes Desktop" width="96" height="96" />

# Archimedes

**Turn rough ideas into shipped code with structured AI workflows — a native desktop workspace with a built-in Task Board, visual agent pipelines, and parallel coding sessions.**

[![Latest Release](https://img.shields.io/github/v/release/archimedes-codes/archimedes?style=flat-square&label=release)](https://github.com/archimedes-codes/archimedes/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS-blue?style=flat-square)](#download--install)
[![Built with Tauri 2 + Rust](https://img.shields.io/badge/built%20with-Tauri%202%20%2B%20Rust-orange?style=flat-square)](https://tauri.app)
[![License: MIT](https://img.shields.io/badge/license-MIT-green?style=flat-square)](LICENSE)

[Download](#download--install) · [Structured Workflows](#from-idea-to-shipped-code-not-just-another-chat-box) · [Providers & Tools](#bring-any-model-any-tool) · [Build from Source](#build-from-source)

</div>

---

Most AI coding tools drop you into a blank chat box and hope for the best. You paste a vague idea, watch the agent wander off into your codebase, lose the spec twenty messages up, and start over in another terminal tab.

**Archimedes** gives you a **structured way to build with AI agents**. Instead of improvising every feature in an ephemeral chat thread, you guide ideas through a **Kanban Task Board** wired to a **Visual Workflow Pipeline** — moving work deliberately from rough thought, to research, to an approved spec, to implementation, to review, with the right agent, model, skill, and guardrails at every stage.

And under the hood, it's a fast, lightweight **native Rust + Tauri 2 desktop app** powered by our built-in agent engine ([Fulcrum](https://github.com/archimedes-codes/fulcrum)) — **zero external agent CLIs to install, no Electron bloat, and complete control over your models, keys, and local data.**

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

### Visual Workflow Pipelines & Automation
Design how you actually want software built — then let Archimedes run the playbook for you:
- **Node-based Workflows Canvas**: Lay out your own stages and allowed transitions on a visual graph. Bind each stage to a specific specialist `@agent`, `$skill`, model, and prompt template.
- **Automated stage handoffs**: Configure stages to auto-advance when an agent completes its work (`mark_done`), automatically handing the card off to the next stage's agent without babysitting every step.
- **Guardrails you control**: Turn on **Strict Workflow** mode to prevent cards from skipping required stages (no jumping to code before a spec exists), and set **auto-chain step caps and USD spend ceilings** per Space so autonomous pipelines never run away.
- **Reusable workflow library**: Save your best pipelines as presets, apply them to any repository in one click, or export and share them as JSON with your team.

### A Kanban Task Board Built for Agents
Your backlog, your specs, and your live agent runs live in one place — never scattered across sticky notes, chat scrollback, and browser tabs:
- **Drag a card, launch the stage**: Move a task into *Research*, *Spec*, or *Implement* and Archimedes launches a dedicated session pre-loaded with the card's context, stage instructions, and previous stage outputs.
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
- **Persistent, resumable & compact**: Full transcripts, tool calls, inline unified diffs, token counts, and live session cost persist in local SQLite. Automatic context compaction keeps long tasks moving smoothly, and prompt queuing lets you stack follow-up instructions while an agent is still working.

### Fast, Native & Safe by Default
- **Everything built in**: File reading, editing with inline unified diffs, search, shell execution, sandboxed JavaScript codemode, and web fetch/search all run natively through `fulcrum-harness` — no external CLI wrappers to juggle.
- **Granular permissions & sandboxing**: File writes stay confined to the Space folder, sensitive tool calls ask before running, elevated commands use an explicit sudo prompt, and trusted spaces can be toggled per project.
- **Quiet until you're needed**: Native OS attention notifications pull you back only when an unfocused session finishes or needs your decision.
- **Crafted to live in**: 7 curated light and dark palettes (**Default, Ayu, Catppuccin, Dracula, Everforest, Kanagawa, and Rosé Pine**), syntax-highlighted code blocks, unified diffs, and a guided 5-step onboarding flow on first launch.

---

## Bring Any Model, Any Tool

Archimedes is model- and gateway-agnostic. Bring your own API keys, corporate gateways, or local models — and mix different models per session or per subagent, complete with per-model reasoning/thinking-effort controls.

| Capability | Supported Out of the Box |
| --- | --- |
| **Model Providers** | OpenAI, Anthropic, xAI, OpenRouter, DeepSeek, Kimi, MiniMax, Z.ai, BigModel, Alibaba Cloud, Xiaomi MiMo, OpenCode Go/Zen, plus **any LiteLLM or custom OpenAI-/Anthropic-compatible endpoint** |
| **Authentication** | API keys, OAuth / OIDC login, Google Cloud ADC, and custom shell credential helpers |
| **Inline Mentions** | Type `$` for reusable skills, `@` for specialist agents, `#` for MCP servers, and `?` for Space files & directories |
| **Skills & Agent Packs** | Install, update, and remove community or team skill/agent repositories straight from Git URLs in **Settings → Skills & Agents** |
| **MCP Servers** | Connect local stdio or remote HTTP Model Context Protocol servers in **Settings → MCP** |
| **Web Search & Fetch** | Built-in keyless web search (DuckDuckGo) plus optional API-backed search providers in **Settings → Web Search** |

---

## Download & Install

Grab the latest installer from [**GitHub Releases**](https://github.com/archimedes-codes/archimedes/releases/latest):

| Platform | Available Installers | Notes |
| --- | --- | --- |
| **Linux** | `.AppImage`, `.deb`, `.rpm` | Ready to run; see [Linux Rendering & Troubleshooting](#linux-rendering--troubleshooting) if you hit a WebKitGTK GPU issue |
| **Windows** | `.exe` (NSIS installer) | Unsigned in current builds — click **More info → Run anyway** if SmartScreen prompts |
| **macOS** | `.dmg` + `.app` (universal) | Signed with a Developer ID certificate and notarized; one **universal** binary runs on Apple silicon and Intel. Updates in place via `.app.tar.gz` |

### First Launch
On first start, Archimedes opens a **5-step guided onboarding flow** to pick your color palette, connect a model provider, open your first Space, and optionally add skills and workflows. You can re-run it anytime from **Settings → General**.

### Signed In-App Updates
Open **Settings → Updates** and click **Check for updates** whenever you want to check for a new release. Archimedes never checks or downloads updates silently on launch, and every update payload is cryptographically verified with **minisign** before installation.

#### Fedora / other rpm hosts: import the signing key once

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
- **Node.js ≥ 22.19** and **[pnpm](https://pnpm.io)**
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
