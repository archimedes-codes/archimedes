---
status: accepted
date: 2026-12-09
superseded-by:
---

# A marker-table read error FAILS CLOSED and LOUDS: it never empties the hidden-set, because an empty hidden-set excludes nobody — and "empty on error" was never a choice anyone made

Seven production sites read a narrowed tenant's **hidden-set** — the set of session ids that must never appear in a list read — and swallowed a failed read into an empty set with `.unwrap_or_default()`. An empty hidden-set excludes nobody, so **one** refused marker-table read made **every** hidden session of **every** narrowed tenant visible to **every** list-level read, and nothing in the tree could tell that failure from "no tenant is wired". `mail/space_index` compounded it from the other side: it read `list_sessions` / `session_recency` raw with no exclusion at all, and its `recent_sessions` titles are rendered into text a model reads.

The owner ruled twice, and both rulings are load-bearing here: **(1)** a marker-table read error **FAILS CLOSED AND LOUD**, and **(2)** **all seven sites, in one branch** — not one per surface, because a partially-migrated tree is a tree where the leak still exists on a path nobody pinned.

**Evidence:** the card is **#95** ("Scratchpad persistence made two tenant leaks permanent"); its Leak 1 is the `space_index` title leak and its Leak 2 this ADR's subject, both recorded as follow-ups of [ADR 0138](0138-a-scratchpad-session-survives-a-restart-and-the-scratchpad-stays-out-of-the-session-list.md) before either was fixed here. `docs/roadmap/plan.md` — cited by ADR 0138's amendment as the place a plan can be wrong — **does not exist at this HEAD**, so there is no plan FILE for this card to cite and this ADR cites source comments and pins instead. That is NOT a claim that this card was unplanned or that `docs/roadmap/` is empty: the directory holds two TRACKED files at this HEAD (`compaction-recovery-hardening-follow-ups.md`, `frontend-component-extraction-follow-ups.md`), both durable follow-ups on unrelated subjects, and this ADR's own §The one absorb-with-a-log records a `tracing`-vs-`eprintln!` DEVIATION *from* a plan that has since been deleted on ship — `AGENTS.md` deletes a plan family when the branch lands, so a missing `plan.md` is the normal end state of a completed card and not evidence about it. Where the plan and the code disagreed, the **code is right**.

## The policy: fail closed AND loud, and the two rejected alternatives

The chosen shape is **not** the only defensible one, and the rejected alternatives are the payload of this ADR rather than decoration. Both were considered on evidence, and both fail on a different kind of evidence.

### Rejected: degrade-with-a-label (still resolve, show a warning line)

This is not a strawman — it is legitimate under OWASP ASVS **16.5.2**, which is "keep working, securely", and a product that rendered a warning strip while listing sessions would be defensible engineering. It is rejected on the specific fact that **it leaves the leak open**: it only NAMES the leak. Every hidden session of every narrowed tenant is still on screen and still resumable; the difference between this and the status quo is that a person now has a sentence explaining why their privacy boundary is not being enforced.

Two further citations close it. ASVS **16.5.3** (Level 2) forbids **"fail-open conditions"** outright, which is a level-2 requirement rather than a nicety. And CWE-636 names the motive this shape is always adopted under, exactly: **"wanting to 'fail functional' to minimize administration and support costs, instead of 'failing safe'."** That is a precise description of "still resolve, show a warning", and it is the reason the alternative is a category error here rather than a trade-off: the degraded state is not a working system with a note, it is the insecure state with a caption.

### Rejected: fail closed in Rust only, and leave the webview alone

This is the tempting one, because the Rust half is where the bug lives and the Rust half is where the fix is three `?` characters. It is ruled out by **measurement, not taste**, and the measurements were taken against the tree **before** this branch's last commit — which is why they are recorded with what changed after them.

As measured, before `9c1b36a4`:

- **`Promise.all` in `src/App.tsx` is all-or-nothing.** A rejected `listSessions` / `listSpaces` / `sessionRecency` discarded the two arms that resolved perfectly well and ran **none** of the four store writes.
- **`src/components/SpacesList.tsx` renders an AFFIRMATIVE FALSE empty state.** Its `views.length === 0` expression has **no loading term and no error term** in it, so it said `No spaces yet. Open a folder to get started.` about a database that had Spaces in it.
- **There was no retry anywhere, and no `ErrorBoundary` in the tracked tree.** `git ls-files | xargs grep -ln ErrorBoundary` returns **nothing** — zero tracked files. So there was no crash-catching net to fall back on either.
- **`bootSpacesLoaded` stayed `false` forever**, so the first-run onboarding trigger never fired.

Taken together those four are not a degraded experience, they are a **lockout**: a blank sidebar, an affirmative lie about the database, no way out but quitting and relaunching, and an onboarding wizard that never offers itself. A Rust-side "the read failed, return an error" would have landed on exactly that.

