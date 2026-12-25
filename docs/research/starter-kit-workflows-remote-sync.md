---
status: current
last-verified: 2026-12-25
verified-by: web research — 3 dispatched researcher angles + primary-source checks, 2026-12-25
task: tsk_b3d6d288-3378-4367-bdce-94d6db97a242
---

# Starter-kit rename and workflow remote synchronization

**Settled question:** How can Archimedes point its official starter kit at `archimedes-codes/workflows` and synchronize its workflow documents compatibly, without duplicate remotes or weaker workflow-file safeguards?

**Research context:** Read-only investigation in `/home/daniel/Coding/Archimedes/archimedes-workflows-starter-kit-sync`, branch `feature/workflows-starter-kit-sync`, based on `d748749d` (`origin/main`). No implementation or tests were changed or run.

## Executive Summary

Use **`https://github.com/archimedes-codes/workflows`** for every new official-kit offer, including onboarding, Settings, tests, and the README. For existing installations, explicitly recognize the legacy `archimedes-codes/skills` remote as the same kit and migrate/retarget it to the canonical URL rather than adding a second registry row.

Extend the existing Git-remote pipeline to discover `workflows/<slug>/workflow.json` and copy regular files into `~/.agents/workflows/<slug>/workflow.json`, with `installed_workflows` in the remote registry/DTO and the same install, update, stale-cleanup, remove, and cross-remote ownership model used for skills and agents. Do **not** reuse the upstream `scripts/install.sh` or introduce symlinks: Archimedes deliberately skips or refuses symlinked workflow files and directories. Destination writes and cleanup must preserve the existing slug and symlink guards.

The recommended compatibility behavior is an automatic, narrowly scoped registry migration for the exact legacy official-kit identity, while preserving the existing remote id and installed asset ownership. Collision behavior needs an explicit policy because current skill/agent installs overwrite same-named destinations before ownership is consulted.

## Findings

### 1. The canonical repository and old-name behavior

**Verified at 2026-12-25:** `archimedes-codes/workflows` is the canonical repository, default branch `main`, at commit `cd508c4d38854cf3081930fbf16a64b0816c34ea`. Its repository id is `1465641840`. The old `archimedes-codes/skills` web and API URLs redirect to the same repository id, and `git ls-remote` through either URL returned the same `HEAD` and `main` commit. This is working rename compatibility for Git and web clients, verified directly with `gh repo view` and primary GitHub API/HTTP checks.

