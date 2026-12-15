---
status: accepted
date: 2026-12-15
superseded-by:
---

# Archimedes no longer carries an email client: the mail surface is deleted outright, the mail DATA stays on disk untouched, and ADR 0132's isolation property survives the deletion because the code that implemented it was not the only thing that needed it

## Decision

Archimedes has no email client. The email surface is **deleted**, not hidden behind a flag, not deprecated, not left reachable-but-dark:

- the mail backend, `src-tauri/src/mail/**` — **48 files**;
- its IPC surface, the **38** `commands::mail::*` registrations in `src-tauri/src/lib.rs` — four production files, `commands/mail/{accounts,ai,links,messages}.rs`, plus `mod.rs` and the three files of its `tests/` child — and `src-tauri/tests/mail_ipc.rs`;
- the mail **session tenant** — `src-tauri/src/agent/session/mail_session.rs` and its `MAIL_SESSION_TOOLS` allowlist;
- the **eight mail host tools** (`list_mailboxes`, `search_mail`, `get_conversation`, `get_message_attachment`, `save_mail_draft`, `organize_mail`, `list_spaces_context`, `link_mail_to_space` — ADR 0131's draft-only surface);
- the frontend, `src/components/mail/**` (23 files), the `src/store/mail*.ts` stores and their test siblings, `src/lib/mail*.ts`, the IPC client (`src/lib/tauri/commands/mail.ts`, `mailTypes.ts`), `EmailSection.tsx` and `src/lib/replyThreadHeaders.ts`, which matches no `*mail*` glob but is mail-only;
- **the mode itself**: `AppMode` narrows to `"spaces" | "chat"`, `DEFAULT_MODE_ORDER` in the same edit, and `mailModeEnabled` goes with it.

Archimedes stays what it is — a coding-agent desktop app. The email client becomes a **different product**, and this repository stops carrying it.

**Deleting rather than hiding is the load-bearing half.** A flag-off feature still has to be maintained: its commands stay registered so `scripts/check-commands.sh` keeps passing in both directions, its stores stay in the bundle, its allowlist stays pinned by a test, and every future change to `SessionManager` or the tenant filter has to ask whether mail still works. Measured at the strip's parent: `cargo test` 3554 passed, against **3369** after — 185 tests were the deleted mail tests and nothing else moved (the strip commit reported 3363; the two follow-up commits added six pins). That is the cost of the feature's test surface, and paying it is what buys the code's absence.

## What survives, deliberately: mail DATA

**Mail data is untouched.** ADR 0130 kept mail in its own database — `<app_data_dir>/archimedes/mail.db`, WAL mode, its own schema version, with **zero** mail tables in `archimedes.db` — so `archimedes.db` lost nothing when the mail code went, and **no migration and no `gate` pin is affected**. That is the whole reason this was a safe deletion rather than a data event, and it is ADR 0130's isolation argument being paid off twelve days after the decision that bought it: written 2026-12-03, collected 2026-12-15.

On an existing install, four things are **left on disk**:

- `mail.db`,
- `mail-blobs/` (the bounded attachment cache),
- `mail-workspace/`,
- the keyring / `email-auth.json` credentials.

Deleting a user's data is not this change's to do, and **there is no migration that would remove them**. A machine that used Mail Mode keeps its threads, its drafts, its attachments and its credentials after the app that read them stops existing; the email product can pick them up, and a person who wanted them gone can delete them. What the app no longer does is create, read, sync or sync-with those files.

The one place that survives as *code* is the exclusion filter below — it protects those rows and creates nothing.

## The isolation property that had to be preserved

ADR 0132 gave a Mail Session a private `cwd`, `<app_data_dir>/archimedes/mail-workspace/`, deliberately NOT registered as a `spaces` row, and its isolation story was: **a filter hid its rows.** Without that filter, a Mail Session classifies as a **Detached session** — its `cwd` matches no `spaces.path`, `src/lib/storedSessionRows.ts` partitions the snapshot by `archived` and live ids with no `cwd` filter at all — and there **"Reopen Space" opens `mail-workspace` as a tab and "Clear all" silently wipes the transcripts.**

The trap was that the strip deleted **the only reader that hid those rows**. ADR 0132's primary marker was the `mail_sessions` table and its backstop was the directory; both the table and the start path that wrote it went with the deletion, so on any machine that ever used Mail Mode, `archimedes.db` still holds `sessions` rows whose `cwd` is that directory and which **no tenant code exists to read**. They became indistinguishable from ordinary coding Sessions: listed by `list_sessions`, classifiable as Detached, resumable — and resuming one applies the **FULL** coding toolset to a session that was started with a mail allowlist that no longer resolves. The user-visible damage was therefore exactly what ADR 0132 predicted, arrived at by removing the feature rather than by breaking it.

**What was restored, and where the rule now lives.** The two `cwd` spellings (canonical and raw — a `sessions.cwd` column carries either) are owned by `agent/session/mail_workspace.rs`, a new child module beside its Chat twin `chat_workspace.rs`, down to the shape of the function. It inherits both of that module's constraints unchanged, and the second one is stronger here:

- it **MUST NOT create the directory**. A list filter runs on the boot path; creating `mail-workspace/` on a machine that never used Mail Mode would answer "a Mail Session once ran here" with a directory the filter itself just made.
- it answers `None` when the directory does not resolve, and `None` means **"no Mail Session ever ran here"**, NEVER "hide every row" — a filter that read an absent directory as "exclude everything" would empty the Spaces sidebar of every ordinary coding Session.

Matching is the `cwd_matches` **path-equality** rule in `storage/db/tenant_filter.rs`: never a prefix test (a `mail-workspace-room` Space would be caught by one), never a canonicalization of the row's own `cwd`.

**BOTH session surfaces push the leg**, because fixing one is not fixing it:

1. `agent/session/mod.rs`'s `list_sessions` filter block;
2. `commands/history.rs`'s recency read — `session_recency_core`, fed by `SessionManager::mail_workspace_cwd_keys()`, the exact twin of its Chat door and reading the same app-data-dir field.

The recency half landed second and that is the lesson worth keeping: after the first fix the row was invisible in the list and **visible in recency**, and the frontend files whatever reaches Detached sessions, so the damage survived on the surface that was never wired. `mail_workspace_cwd_keys` widened `pub(super)` → `pub(crate)` for the same reason its Chat twin is `pub(crate)` — the second filter site is outside `agent/session/` — and the manager door exists so the spellings are never re-derived at a call site.

**Both are pinned by tests proven discriminating**, and "discriminating" is the part that matters: stubbing either leg's keys to `None` reddens its test. `a_mail_workspace_row_is_hidden_from_the_list_read_by_the_mail_leg` (`agent/session/tests/chat_isolation.rs`) seeds the rows **straight into the table with no marker** — the permanent state now, not a crash window — asserts all three rows are present BEFORE the read, then asserts the two mail spellings are absent AND the ordinary coding row SURVIVES. `a_mail_workspace_row_is_hidden_from_the_recency_read_too` (`commands/history/tests/mod.rs`) is the same property on the recency surface. The second conjunct is what makes them evidence rather than vacuity: a filter that hid everything, or matched by prefix, would pass an absence assertion by emptying the list.

## What Chat loses: `list_spaces_context`

`list_spaces_context` went out **with the mail tools**, and that is a capability change and not a refactor — so it is recorded here rather than left as a diff line.

It was **not mail-shaped in substance**: it read `archimedes.db` through `SpaceIndex`, and nothing about it belonged to `mail.db`. But it reported a plain `archimedes.db` read failure as **`MailError::Db`** — a lie the moment mail was gone, because the only thing that could produce that error was no longer mail. The error type was the tool's only tenant tie, and it was a false one.

**Chat therefore advertises 19 tools where it advertised 25**, and the composed advertised set fell 36 → **29** (the engine's 19 plus this repo's 10 host verbs). The six names are five `MAIL_SESSION_TOOLS` members — `list_spaces_context`, `link_mail_to_space`, `list_mailboxes`, `search_mail`, `get_conversation` — plus `get_message_attachment`, which ADR 0132's decision-2 sentence never listed: the allowlist array at the strip's parent held 25 entries against the 17 that same ADR describes, so the six that left are the array's difference, not the doc's. `CHAT_SESSION_TOOLS` now has **19**, and `every_chat_session_tool_exists_and_excludes_forbidden_verbs` asserts 19, 29 and the seven forbidden verbs.

**If Chat's Space context is wanted again it is a NEW tenant-neutral tool, not a salvage of the old one.** The old one cannot be renamed back into service: its name, its error type and its allowlist membership all carry the mail tenant, and a `SpaceIndex` read that reports a non-mail failure as a non-mail error is the defect this section exists to prevent.

## `mergeMailTranscript` was MOVED, not deleted

`mergeMailTranscript` is the one mail-named symbol that did **not** go. Three non-mail tenants re-export it — `chat.ts` → `mergeChatTranscript`, `taskAssistant.ts` → `mergeTaskAssistantTranscript`, `scratchpad.ts` → `mergeScratchpadTranscript` — so deleting it with `mailAi.ts` would have broken three tenants that have nothing to do with mail. It now lives in `src/store/transcriptMerge.ts` as `mergeTranscript`, carrying its test cases with it, and **the three re-export names are unchanged**: no component calls the underlying spelling, and the helper is kind-agnostic over `Message` (ADR 0138's tenant-wide fold). A symbol named for a deleted feature that three live tenants depend on is a MOVE; renaming the aliases would have churned three tenants to satisfy a naming rule with no behaviour behind it.

## Relationship to ADRs 0130, 0131 and 0132: they stay `accepted`, and this ADR supersedes NOTHING

The three mail ADRs are **left `accepted` and unsuperseded**, and the `superseded-by:` key stays empty on all three.

They record decisions about a feature that no longer exists — **which is what an ADR is for.** Marking them `superseded` would say a later decision replaced their reasoning, and none did: ADR 0130's separate database is still why the deletion was safe, ADR 0131's draft-only ruling describes a tool set that is simply gone, and ADR 0132's isolation property is still being honoured by the filter above. Deleting the files is not available either, and this is not a close call: **no test, script or CI step reads `docs/decisions/`**, so an orphaned citation is silent forever, and the measured citation blast radius (AGENTS.md, at `4d9191a7`) is 3,976 lines outside the directory citing an `ADR NNNN` plus 93 full-filename citations — deleting mail ADRs would orphan 238+ of them with **no instrument able to notice**.

Read the four together and the division of labour is: **0130 / 0131 / 0132 are the record of what was decided while the feature existed; this ADR is the record of what happened to it.** An ADR that a feature's removal invalidated would be an ADR that was never worth writing.

## Consequences

- `<app_data_dir>/archimedes/` still holds `mail.db`, `mail-blobs/` and `mail-workspace/` on a machine that used Mail Mode, and holds none of them on one that did not. The app creates none of them; `mail_workspace.rs` is deliberately the first code in the tree that knows the name and is not allowed to materialize it.
- `AppMode` is `"spaces" | "chat"` and `modeForLaunch` **keeps** its unknown-value fallback on purpose: a stored `"primaryMode": "mail"` becomes a type lie on read, and dropping the fallback would strand exactly the Mail-primary person this change is otherwise careful about — they land on Spaces.
- `Settings::mail_mode_enabled` (`mailModeEnabled`) is gone as a *setting*, but the field's serde shape is why the deletion is safe for an upgrader: it was serialized unconditionally (no `skip_serializing_if`), so a person who enabled Mail Mode has the key on disk and the key is now simply unread. The `primary_mode` doc comment still names it as the three-value union it was; that comment is history of the rule, not a live claim, and it is left alone.
- **Chat's advertised capability dropped by six tools** (25 → 19), and the doc pages that quoted the old census are re-measured rather than hand-edited.
- Two entries die in `docs/agents/flake-registry.md` with their tests — the `mail::resilience::…` drain-bound flake and the `mail_ipc.rs` envelope flake. Neither file exists any more, so neither test runs; removing an entry is the honest move, and rewriting its evidence to describe a test that cannot fail would not be.
- `docs/features/chat-mode.md` is the one prose page whose **`verified-by` instrument list** pointed at mail code: it named `agent/session/mail_session.rs` (`MAIL_SESSION_TOOLS` at 17, which is where "no `ask`" came from — a Mail fact now carried by `chat_session.rs`'s own test) and `src/App.tsx`'s "three mode callbacks", of which two remain. Those are re-measured against this tree rather than hand-edited, and the page's own rule — "no test in this repo reads `docs/`, so those greps and symbol names ARE the instrument" — is what makes a stale list a false claim rather than a stale one.
- `docs/research/mail-mode-fastmail-design.md` is **kept** and re-statused `retired`, not deleted: it is the design record for a product that now lives elsewhere, and the `retired` value is this directory's established one for a gone feature.
- The email product inherits a question this repository cannot answer: whether it starts from an on-disk `mail.db` written by a schema it did not choose, and whether it must run a migration ADR 0130's owner never wrote.