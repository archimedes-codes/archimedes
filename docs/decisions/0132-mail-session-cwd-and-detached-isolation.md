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

## The allowlist sentence in decision 2 names `ask`, and `ask` is NOT in `MAIL_SESSION_TOOLS`

This claim is **current**, not a superseded one. The correction came from ADR 0135 (the Chat tenant) on 2026-12-05 and nothing since has moved it, so it is restated here as the standing position. Decision 2's parenthetical above is **left standing word-for-word as it was written on 2026-12-03** rather than repaired into something that never said it: the stale sentence is the evidence of what was believed and ruled when, and ADR 0102's own dated amendments are this repo's precedent for keeping a wrong sentence beside the note that corrects it. Read the two together — the sentence records what was ruled on 2026-12-03, and this section records what the code actually allows.

**CORRECTION, current — decision 2's parenthetical says "mail host tools + space-context + board + `ask` + web" and there is no `ask` in the constant.** `MAIL_SESSION_TOOLS` (`src-tauri/src/agent/session/mail_session.rs`) is **17** names — `list_mailboxes`, `search_mail`, `get_conversation`, `get_message_attachment`, `save_mail_draft`, `organize_mail`, `list_spaces_context`, `link_mail_to_space`, `list_board`, `get_task`, `create_task`, `edit_task`, `get_artifact`, `write_artifact`, `web_search`, `fetch_content`, `get_search_content` — and its own doc comment lists `ask` among the **deliberate exclusions**, with the reason *"so the Mail sidecar cannot deadlock on an unmounted `AskQuestionCard`"*; the constant's own test lists `ask` on the must-never-include list. `CONTEXT.md`'s **Mail Session** entry carried the same wrong `ask` and is corrected in place (a `docs/features/`-class page is rewritten; a merged ADR is amended, per ADR 0127's stated practice).

**Why the correction matters more than a typo.** The sentence is the only place a reader who does not open the Rust learns what a Mail Session can call, and the class of error is the dangerous one: it adds a verb to a security-relevant allowlist rather than dropping one. A plan written from this ADR's phrasing would have specified an `ask`-carrying Chat allowlist, and `ask` in a surface with no mounted question card is a **deadlock**, not a privilege hole — which is why the exclusion exists and why the reason has to travel with the name. The same measurement pass turned up a second stale security-relevant count, in `docs/features/permissions-model.md` ("ALL **28**" where the composed advertised set is **36** — the engine's 19 ++ this repo's 17); both are corrected by ADR 0135's commit, and neither was caused by the Chat feature — the feature's measure-when-you-need-it discipline is what found them.

**The rejection of a `cwd`-less session mode still stands, and ADR 0135 re-argues it on a ground this ADR did not have.** Recorded here because this ADR's *Considered Options* is where the reader meets it: ADR 0135 argues the same rejection from the marker row being written *after* the Worker exists, so the session's `cwd` is the only tenant marker present early enough to survive a crash between the two writes. That argument is a reason the dedicated directory is load-bearing, not merely convenient.

Condensed to one current statement under ADR 0140 (2026-12-11); its amendment stack is absorbed here. This ADR is NOT superseded and its `status` is unchanged: the dedicated `mail-workspace` canonical `cwd`, the zero-crate-release `StartEnv` narrowing, no Space registration plus the Detached-list exclusion, and both *Considered Options* rejections stand in full. What the absorbed 2026-12-05 correction moves is ONE name inside decision 2's allowlist parenthetical — `ask`, which `MAIL_SESSION_TOOLS` never contained and deliberately excludes — and the stale parenthetical is left standing exactly as written so the record of what was believed on 2026-12-03 survives beside its correction.