At that commit the tree contains `skills/`, `agents/`, `scripts/install.sh`, and `workflows/ralph-full/workflow.json` (plus the workflow's README). The workflow document has `format: "archimedes.workflow"`, `version: 2`, and a slug-compatible directory name, `ralph-full`.

GitHub's rename documentation states that web traffic and `git clone`, `git fetch`, and `git push` to the old location continue to work after a rename. That compatibility does **not** update Archimedes' persisted registry URLs, display names, UI constants, or documentation. Current local update logic also retains `prev.url`, so an old registry entry remains pointed at the old spelling even though Git resolves it.

Sources:

- Repository commit: https://github.com/archimedes-codes/workflows/commit/cd508c4d38854cf3081930fbf16a64b0816c34ea
- Recursive tree: https://api.github.com/repos/archimedes-codes/workflows/git/trees/cd508c4d38854cf3081930fbf16a64b0816c34ea?recursive=1
- GitHub rename documentation: https://docs.github.com/en/repositories/creating-and-managing-repositories/renaming-a-repository
- Local registry/update behavior: `src-tauri/src/commands/skill_remotes.rs:56-84`, `:608-672`

**Migration implication:** redirects prevent immediate clone failure, but they are not a substitute for canonicalizing the app's own registry and UI. A new URL produces a different derived id (`archimedes-codes-workflows` versus `archimedes-codes-skills`), and the current duplicate check compares URL plus branch, so installing the new URL beside the old one can create two rows.

### 2. The upstream installer is not an Archimedes workflow installer

**Verified:** at `cd508c4d`, `scripts/install.sh` links skill directories into `$HOME/.agents/skills` and `$HOME/.claude/skills`, and links agent Markdown files into `$HOME/.config/opencode/agents`. It does not install into `$HOME/.agents/workflows`, `$HOME/.agents/agents`, or a project workflow directory. Its README describes **“Link, never copy”** and its bootstrap only covers skills and agents.

Sources:

- Installer: https://github.com/archimedes-codes/workflows/blob/cd508c4d38854cf3081930fbf16a64b0816c34ea/scripts/install.sh
- README: https://github.com/archimedes-codes/workflows/blob/cd508c4d38854cf3081930fbf16a64b0816c34ea/README.md#L75-L105
- Workflow document: https://github.com/archimedes-codes/workflows/blob/cd508c4d38854cf3081930fbf16a64b0816c34ea/workflows/ralph-full/workflow.json

Archimedes' Git-remote pipeline is separate: it clones into `<app_data_dir>/skill-remotes/repos/<id>`, stores metadata in `registry.json`, and uses regular file copies into `~/.agents`. Therefore the upstream script should not be executed or copied into the app-managed sync path.

### 3. Existing remote pipeline behavior and required workflow extension

**Verified:** `SkillRemoteDto` currently persists `id`, `name`, `url`, `branch`, `commit`, `installed_skills`, and `installed_agents`; the TypeScript DTO mirrors it. There is no asset-kind field and no workflow ownership list. `discover_repo_assets` only finds skills and agents. Install rejects repositories with neither asset kind. Update re-discovers assets and performs stale cleanup using the previous lists, while preserving the stored URL and branch. Remove deletes previously installed assets only when no other registry entry owns them.

Sources: `src-tauri/src/commands/skill_remotes.rs:37-50`, `:375-405`, `:432-519`, `:525-704`; `src/lib/tauri/types.ts:2312-2323`.

The workflow extension should therefore add a third discovered asset collection, `workflows: Vec<(String, PathBuf)>`, sourced only from `workflows/<slug>/workflow.json`. Each slug must pass the existing workflow slug rules. The registry/DTO should add `installedWorkflows: string[]` (with a serde default for old registry JSON), and Settings summaries should include workflow counts. Update/remove/stale cleanup should use previous and other-owned workflow slug sets just as skills and agents do.

The existing pipeline has important collision behavior that must not be accidentally described as safe ownership enforcement: install currently replaces same-named skill directories unconditionally and copies agent files over existing files; `owned_by_others` only protects later stale deletion. Workflow sync must define whether an existing user-owned or other-remote-owned workflow slug is overwritten, skipped, or reported. A safe initial policy is to refuse collisions with files not owned by the same remote rather than silently overwrite them; at minimum this choice must be made explicit and tested because the card requires ownership/collision behavior parallel to skills and agents without regressing them.

Sources: `src-tauri/src/commands/skill_remotes.rs:432-513`, `:534-541`, `:548-605`; `src/components/settings/GitRemotesCard.tsx:42-57`, `:84-92`.

### 4. Old official-kit detection and migration

**Verified:** Settings currently recognizes the official kit only by the old name or an old-URL substring. Onboarding and README references also use the old repository. A fresh new-URL install would not be recognized by the old detection expression, and an old registry entry would remain separate from a new-URL install.

Sources: `src/components/settings/GitRemotesCard.tsx:42-43`, `:223-227`, `:296-318`; `src/lib/onboarding.ts:7-8`, `:140-170`; `src/components/onboarding/OnboardingSkillsStep.tsx:95-103`; `README.md:98`.

Recommended compatibility rule:

1. Define one canonical official remote identity for both old and new GitHub spellings, with/without `.git`, and relevant GitHub URL forms. Keep this exact and repository-specific; do not treat arbitrary forks containing the old string as the official kit.
2. On registry load or an explicit migration command, recognize only the exact legacy official remote (`archimedes-codes/skills`, including its normal URL variants) and canonicalize its stored `name`/`url` to `archimedes-codes/workflows` and the canonical HTTPS URL. Preserve its existing id, branch, commit, timestamps, and installed asset lists so ownership and Settings actions remain stable.
3. Update the existing mirror's Git `origin` URL as part of that migration, or ensure the next update reclones from the canonical URL. Merely editing `registry.json` while leaving `origin` unchanged would still work through GitHub redirects but would leave stale configuration.
4. If both legacy and canonical rows already exist, do not blindly merge or delete either. Report/resolve the overlap explicitly; tests should cover this state so a migration cannot silently remove another remote's owned assets.
5. New installs use only the canonical URL. Existing installations receive tested migration behavior rather than relying on a redirect.

This is a recommendation/inference from the current code, not an existing implemented migration. The exact old/new URL variant set should be centralized rather than scattered substring checks.

### 5. Onboarding currently bypasses the Git-remote pipeline

**Verified:** the onboarding walkthrough prompt instructs an agent to clone/download the kit into a temporary directory and copy `skills/` and `agents/` into `~/.agents`; it asks before overwriting same-named files. Changing only `DEFAULT_SKILLS_REPO_URL` changes the prompt but does not make onboarding use `install_skill_remote`, and it currently does not install workflow documents.

Source: `src/lib/onboarding.ts:140-170`.

The scope decision for implementation is whether onboarding should remain an agent-guided manual installation or invoke the app's remote registry pipeline. To satisfy “a fresh official starter-kit install uses `archimedes-codes/workflows` everywhere it is offered” without expanding the change unnecessarily, update all offered URLs/copy and include the workflow document in the onboarding instructions only if onboarding remains manual. If onboarding is switched to the managed pipeline, it should call the same install/migration path so registry, Settings display, and ownership stay consistent. Reusing the upstream shell installer in either case is not appropriate.

### 6. Workflow discovery and save/delete safeguards

**Verified:** user workflows live at `~/.agents/workflows/<slug>/workflow.json`; project workflows live at `<space>/.agents/workflows/<slug>/workflow.json`. Discovery validates slugs, skips a symlinked `workflow.json`, requires a regular file, and bounds reads to 1 MiB. Save and delete refuse symlinked slug directories and symlinked workflow files. Delete removes the workflow file and only removes the slug directory if empty, preserving extra user files.

Sources: `src-tauri/src/commands/workflow_files.rs:23-44`, `:75-129`, `:145-262`; frontend parsing at `src/lib/workflowFile.ts:247-275` and `src/store/workflows.ts:161-233`.

A subtle existing behavior is that listing admits a symlinked **slug directory** but then applies the file-level symlink/regular-file/bounded-read checks to `workflow.json`. Save/delete refuse that slug directory. This reinforces why a symlink-based remote design is not compatible with the current library/write model.

App-managed regular-file copying can preserve discovery behavior, but remote sync must not bypass save/delete safeguards by using bare `remove_dir_all` or `fs::write` at a planted link. Reuse or extract shared guarded helpers so remote writes and stale cleanup enforce the same slug and symlink rules. Also note that the current guards check the final slug directory and file, not every ancestor; ancestor-link hardening is a separate pre-existing gap, not something this feature should silently claim to solve.

### 7. Recommended copy-versus-symlink decision

**Recommendation: app-managed copying of regular files.**

| Approach | Assessment |
|---|---|
| **Regular-file copy into `~/.agents/workflows/<slug>/`** | Compatible with existing discovery, bounded reads, save/delete guards, Windows/macOS/Linux behavior, and the existing remote pipeline's copy model. Requires explicit registry ownership, collision handling, and guarded stale cleanup. |
| **Symlink `workflow.json`** | Currently skipped by discovery and refused by save/delete. Requires a separate safe-link design and deliberate guard changes; not recommended for this task. |
| **Symlink the whole `<slug>` directory** | May be listed when its target file is regular, but save/delete refuse it and remove/stale cleanup cannot reuse normal workflow delete operations. It also reintroduces link-redirection and Windows privilege concerns. Not recommended. |
| **Run upstream `scripts/install.sh`** | Does not install Archimedes workflows and uses link-never-copy semantics for other asset types. Do not reuse. |

Sources: `src-tauri/src/commands/workflow_files.rs:75-94`, `:159-262`; `src-tauri/src/commands/skill_remotes.rs:1-7`, `:407-459`; upstream installer permalink above.

## Evidence

| Claim | Source | Credibility / status |
|---|---|---|
| Canonical repo is `archimedes-codes/workflows`; old name resolves to the same repository | GitHub API, `gh repo view`, Git `ls-remote`, observed 2026-12-25 | Primary source; time-sensitive observation |
| Upstream tree contains skills, agents, installer, and `workflows/ralph-full/workflow.json` | Commit/tree permalink `cd508c4d38854cf3081930fbf16a64b0816c34ea` | Primary source, pinned commit |
| Upstream installer links skills/agents and does not install workflows | Upstream `scripts/install.sh` at pinned commit | Primary source |
| Remote registry, DTO, update, ownership, and cleanup behavior | `src-tauri/src/commands/skill_remotes.rs` at local `d748749d` | Primary local source |
| Workflow discovery and symlink safeguards | `src-tauri/src/commands/workflow_files.rs` at local `d748749d` | Primary local source |
| Old kit appears in onboarding, Settings, tests, and README | Local frontend files and `README.md:98` | Primary local source |

All three researcher angles used primary web sources or direct local code inspection. No secondary blog or community claim is load-bearing.

## Unresolved Contradictions

None between the primary sources. There is a design tension, not a factual contradiction: the upstream kit says “link, never copy,” while Archimedes' workflow library deliberately rejects or skips links. The recommended resolution is to keep the upstream script out of the Archimedes-managed path and use regular-file copies owned by Archimedes' existing remote registry.

## Gaps

- **Collision policy remains a design choice for implementation:** current skills/agents install overwrites same-named destinations, while stale removal is ownership-aware. The workflow implementation must explicitly choose and test overwrite/refuse behavior for user-authored and other-remote-owned slugs; it should not claim stronger safety than it implements.
- **Onboarding mechanism:** decide whether to retain its manual guided install or route it through the managed remote pipeline. The URL/copy migration is required either way; managed installation avoids a second synchronization mechanism.
- **Existing dual-registry state:** no current installation was inspected. Tests must cover both legacy-only and already-duplicated old/new rows before any automatic merge is attempted.
- **Ancestor symlink coverage:** the workflow scanner/save/delete guards do not comprehensively lstat every ancestor of `.agents/workflows`; this is an existing separate hardening gap, not verified as fixed by this research.
- **Upstream rename permanence:** GitHub documents redirect compatibility, but no permanent guarantee or rename timestamp was established. The app should canonicalize its own stored identity rather than depend on redirects.
- **Validation still required:** no implementation, clone/install execution, workflow application test, or regression suite was run in this research-only session.

**Next step:** plan the canonical URL/registry migration and guarded regular-file workflow synchronization from this report, starting with tests for legacy remotes and workflow install → update → owned removal.