**What `9c1b36a4` changed**, so the above is not read as the current state: the boot fetch moved into a new `src/store/appBoot.ts` that owns the trio, the three writes' ORDER (ADR 0075 needs the recency map before `setSpaces`) and the rejection, recording `describeIpcError(err)` in a new `error` field instead of swallowing it. A new `src/components/BootErrorBanner.tsx` mounts at `App`'s root carrying an `IpcErrorLine` and a **Retry** whose path back into `App` is an explicit nonce. `SpacesList` gains a **third arm above its empty one**, keyed on that field. `App`'s local flag became `boolean | null` (`null` = not settled, `true` = resolved, `false` = rejected) so "still loading" and "the fetch rejected" are no longer the same value.

**What `9c1b36a4` did NOT change, and the reason is the whole point:** `Promise.all` is kept, **not** converted to `Promise.allSettled`. A half-populated store rendered as if boot had succeeded is the same class of lie as `No spaces yet.` over a database that has Spaces in it. So the all-or-nothing measurement above still holds and still rules out the Rust-only fix: **the loud half had to ship alongside the closed half, and that is why both are in one branch.** The error arm's own comment states the reason a second error line is not rendered inside `SpacesList` — `IpcErrorLine` forbids a second `getByRole("alert")` in a tree — so the arm carries the LABELLED sentence and the retry lives one level up, where the announcement is.

### The chosen shape, and where three independent sources converge

Fail closed on the guarantee, loud on the failure — with the *list rendering* treated as the non-essential function and the *exclusion* treated as the secure state.

- **XACML's third verdict.** A policy decision point that cannot evaluate answers `Indeterminate`, not `Permit` and not `Deny` — the standard's own vocabulary refuses to collapse "could not decide" into either outcome. An empty hidden-set is precisely a forced `Permit`.
- **NIST's *fail soft*.** "Selective termination of affected, **non-essential** system functions." The phrase is doing real work here rather than decorating the sentence: it is the reason this is not simply "abort everything". Rendering a session list is non-essential; the exclusion guarantee is the secure state. So a failed marker read terminates the affected list read, and nothing else.
- **OpenFeature.** "The default is chosen once, deliberately, by the app author, not inferred from 'the store returned nothing'." `.unwrap_or_default()` is exactly the inference the sentence forbids — the default was never chosen, it fell out of a type's `Default` impl.

The distinction those three are all making is already drawn in this codebase's own words, at `src/components/TasksBoard.tsx`: **"Loaded-but-empty is NOT the same state as never-loaded."** That comment is the in-repo precedent for exactly this distinction, and `9c1b36a4` cites it when it builds `SpacesList`'s third arm.

## "Empty on error" was NEVER a choice — the provenance, content-first

This section exists because a reader who believes `unwrap_or_default()` was a decision will argue with this ADR as though it were a policy dispute. It was not. Four commits produced it by **copying and widening**, and each step is anchored to text first, because this repo squash-merges and a branch-local hash is never the citation (`AGENTS.md`: when a hash is the *evidence* for a claim, quote the text verbatim before the hash goes).

