---
status: accepted
date: 2026-12-03
superseded-by:
---

# Mail Sessions run in a dedicated `mail-workspace` cwd without registering a Space, keeping Spaces and Detached Sessions isolated

A **Mail Session** — an Agent **Session** started inside **Mail mode** (from the toggleable `⌘J` sidecar or by escalating an inline quick action) — runs inside the desktop's existing `fulcrum-harness` **Worker process** with three isolation rules:

1. **Dedicated canonical `cwd`:** `<app_data_dir>/archimedes/mail-workspace/` (created lazily if absent), never a coding **Space** folder.
2. **Narrowed prompt and tool allowlist via existing `StartEnv` fields:** `StartEnv.system_prompt = Some(mail_prompt)` (bypassing `build_main_prompt` and instructing the model to treat `<untrusted_email_content>` as untrusted data) and `StartEnv.enabled_tools = Some(mail_allowlist)` (mail host tools + space-context + board + `ask` + web; **no `bash` or filesystem tools**).
3. **No Space registration and explicit Detached-list exclusion:** Starting a Mail Session skips `db.upsert_space` and records a link row in `mail_sessions(session_id, account_id, thread_id, kind)`. Queries that enumerate **Detached session**s filter out `mail_sessions` so internal mail conversations never appear in Settings → Detached sessions.

## Why this shape

- **Zero `fulcrum-harness` crate release required.** `StartEnv.system_prompt` and `StartEnv.enabled_tools` already exist in pinned `fulcrum-harness = "0.12.1"`. Passing a dedicated empty workspace directory satisfies the engine's canonical-`cwd` contract while keeping the Worker completely isolated from user repositories and filesystem tools.
- **Preserves Spaces mode and Detached Sessions invariants.** Inserting `mail-workspace` into `spaces` would inject an internal app-data directory into the user's **Space** tab strip. Leaving it out of `spaces` *without* recording and filtering `mail_sessions` would classify every Mail Session as a **Detached session** (ADR 0016), where **Reopen Space** would open `mail-workspace` as a tab and **Clear all** would silently wipe Mail Session transcripts alongside closed Spaces.
- **Explicit bridge when code access IS wanted.** When a user clicks **"Open Session in `<Space>`"** from a **Space Link** bar, the Client intentionally switches to **Spaces mode**, selects `<Space>`, and starts a normal coding **Session** (`cwd = space.path`, cross-referenced in `mail_sessions`) so the Agent has full coding tools plus mail host tools to inspect code and draft a grounded reply.

## Considered Options

- **Add a `cwd`-less session mode to `fulcrum-harness`**: rejected — requires an engine crate change, new protocol/startup invariants, and a `crates.io` release to solve a problem already handled cleanly by a dedicated empty directory plus `StartEnv.enabled_tools`.
- **Bind Mail Sessions to the currently selected coding Space's `cwd`**: rejected — fails when no Space is open, couples unrelated inbox triage to whichever repository happens to be selected, and risks exposing `bash`/filesystem access to untrusted email content.

## Consequences

- Mail Sessions share the exact same **Worker process** lifecycle, event pipeline, transcript persistence, and thinking/tool-call UI components as coding Sessions.
- `spaces` remains strictly user-opened coding folders, and Settings → **Detached sessions** remains strictly coding Sessions whose Space tab is closed.
- A Mail Session cannot execute `bash` or read/write local repository files; crossing from Mail into a repository is always an explicit user-triggered Space handoff.