1. **Written** — Mail Mode on Fastmail JMAP (#245). `src-tauri/src/agent/session/mod.rs`, inside the `list_sessions` `spawn_blocking` closure. The comment directly above the swallow is the one that indicts itself — quoted as WRITTEN at that commit, because the sentence has since been re-worded (the tree now reads *"a narrowed Session visible in the sidebar is one that can be resumed with the full coding toolset"*) while the line below it did not change:

   ```rust
   // leaves a Mail Session with NO `mail_sidecar` row, and a Mail
   // Session visible in the sidebar is a Mail Session that can be
   // resumed with the full coding toolset.
   let sidecar_ids = mail.mail_sidecar_session_ids().unwrap_or_default();
   ```

   The same commit also swallowed it at `src-tauri/src/commands/history.rs`'s `session_recency_core`, and that site's swallow was written in a **different and more thorough** shape, under a comment that shows the error being discarded on purpose:

   ```rust
   // A `None` mail service is not an error — it means no Mail
   // Session can exist, so the exclusion is empty.
   let excluded = mail
       .as_ref()
       .and_then(|mail| mail.mail_sidecar_session_ids().ok())
       .unwrap_or_default();
   ```

   The `.ok()` throws the `Result` away, and `.unwrap_or_default()` then supplies the empty set. Note what the adjacent comment does and does not say: *"A `None` mail service is not an error — it means no Mail Session can exist, so the exclusion is empty"* is a correct statement about **`mail: None`**, and the swallow is a separate act the comment never mentions. That conflation is the root of everything below.

2. **Copied verbatim** — per-Space Task Assistant sidecar and unified Select dropdowns. Two new sites, the identical spelling: `let task_assistant_ids = db.task_assistant_session_ids().unwrap_or_default();` in `agent/session/mod.rs`, and `let task_assistant_ids = db.task_assistant_session_ids().unwrap_or_default();` in `commands/history.rs`. Nothing was decided; a site was matched.

3. **Generalised** — Chat, a third Client Mode (#251). The same line grew two more tenants at both sites: `session_ids: db.task_assistant_session_ids().unwrap_or_default()`, `session_ids: db.chat_session_ids().unwrap_or_default()`, `session_ids: mail.mail_sidecar_session_ids().unwrap_or_default()`. By here the swallow is not one site's quirk, it is the shape of every `TenantFilter` construction in the tree — which is why the owner's second ruling was "all seven, in one branch".

4. **WIDENED** — compact Working tool groups, ephemeral Scratchpad (#256). This is the step that changed the blast radius, and it is the one to remember. `task_assistant_session_ids` became the union `hidden_space_session_ids`, at both call sites (`-session_ids: db.task_assistant_session_ids().unwrap_or_default()` → `+session_ids: db.hidden_space_session_ids().unwrap_or_default()`), and the union is three lines in `src-tauri/src/storage/db/scratchpad.rs`:
   ```rust
   pub fn hidden_space_session_ids(&self) -> Result<HashSet<String>, DbError> {
       let mut ids = self.task_assistant_session_ids()?;
       ids.extend(self.scratchpad_session_ids()?);
       Ok(ids)
   }
   ```
   **Both `?`s propagate, so the second `extend` never runs on a failure** — verified by reading the function at this HEAD, not by reasoning about it. But that is a fact about the *union*, and it is not where the widening bites: the swallow is OUTSIDE the function, on its return value. So before this branch, one tenant's refused read came back as `Err` at the `?` and became an empty set at the `.unwrap_or_default()` one layer up — **dropping TWO tenants' exclusions at once**, Task Assistant and Scratchpad. One table's failure hid the other table's sessions too.

So the shape arrived by imitation and then grew by one line. It was never a ruling, never argued, and never written down as a policy — which is why the codebase's word for it (next section) is a word that was already taken.

## The distinction that decides it: this codebase's "fail open" ALWAYS means UNWIRED

This is the strongest argument in the card, and it is quoted rather than paraphrased, because a paraphrase loses the word that makes the case.

`src-tauri/src/storage/db/tenant_filter.rs`, the `cwd_keys` field's docblock on `TenantFilter`:

> A tenant whose workspace does not resolve on disk passes `Some(vec![])` (or `None`): both are the fail-OPEN spelling, and neither may empty the list.

and `apply_tenant_exclusions`' docblock:

> An empty `filters` slice is a no-op, for the same reason the cwd variant states: an unwired tenant fails open on its own filter and excludes nobody.

`docs/decisions/0135-chat-as-a-third-narrowed-session-tenant.md`, in its section on the two resume guards:

> Both **fail open** when their tenant's backing store is unwired: with no database there is no marker, no stored `cwd`, and no session to resume

`src-tauri/src/agent/session/isolation.rs`, the `assert_not_chat_session` / `assert_not_scratchpad_session` docblocks:

> FAILS OPEN on an unwired `Db`, like [`Self::assert_not_task_assistant_session`]: with no database there is no marker to read.

**Every one of those is about a tenant that was never wired.** A `None` mail service, an unresolvable chat workspace, a `Db` that was never opened. **None of them names a WIRED tenant whose read FAILED** — a tenant with a database, with markers, with sessions to hide, whose evidence simply could not be fetched. That is the distinction the seven swallows erased, and it is the same conflation the `history.rs` comment in step 1 of the provenance chain above already committed in prose: correct about `mail: None`, then a swallow that applies to every error.

### The in-repo proof, which is a `?`

`fold_cwd_exclusions`, `src-tauri/src/storage/db/tenant_filter.rs`:

```rust
pub fn fold_cwd_exclusions(db: &Db, filters: &mut [TenantFilter]) -> Result<(), DbError> {
    if !filters
        .iter()
        .any(|f| f.cwd_keys.as_ref().is_some_and(|k| !k.is_empty()))
    {
        return Ok(());
    }
    let cwds = db.session_cwds()?;
```

Two lines after an empty-evidence short-circuit — the short-circuit that returns early precisely when there is nothing to exclude — sits `let cwds = db.session_cwds()?;`, in a function typed `Result<(), DbError>`. It **propagates**.

**If "empty on error" were the design, THAT `?` would be the anomaly**, not the seven swallows. In the very file that documents the fail-open rule, one read of the same evidence is propagated and seven elsewhere are swallowed — the propagated one is the rule the module states, and the seven are the deviation nobody reviewed. A design is what the honest site does, not what the majority of sites happen to spell.

## The empty-`filters` short-circuits are CORRECT and UNCHANGED

**Stated explicitly, because a reader scanning this ADR for "fail open" will otherwise conclude they were removed.** `tenant_filter.rs`'s early returns on an empty slice stay **exactly as they were**, byte-identical to the base:

- `apply_tenant_exclusions_by_cwd`'s `if filters.is_empty() { return; }`
- `apply_tenant_exclusions`'s `if filters.is_empty() { return; }`
- `fold_cwd_exclusions`'s `return Ok(())` when no filter carries a non-empty `cwd_keys`
- `cwd_matches`'s `if keys.is_empty() { return false; }`

An unwired tenant still fails open on its own filter and still excludes nobody. That rule is right and this ADR does not touch it: a `None` mail service means no Mail Session can exist, and refusing to render the list because Mail is switched off would be the lockout described under *Rejected: fail closed in Rust only* above. The defect was never the unwired case — it was that a WIRED tenant's failed read was **spelled the same way** as an unwired one, so the correct unwired rule was being applied to a case it was never written for.

Verified at this HEAD: `grep -rn "unwrap_or_default" ` over the four marker reads (`hidden_space_session_ids()`, `task_assistant_session_ids()`, `chat_session_ids()`, `mail_sidecar_session_ids()`) in non-test code returns **zero** hits. Every one now propagates.

## Why `space_index` NARROWS ITS OWN READ rather than taking a `TenantFilter`

Leak 1's fix could have reused the mechanism, and did not. Three reasons, in increasing order of finality.

**A `TenantFilter` cannot express "this Space".** The struct has exactly two fields — `session_ids: HashSet<String>` and `cwd_keys: Option<Vec<String>>` — and every verb in the module only **drops** rows: `retain` in the two `apply_tenant_exclusions*`, `extend` in `fold_cwd_exclusions`, and `cwd_matches`, which is path EQUALITY on a set of keys. There is no field, and no verb, that scopes a filter to a group of rows. It is **type-inexpressible**, not merely awkward.

**It would also be wrong even if it were written.** `SpaceIndex { db, remote_cache }` holds **no tenant identity** — nothing in the struct says whose sessions to exclude. And its two readers are Mail and Chat Sessions, each of which has `list_spaces_context` in its own allowlist (`agent/session/mail_session.rs` and `agent/session/chat_session.rs` both name it). So a filter built from the caller's own tenant would **exclude the caller's own sessions from a list the caller asked for**. The exclusion here is not "the caller's tenant"; it is the Space-scoped tenants — Task Assistant and Scratchpad — whose rows bucket into a Space's own `cwd` and cannot be told from an ordinary coding Session by `cwd` at all.

**And `commands/history.rs` already records that handing a filter down as a parameter was a defect once.** `session_recency_rows_filtered`'s docblock:

> Every id set is DERIVED here. That is what makes the parity with `list_sessions` structural rather than remembered: both sites now read the same three marker tables and the same two private workspaces, so neither can be left behind when a tenant is added — and the asymmetry this function used to carry (the Task Assistant read from the `Db` inside, the Mail set handed in as a parameter by the caller, **who could hand in a stale one**) is gone.

A `TenantFilter` handed to `space_index` from outside would reintroduce exactly that: a caller-chosen filter, with a caller-chosen staleness window, at a site that has no way to validate it.

### Narrowing cannot change matching at all

This removes the strongest remaining objection — "the feature needs to see all sessions" — by measurement. `grep -c recent_sessions src-tauri/src/mail/space_index/matcher.rs` returns **0**. Tier-1 matching consumes Space paths, git remotes and **Task** titles only: `match_git_remote(&entry.git_remotes, &corpus)` and `match_task_number(&entry.active_tasks, &corpus.task_numbers)`, against a `ThreadCorpus` whose fields are `sender_emails`, `sender_domains`, `subjects`, `combined_lower`, `tokens` and `task_numbers`. `recent_sessions` appears nowhere in it.

The exclusion is therefore applied to the **FIELD**, not to the snapshot. `sessions` is deliberately NOT filtered — `recency_map` is built from the same read, and filtering the vector would strip rows every future consumer of the snapshot other than `recent_sessions` still has a use for. And the read's own error propagates as a `MailError::Db`, with the site's comment naming the alternative it refuses:

> THE ERROR PROPAGATES, ON PURPOSE. `unwrap_or_default()` would be the fail-open shape — an unreadable marker table becomes "no tenants are hidden" and the leak returns silently

## Two deliberate crossings of an existing ADR's property, recorded rather than inherited silently

An ADR that hides these is worse than one that names them. Both are known costs of a decision taken elsewhere, taken here on purpose.

### The `MailError → DbError::Io` mapping

Two sites map a `MailError` onto `DbError::Io(std::io::Error::other(...))`: `src-tauri/src/commands/history.rs`'s recency read, and `src-tauri/src/agent/session/mod.rs`'s sidebar snapshot. The cause is mechanical — `mail_sidecar_session_ids` answers `Result<_, MailError>`, the enclosing functions answer `Result<_, DbError>`, and there is **no conversion between the two error types in either direction**.

**The cost, stated.** `history_call`'s whole design goal is **variant preservation**. Its own docblock in `commands/history.rs`:

> Two arms, and they mean different things: `Ok(Err(DbError))` is the database refusing, and each `DbError` variant keeps its OWN `HistoryError` kind through `From` — "SQLite refused" and "the disk failed" stay two answers on the wire (ADR 0063, Finding 20).

Mapping a mail-store failure onto `DbError::Io` makes it arrive at the webview as **`kind: "io"`** — precisely the kind-collapsing that code was built to avoid. `DbError::Io`'s Display is `"io error: {0}"`, so the sentence reads `io error: read mail sidecar session ids: mail database error: …`: the **origin** survives in the text even though the **variant** says "io". That is the trade, taken on a path that should never fire, and it is a knowing crossing of an ADR 0063 property rather than an oversight.

**Rejected: a fourth `DbError` variant (`Mail(String)`)**, which would be more precise. Ruled out by a recorded decision — `src-tauri/src/storage/db/advise.rs`, the `Err(e) => { … }` arm's comment:

> The other two arms have no `BoardError` equivalent — `BoardError` is a five-plus-refusal enum with no I/O carrier, and `DbError` stays three-variant so no `From<DbError>` may be added to it —

**That is line 490 at this HEAD**, and it is the near-hit to distinguish: line **208** in the same file says `DbError` stays three-variant "because it is the crate seam's type", which is a *rationale*; line **490** states the invariant **as a rule**. Cite 490. (Grep for `stays three-variant` if it moves.) It is also true mechanically: `DbError` is a public three-variant enum (`Sqlite`, `Io`, `Json`) with **two** exhaustive hand-written matches in `storage/db/errors.rs` — `From<DbError> for StoreError` and `From<DbError> for HostToolError` — and both would have to grow an arm mapping the new variant onto an `Io` carrier anyway, i.e. lossy twice over.

### The one absorb-with-a-log — and a DEVIATION from the plan

`SessionManager::live_chat_session_ids` (`src-tauri/src/agent/session/chat_session.rs`) became **fallible** — it used to return a bare `HashSet`, so its error was inexpressible twice over and both `DbError` and `JoinError` collapsed to `HashSet::new()`. Its one caller, `push_config_update` (`src-tauri/src/agent/session/router.rs`), **absorbs** the error rather than propagating it.

That is deliberate, and the reasons are a chain of recorded decisions rather than convenience: `push_config_update` returns `usize`; `save_settings`' docblock in `src-tauri/src/commands/settings.rs` rules the push *"BEST-EFFORT and deliberately unchecked: the file is already written by the time the push runs"*; and `src/lib/tauri/commands/settings.ts`'s `saveSettings` records that its rejection is contractually unobserved — so a propagated error there would turn every `patch` call into an unhandled rejection in the webview. A propagated error would fight all three.

**Record the deviation honestly: the plan said `tracing::warn!`, and `tracing` is NOT a dependency of this crate.** Measured at this HEAD: `grep -n tracing src-tauri/Cargo.toml` returns **zero** lines, and `grep -rn "tracing::" src-tauri/src` returns **zero** occurrences. The site therefore uses `eprintln!`, which is the crate's own convention (**31** occurrences in non-test code under `src-tauri/src`). That is a deviation from the plan, taken because the plan named an instrument the crate does not have; adding `tracing` to ship one log line would be a dependency decision this ADR is not the place to make.

**And the degradation is stated rather than left to the empty set.** An empty `chat_ids` does **not** hide anything — it makes `file_policy_for_push`'s `contains` branch never fire, so every live Chat Worker is pushed the user's **GLOBAL** `file_policy` instead of its narrowed `settings.chat` one. That is the **security** direction, not the privacy one, and it is what makes the log line worth writing: as the absorb site's comment puts it, *"silent fail-open is the defect, and a logged, attributable fail-open is the most this call site can do."* The leak is now visible in the log and is **not gone**.

## What is now pinned, by name

Located by **content**, not path — paths move, and the engine extraction has already moved files between crates.

**Storage layer** — `src-tauri/src/storage/db/tests/scratchpad.rs`, three pins:

- `the_hidden_set_is_the_union_of_both_marker_tenants` — the POSITIVE shape. Its docblock states why it is not decoration: *"without it the two failure pins below could be satisfied by a read that never reached one of the two tables at all."*
- `a_task_assistant_marker_table_read_error_is_an_error_not_an_empty_hidden_set` — Pin 1.
- `a_scratchpad_marker_table_read_error_takes_the_task_assistant_half_with_it` — Pin 2, on the OTHER table, which is what proves the union's widening (§"Empty on error" was NEVER a choice, step 4) rather than a single-table failure.

**Recency read** — `src-tauri/src/commands/history/tests/mod.rs`, one pin:

- `a_wired_space_scoped_tenant_whose_marker_read_fails_is_an_error_and_not_an_empty_marker_set` — the title IS the argument of this ADR: *"A WIRED tenant whose marker read failed is not the UNWIRED tenant."* It names the read it actually breaks: its fixture reaches `hidden_space_session_ids` alone, because `chat_cwd_keys` and `mail` are both `None` and so the other two id-set reads are never entered.

**Session layer** — `src-tauri/src/agent/session/tests/fail_closed.rs`, Pins 3/4/5:

- Pin 3 — `a_scratchpad_marked_session_is_absent_from_the_sidebar_snapshot`. Its second conjunct, `result.len() < all_session_count`, is required and not decoration: *"absence is satisfiable by a read that returned nothing at all"*, so counting the whole table first is what makes "absent" evidence of exclusion.
- Pin 4 — `a_failing_hidden_space_read_is_an_error_and_not_an_empty_exclusion`.
- Pin 5 — `a_failing_chat_marker_read_makes_the_push_snapshot_an_error`.

All three inject by a **second raw connection over a `DROP TABLE`** — the repo's only error-injection idiom, because `Db::conn` is private — and each asserts its **premise separately**, so a fixture whose drop silently failed to land reddens as a premise failure instead of passing for the wrong reason. The file is a new ADR 0113 mirror child costing its parent exactly **one** `mod` line.

**The two error-path pins at the push** — `src-tauri/src/agent/session/tests/chat_settings.rs`'s `a_failed_chat_marker_read_degrades_the_push_to_the_global_policy_loudly` (the WIRED consequence, driven through `push_config_update`; it lives there because `live_chat_session_ids` is `pub(super)` and an integration test cannot name it), and `src-tauri/tests/chat_worker_e2e.rs`'s `a_failed_chat_marker_read_is_reported_by_name_at_the_absorb_site`, which reads the absorb arm's own formatting out of `router.rs` so the assertion cannot drift from the production text. The first's docblock is explicit about what its green does NOT mean: the frame still DELIVERS, *"The leak is therefore visible in the log and no longer silent; it is not gone."*

**The `space_index` narrowing** — `src-tauri/src/mail/tests/space_index/reads.rs`'s `snapshot_filtered_excludes_space_scoped_tenant_session_titles_from_recent_sessions`.

**The boot loud-half** — `src/store/appBoot.test.ts` (including `on rejection the FOUR store writes stay UN-RUN, so the store is honestly unpopulated`, and a rejection in the THIRD arm costing the FIRST TWO arms' writes), `src/components/BootErrorBanner.test.tsx` (`offers a retry, and clicking it runs the boot fetch ONCE`), and `src/components/SpacesList.test.tsx`'s `a FAILED boot suppresses the empty-state sentence instead of asserting an empty database`.

### The mutation evidence — a pin that passes on the broken thing is worse than no pin

**Pin 2 was proven non-vacuous by temporarily mutating `hidden_space_session_ids` to swallow its own error**, which reddened it with `got Ok({})` — the exact fail-open, observed rather than argued. The mutation is **not** committed and is not recorded anywhere in the tree; the red was observed by hand at the time. That is honest about the evidence: this ADR records a measurement its author ran, not an artifact a reader can reproduce by command.

Why the check was worth doing is `AGENTS.md`'s rule, which this ADR leans on and quotes: **"A pin that passes on the broken thing is worse than no pin"** (`AGENTS.md`, and restated in `docs/agents/repo-gotchas.md`, whose item (c) is the same shape in another costume — *"A seam can be fully wired and return nothing"*)

The mutation that would reopen this is the one a tool generates on its own. PIT's `EMPTY_RETURNS` and `REMOVE_CONDITIONALS` mutators are **default-on** in that tool; **neither name appears anywhere in this repo's tracked tree** (`git ls-files | xargs grep -ln 'PIT\b\|pitest\|EMPTY_RETURNS\|REMOVE_CONDITIONALS'` returns nothing), so this is an argument about what such a run *would* produce, not a claim that one ran here. The point stands without it: a run aimed at `fold`-style propagation produces exactly this bug — turn a `Result` into its `Default`, or drop a conditional — and a pin that could not see that mutation would be worse than none, because it would report the guarantee as covered. The repo's own equivalent discipline is stated in `storage/db/tests/scratchpad.rs` itself: *"the mutation that would reopen this is on the propagation (`?` → `unwrap_or_default()`), not on the error's shape"* — which is why both fail-closed pins feed the arm from SQLite instead of from a hand-built `Err`.

## Out of scope, and why — so the next reader does not re-open them

- **The Scratchpad's own privacy.** This ADR does **not** decide whether a Scratchpad session *should* be hidden. The owner's ruling, given twice in this card's own thread and recorded here as the operator's words: *"scratchpad isnt supposed to be a private incognito session.. we dont care about that here."* (Spelling is the owner's, not corrected.) The ruling is **not** written into the tree today — it appears nowhere in this repo — so it is recorded HERE rather than cited, and the code's only surviving trace of the other side is ADR 0138's `for liar in ["incognito", "ephemeral", "not saved"]` loop in `agent/session/scratchpad.rs`, which asserts the built prompt claims none of the three. What is decided here is narrower and does not depend on that question: the mechanism honouring the marker tables fails **safely** whatever the policy on any given marker turns out to be. A future ruling to show Scratchpad sessions would be a change to what goes in the marker tables, not to this.
- **`fold_cwd_exclusions`' `is_subagent = 0` asymmetry.** `Db::session_cwds` filters `is_subagent = 0` while `list_sessions`' inline `cwd` test does not, so the fold can resolve fewer ids than the inline test would exclude. Recorded in `tenant_filter.rs`'s module header as **inherited shipped behaviour** — `history.rs` built its workspace id set from `session_cwds()` before this module existed — and pinned by an existing test, `the_subagent_row_in_the_private_workspace_is_the_two_paths_one_difference`. Untouched here.
- **Card #91's follow-up for a `docs/features/scratchpad.md`.** A different subject: ADR 0138's follow-up 4 records that the Scratchpad surface is still undocumented, and that card is about the documentation, not about this failure policy.

## Considered Options

- **Degrade with a label — resolve, show a warning line.** Rejected (§The policy). Legitimate under ASVS 16.5.2 and leaves the leak OPEN; ASVS 16.5.3 Level 2 forbids fail-open conditions, and CWE-636 names the motive exactly.
- **Fail closed in Rust only.** Rejected (§The policy), on measurement: all-or-nothing `Promise.all`, an affirmative-false empty state, no retry and no `ErrorBoundary` in the tracked tree, and `bootSpacesLoaded` stuck `false` — a lockout. `9c1b36a4` supplies the loud half, which is why the closed half and the loud half are one branch.
- **Make the filter distinguish "no hidden sessions" from "could not read the hidden set"** — a richer type, e.g. an enum the apply-verbs could branch on. Rejected as unnecessary once the reads propagate: an apply-verb handed an unreadable set has nothing sensible to do with it, and a type that lets a caller proceed on "unknown" re-opens the door this ADR closes. The distinction the sentence needs is carried by the `Result`, which already exists.
- **A fourth `DbError` variant (`Mail(String)`) instead of the `Io` mapping.** Rejected — `storage/db/advise.rs` line 490 records that `DbError` stays three-variant so no `From<DbError>` may be added to it, and the two exhaustive matches in `storage/db/errors.rs` would lose the precision anyway.
- **Convert the boot `Promise.all` to `Promise.allSettled`** so a partial boot still populates. Rejected: a half-populated store rendered as if boot had succeeded is the same class of lie as `No spaces yet.` over a database with Spaces in it.
- **A retry driven by an effect keyed on `useAppBoot.error`.** Rejected on a measurement, not a preference: it MEASURED **11,157** boot round trips (three IPC commands each) from ONE mount before it was killed, because `retryBoot` clears `error` and writes a message back across two tasks and the effect re-armed itself. `App` raises an explicit nonce only the Retry button can move instead.
- **`tracing::warn!` at the absorb site**, as the plan named it. Rejected as a DEVIATION (§The one absorb-with-a-log): `tracing` is not a dependency of this crate — zero in `src-tauri/Cargo.toml`, zero `tracing::` in `src-tauri/src` — so the site uses `eprintln!`, the crate's own convention.
- **A `TenantFilter` handed to `space_index` from its callers.** Rejected (§Why `space_index` narrows its own read): type-inexpressible for "this Space", wrong even if written (the struct holds no tenant identity and both readers would exclude their own sessions), and it would reintroduce the caller-supplied-stale-filter defect `commands/history.rs` records having removed.

## Consequences

- **A refused marker read now fails the whole list read.** That is the decision, and its cost is real: a database problem that used to cost privacy now costs the sidebar until it is fixed. The mitigation is that the failure is **attributable** — it arrives as an error naming the failing read rather than as a plausible-looking empty list — and on the boot path, as `9c1b36a4`'s banner with a Retry.
- **The `push_config_update` degradation is NOT closed, only made loud.** `live_chat_session_ids`' error is absorbed with an `eprintln!`, so a failed Chat marker read still pushes every live Chat Worker the GLOBAL `file_policy`. Closing it needs `push_config_update` to return something fallible, which fights `save_settings`' recorded best-effort contract. Recorded as a known residual in the direction that matters (security, not privacy), and pinned by `a_failed_chat_marker_read_degrades_the_push_to_the_global_policy_loudly`, whose green explicitly does not claim the leak is gone.
- **Two sites now report a mail-store failure as `kind: "io"`.** A webview that switched on `kind` to pick a recovery action would act wrongly on that one case. The origin survives in the Display text; the variant does not. Anyone who needs the variant to be right has to reopen ADR 0063 Finding 20 or `storage/db/advise.rs` line 490, not this ADR.
- **`space_index`'s `recent_sessions` now costs one extra marker read per snapshot.** The `hidden_space_session_ids` read is unconditional — unlike `fold_cwd_exclusions`, which skips its `session_cwds()` read when no filter carries cwd keys, because a Space-scoped tenant set cannot be skipped: the whole point is that `cwd` cannot tell these rows apart.
- **The union stays one function, so a THIRD Space-scoped tenant widens the blast radius again** exactly as it did at `6bfc6595`. The difference is now that a failure is an error rather than an empty set, so a new tenant inherits the guarantee instead of inheriting the leak. `the_hidden_set_is_the_union_of_both_marker_tenants` is the pin that would notice the union gaining a member without a pin.
- **No schema, wire or signature changed on any of these paths.** `session_recency_rows_filtered`, `session_recency_core`, `session_recency`, `list_sessions`, `push_config_update`'s `usize` and `save_settings`' contract are all untouched, and `SessionManager::list_sessions`' signature is unchanged because its closure's error type was already fixed by the `Ok::<_, DbError>(rows)` at the end of it — so no caller had to change to accommodate a propagating read.

## What each test proves

- `a_task_assistant_marker_table_read_error_is_an_error_not_an_empty_hidden_set` and `a_scratchpad_marker_table_read_error_takes_the_task_assistant_half_with_it` (`storage/db/tests/scratchpad.rs`) — a refused read of EITHER marker table is an `Err`, never an empty hidden-set. One table each: *"a pin that asserted only one of them would leave the other unguarded."* Both feed the arm by SQLite rather than a hand-built error, because *"the mutation that would reopen this is on the propagation (`?` → `unwrap_or_default()`), not on the error's shape."* The second is the mutation-verified one (§The mutation evidence).
- `the_hidden_set_is_the_union_of_both_marker_tenants` — BOTH tenants' ids come back, and a third row in the same Space carrying no marker is absent: the union is the MARKERS.
- `a_wired_space_scoped_tenant_whose_marker_read_fails_is_an_error_and_not_an_empty_marker_set` (`commands/history/tests/mod.rs`) — one marker read propagates out of the recency read instead of answering an empty set, and the function's title states the wired/unwired distinction this ADR turns on. **Its scope is one read, not three:** `session_recency_rows_filtered(&db, None, None)` passes no `chat_cwd_keys` and no `MailService`, so only `hidden_space_session_ids` is reached — reverting `chat_session_ids` or `mail_sidecar_session_ids`' propagator alone leaves this pin GREEN. The other two propagators are covered by the storage-layer pins above rather than by this one.
- `a_scratchpad_marked_session_is_absent_from_the_sidebar_snapshot` (`agent/session/tests/fail_closed.rs`) — a hidden id is absent AND `listed.len() < all.len()`, the second conjunct being what makes absence evidence of exclusion.
- `a_failing_hidden_space_read_is_an_error_and_not_an_empty_exclusion` — Pin 4, the card's Leak 2 at the sidebar read.
- `a_failing_chat_marker_read_makes_the_push_snapshot_an_error` — Pin 5; records its own two honest limits, that the `JoinError` half is untestable and that `pub(super)` keeps integration tests off the method.
- `a_failed_chat_marker_read_degrades_the_push_to_the_global_policy_loudly` (`agent/session/tests/chat_settings.rs`) — the wired consequence through `push_config_update`, set up with ONE live chat Worker and no coding Worker. It asserts a premise first — with the marker table intact the frame reaches that Worker (`assert_eq!(…, 1)`) and it holds its NARROWED `reads` (`Sandboxed`) — then drops `chat_sessions` over a second raw connection and re-pushes. The frame still DELIVERS (`assert_eq!(degraded, 1, …)`: `push_config_update` is best-effort by `save_settings`' own contract, so a failed read must not turn a SAVE that succeeded into a lost frame), and the chat Worker now holds the GLOBAL policy's `reads` (`Allow`) while its `settings.chat` one says otherwise. **Two honest limits of that green:** it observes the *policy*, never the log — nothing in it asserts on the `eprintln!`, so the loud half is carried by `a_failed_chat_marker_read_is_reported_by_name_at_the_absorb_site` below and not by this test; and it asserts nothing about the failed read costing another Worker its update, because there is no second Worker to cost.
- `a_failed_chat_marker_read_is_reported_by_name_at_the_absorb_site` (`src-tauri/tests/chat_worker_e2e.rs`) — the absorb arm's message names the failing read and the direction it degrades in, asserted by reading `router.rs`'s own source.
- `snapshot_filtered_excludes_space_scoped_tenant_session_titles_from_recent_sessions` (`mail/tests/space_index/reads.rs`) — Space-scoped tenant titles are absent from `recent_sessions` while the rest of the snapshot is unchanged.
- `a FAILED boot suppresses the empty-state sentence instead of asserting an empty database` (`src/components/SpacesList.test.tsx`) — the affirmative false is gone, and its neighbour's rail pin still passes only because `AppBootState.error`'s initial value is `null`.
- `on rejection the FOUR store writes stay UN-RUN, so the store is honestly unpopulated` and `a rejection in the THIRD arm costs the FIRST TWO arms' writes too (the all-or-nothing proof)` (`src/store/appBoot.test.ts`) — the measurement that rules out the Rust-only fix, pinned rather than remembered.
- `offers a retry, and clicking it runs the boot fetch ONCE` (`src/components/BootErrorBanner.test.tsx`) — the loud half has a way out, and it is not optional: an error line with no retry is a smaller lockout.