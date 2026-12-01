---
status: accepted
date: 2026-12-01
superseded-by:
---

# The resolver is fed the **composed** tool surface; a definition can `narrow` to a **Host tool**, and the fourth `tool_specs()` read site is closed

**Shipped: `fulcrum-harness` 0.11.0** (fulcrum **PR #44**, tag `v0.11.0`), consumed desktop-side in **#232**. Two changes, one defect and one gap, both on the path that decides which tools a **Subagent** child is told it has.

1. **The fourth `tool_specs()` read site is fixed.** `worker/manager/subagent_flow.rs`'s empty-parent-list arm — the "`[]` means ALL" expansion — now composes `tool_specs()`' names **with the parent envelope's Host tool names** (deduped by name, first occurrence wins, mirroring `advertised_tool_specs`'s `seen` rule; the `subagent` / `list_agents` recursion guard still applied **last** and unchanged).
2. **`narrow` is host-aware.** `resolve_launch` and `resolve_agent_launch` take `host_tool_names: &[String]`, and `narrow`'s membership test is `tool_specs()` ⊎ `host_tool_names` — the **COMPOSED** set. This is the sentence ADR 0102's 2026-11-25 Amendment asked for verbatim: *"A future run that wants host-tool narrowing must feed `narrow` the composed set."* A definition's `tools: [get_artifact]` now yields `Some(["get_artifact"])`. The threaded source is `AgentLoop::host_tool_names()` — the registry entries the table does not carry, derived by the same rule `advertised_tool_specs` already applies.

**Deliberately NOT done: `ToolKey` is not widened.** Card **#45** stays open. A `permission:` block naming a Host verb still lands in `ToolKey::Unrecognized` and still produces no verdict, exactly as before this change. Every old sentence about the **`permission:`** half remains true and is not touched here; only the **`narrow`** half moved.

## The fourth read site — and that it was ACTIVE, not latent

ADR 0102 §2.3 censused **two** `tool_specs()` read sites (`advertised_tool_specs` and `list_tools`); its Amendment named a **third** (`harness/launch.rs`'s `narrow`). There was a fourth, and unlike the third it was not a corner a definition had to be written into — it was the **out-of-the-box configuration**. Five hops, each one individually reasonable:

| # | Site | What it does |
|---|---|---|
| 1 | `src-tauri/src/config/settings_types.rs` — `Settings::default()`'s `enabled_tools: Vec::new()` | The shipped default is an EMPTY list. Nobody chose this; it is what a fresh install has. |
| 2 | `src-tauri/src/agent/session/mod.rs` — `if settings.enabled_tools.is_empty() { None } else { Some(…) }` | Empty means "the user has no opinion", so the Session sends **`None`** as `StartEnv.enabled_tools`. |
| 3 | fulcrum `harness/dispatch.rs` — `parent.enabled_tools.map(…).unwrap_or_default()` | `None` collapses back to `[]` on the parent-side wire as `parent_enabled_tools`. |
| 4 | fulcrum `worker/manager/subagent_flow.rs` — `if wire.parent_enabled_tools.is_empty()` | The "`[]` = ALL" arm fires and expands to `tool_specs()` minus `subagent`/`list_agents` — **17 names, zero Host verbs**. |
| 5 | fulcrum `harness/loop.rs` — `advertised_tool_specs` | Filters the **composed** advertised set by that list. The Host verbs are in the composed set and absent from the list, so they are **un-advertised**. |

The child of a default-configured **Session** was therefore advertised **17** engine names and **no board verb, no artifact verb, no `mark_done`, no `specstream_search`** — a Subagent could not touch the board at all unless the user hand-ticked tools in Settings. That is the state of every install since F3. **It was active, not latent**: it needed no frontmatter, no override, no unusual setting — only a child.

## The asymmetry is the defect's signature

A parent with an **explicitly restrictive** `enabled_tools` list that **names** a Host verb takes the `else` arm at hop 4, which passes the parent's list down verbatim (minus the guard) — so that Host verb **does** reach the child. The permissive default takes the `if` arm and **loses** it.

> **The less restrictive setting produced the narrower child.**

That inversion is the whole reason this is a decision record and not a bugfix note. A reviewer reading hop 4 in isolation sees the documented harness convention ("empty = all") applied correctly to the documented input; the name "all" is what lied, because by then `tool_specs()` no longer meant "all the tools the child can be given" — it meant "all the tools **the engine** owns".

## How it got in: F3 moved the verbs out of the table and never touched the expansion

F3 — fulcrum's *"F3: Tasks leave the engine surface — `tool_specs()` goes 26 → 19, the desktop owns Tasks"* (landed in fulcrum `2026-11-25`) — relocated the board and artifact verbs from `tool_specs()` into the desktop's `host_tool_specs()`. The composition happened at every read site that already composed, and at this one it did not, because this one had no reason to. **The evidence is the diff of that commit for that file, and the evidence is quoted here rather than left behind a handle:**

> **F3's changeset for `src/worker/manager/subagent_flow.rs` is EMPTY — `git show <F3> -- src/worker/manager/subagent_flow.rs | wc -l` prints `0`** (run it in a **fulcrum** clone; it resolves no commit in this repo, which is why the figure is transcribed above rather than cited).

That is the whole of it — F3's changeset does not contain `subagent_flow.rs` at all, so no reviewer of that PR ever saw the line that was about to become wrong. Nothing reddened either: no test drove `launch.tools: None` **together with** an empty `parent_enabled_tools`, and the fixture could not have — `src/fixtures/worker.rs` hard-codes `parent_enabled_tools` as `["subagent"]` or `["bash", "read"]`, so no fixture arm can produce the input hop 4 reads. The engine's pin for this branch, `an_empty_parent_list_expands_to_the_engine_names_plus_the_parents_host_tools`, therefore builds its parent-side wire **inline** and its doc comment names that fixture limitation as the reason.

## The measurements, quoted verbatim

Squash-merges orphan hashes, so the figures are quoted as text rather than left behind a handle.

- **The defect, measured before the fix** — a temporary probe test (since **reverted**, so it is quoted here rather than cited) driven against the exact `subagent_flow.rs` shape with a registry carrying one Host entry:

  > `PROBE child_len=17 has_mark_ready=false`

  Seventeen advertised, and the one Host verb in the envelope not among them.
- **The fix's RED** (engine, same probe shape): `left: 17`, `right: 18` — engine names only, the Host probe absent. The length is the discriminator that separates "I drove the wrong branch" from "the fix is missing": 2 means the fixture arm, 0 means a non-empty all-guard list, 17 means this branch ran before the fix.
- **The narrowing's RED** (engine): `left: None`, `right: Some(["get_artifact"])` — the host-only `tools:` list emptying and widening to ABSENT.
- **The desktop e2e discriminator**: with the `tools: [write_artifact]` frontmatter line deleted from the fixture's `scout.md`, the child's `enabledTools` comes out `left: []` — proving the verb arrives **via the frontmatter** and not by inheritance (the parent's own `enabled_tools` in that case is `["subagent"]` and names no board verb).

## What the narrowing is, and what it is not

`narrow` grew a **second membership table**, not the courage to hand out an empty allowlist. Two rules survive untouched, and both are pinned:

- **ADR 0067's emptied-means-ABSENT rule is UNCHANGED.** A `tools:` list of names found in **NEITHER** table still empties, and an emptied list is still treated as ABSENT — which widens to the parent's set. That is the **typo defence**, and it is why this change had to be *composing a set* rather than *trusting a list*: from the resolver's seat, "narrow to Host verbs" and "a list of names I have never heard of" were previously indistinguishable, and guessing the difference is precisely what 0067 refuses to do. Composing the set removes the ambiguity instead of overruling the rule. Pinned by `a_list_of_names_in_neither_table_still_widens`.
- **The `subagent` / `list_agents` strip stays FIRST and UNCONDITIONAL** — a guard, not a filter, so it may not depend on the input. Pinned by `subagent_and_list_agents_are_stripped_even_when_the_host_list_names_them`.

The gap was **threading, not data**: `AgentLoop::tool_registry()` already held the composed set; `SubagentParent` simply did not carry the Host half. `host_tool_names: &[String]` is a **BREAKING source change** — both resolvers are `pub` — and `&[]` is the honest "this session has no Host tools" value, not a placeholder: it reproduces the pre-0126 narrowing exactly, which is what lets every existing call site keep asserting what it asserted before.

## Provenance — this was measured before it was fixed, and the card that called it latent was wrong in a specific way

**This defect was not discovered by the run that fixed it.** It is finding **(d)** of `docs/research/the-host-tool-seam-takes-data-but-nothing-supplies-it.md` (stamp `2026-11-26`, merged `f8567285`), which named the site, computed its consequence (*"a default-configuration Session's child Subagent session sees 17 of its parent's 26 tools and none of the seven board verbs"*), named the asymmetry, and closed with the instruction this ADR discharges:

> **Independent of registration; belongs on its own card.**

**ADR 0126 is that card** — the card the report asked for and that was never opened, five days after the report's stamp. Any claim that this was never measured, or that nobody had found it, is false and must not be written.

What went wrong is narrower and more instructive than a missed discovery, and the ordering matters. **Card #46 came first.** It was created `2026-11-25`, in the same sitting that shipped F3 and ADR 0102, was scoped to `narrow`, measured `narrow`, found `narrow`'s consequence conservative (the child inherits the parent's set rather than losing tools), and recorded the conclusion in its own words:

> **This is latent today, and that is the measured part.**

**The report came next** (`2026-11-26`) and named a **fourth** `tool_specs()` read site the card had not considered. That is where the wrongness lives: **the report named four sites, the card had been written against three, and card #46's "latent" premise was therefore wrong** — but wrong *as a side effect of its scope*, not as a misreading. Card #46's measurement of `narrow` is correct and still is; `narrow` genuinely needed unusual frontmatter to reach, so *"no user is affected yet"* was true **of that site**. The fourth site — the one the report named in the sitting after the card was filed — needed nothing at all: no frontmatter, no override, no setting other than having a child. It had been shipping broken on every default install since F3 reached this repo (fulcrum's F3, `2026-11-25`, consumed desktop-side by `adec7dbe` on `2026-11-26`) until **#232** on `2026-12-01` — **five days of exposure, and every install in it** — while a card in `research` carried the word "latent" about a *different* read site of the *same* table. The general lesson, and the reason this is written down rather than just fixed:

> **Measuring one read site of a shared table and reporting the *table's* gap as benign is a claim about four sites supported by evidence about one.** "Latent" scoped to a function is not "latent" scoped to a defect, and a card's title is what the next reader judges the whole area by.

## What each test actually proves (stated so nobody overclaims the pair)

- **`host_tool_names_names_exactly_the_registry_entries_the_table_does_not_carry`** (fulcrum, `harness/loop/tests/tools_enabled.rs`) is the pin that makes the **modal's list** and the **dispatch's list** the same set. It rests on two `registry.rs` facts: `builtins()` reads the table, and `host_entries` drops any spec whose name the table already carries. This is the only place the equivalence is pinned, because it is the only one that runs through a real loop.
- **`agent_definition_reports_and_the_dispatch_resolve_the_same_row`** (desktop, ADR 0068's parity pin) proves **resolver agreement GIVEN EQUAL INPUTS** and nothing more — both legs call a resolver directly, neither runs an `AgentLoop`. It hands BOTH legs the same host list on purpose; a different list per leg would compare a modal that *can* narrow to a board verb against a dispatch that cannot, and would fail for a reason unrelated to either production caller.
- **`an_empty_parent_list_expands_to_the_engine_names_plus_the_parents_host_tools`** and **`an_empty_parent_list_with_no_host_tools_expands_to_the_engine_names_alone`** (fulcrum) pin the fourth site's two arms — Host names composed in, and `vec![]` composing to the engine names alone.
- **`a_subagents_task_request_is_answered_in_the_child_and_not_the_parent`** (desktop `worker_e2e`) pins the frontmatter leg end to end across real Workers: the child's `enabledTools` is exactly `["write_artifact"]` **because the definition said so**.

## Consequences

- **Five durable docs that stated the old behaviour as current truth are corrected by this ADR.** `docs/features/permissions-model.md` §(f.2) and `docs/features/specstream-search-known-gaps.md` §5 (paragraph and heading) are **rewritten in place** to describe shipped behaviour — the standing practice for `docs/features/`, and §(f.2) has been rewritten inside before: `adec7dbe` wrote it, `89a65296` rewrote its tool-count sentence (the `FIGURE REPAIRED` note is that edit's scar tissue), and this is the third pass over the same section. [ADR 0102](0102-the-tool-registry-is-the-engines-sole-dispatch-authority-and-host-tools-arrive-as-data.md), [ADR 0121](0121-a-search-provider-is-host-tool-territory-and-the-search-providers-seam-is-rejected.md) and [ADR 0123](0123-user-supplied-tool-code-is-declined-the-registered-tool-surface-is-mcp-and-data.md) are on `main`, so `docs/decisions/` is **append-only** for them: each carries a dated supersede-by-reference note and **keeps its pre-fix sentence**, which is what append-only means. A later reader reaches the truth through the note; nothing is silently rewritten. The two classes are proved differently — `docs/features/` by a grep that must come back empty, `docs/decisions/` by a note-presence check — because a gate over the ADRs could only pass by violating the convention it is meant to protect.
- **`docs/research/*.md` are dated records and are NOT rewritten** — three of them state the old behaviour and stay as written (`mark-ready-host-verb-…`, `the-app-is-the-supervisor-…`, `specstream-search-integration-…`); rewriting a dated report destroys its evidentiary value. The one exception is the finding this ADR closes: `the-host-tool-seam-takes-data-but-nothing-supplies-it.md` §(d) gets an **appended** dated note, because "this finding is now fixed" is a fact about the finding's life, not a correction of its measurement.
- **The composed surface is 28 tools — 19 engine + 9 Host — not 26.** Older prose says 26; 26 predates `specstream_search` and was already stale at 27 on `main`. `agent/host_tools/tests/surface.rs`'s `the_nine_host_specs_are_disjoint_from_the_engine_advertised_set` is the census that keeps the Host half honest.
- **`enabled_tools` remains the control that reaches Settings; `narrow` is a SECOND, INDEPENDENT selector, and the word for what it does is REPLACE, not intersect.** The two axes answer different questions: `enabled_tools` decides what a **Session** is advertised, while `narrow` decides what a **definition's child** is given — and when a definition's `tools:` list survives `narrow`, `subagent_flow` hands that list to the child **VERBATIM** (minus the `subagent`/`list_agents` guard) and the inherited-parent leg is never consulted. So a definition does not pick from the parent's `enabled_tools`; it **replaces** that list. Two consequences follow, and both are shipped behaviour rather than accidents of this change:
  - **`narrow`'s membership test is not filtered by the parent's `enabled_tools`.** It reads `tool_specs()` ⊎ `host_tool_names`, and the Host half comes from `AgentLoop::host_tool_names()` — the loop's live **registry** entries, which `set_enabled_tools` never touches (`enabled_tools` filters **advertising**, not the registry). A name therefore survives `narrow` on the strength of being a real tool of this session, not of being ticked in Settings.
  - **Unchecking a Host verb in Settings does not stop a definition from handing that verb to a named child.** This is the pin this PR moves, stated as the counter-example it is: `a_subagents_task_request_is_answered_in_the_child_and_not_the_parent` gives the parent `enabled_tools = ["subagent"]` — which names **no** board verb — and the child still comes out `["write_artifact"]`, because the frontmatter said so. An intersection would have produced `[]`.
  - **The direction of the surprise, honestly labelled.** A definition can thus hand a child a tool its own parent Session was not advertised. That is not a widening of the **surface** — every name `narrow` admits is inside the composed set the Session's registry carries, and the recursion guard still holds — but it IS a second route to a child's tool set that Settings does not gate, and prose that implied otherwise ("which of those a definition may use") was wrong. It is also **pre-existing for engine names**: `Some(tools) => tools` verbatim long predates 0.11.0; what this change did is let **Host** verbs reach that arm at all, which is what makes the old phrasing newly wrong rather than merely old. Recorded here because the honest sentence about the two axes is that they are **independent**, not that the second one is a subset of the first.
  - **What Settings still owns, and what consent still cannot do.** `enabled_tools` remains the only control that reaches the Settings checkboxes (`list_tools_lists_the_engine_tools_and_the_host_tools_together` pins that surface), and a `permission:` block on a Host verb still resolves to nothing (#45) — `ToolKey` was deliberately not widened — so the honest framing for a user asking "can I make a Host tool permissionable?" is still **no**. The correct way to keep a child off a Host verb today is `agentOverrides[].tools` or the definition's own `tools:` (both go through `narrow`), not the checkbox; closing that gap is a **`tool_specs()`-vs-`enabled_tools` gating question for a future card, not something this ADR claims to have closed.**
- **`docs/features/subagent-sessions.md`'s child-tool rule needed one clause, not a rewrite.** It said the `[]` case expands to all harness tools and that unknown names are dropped; both stay true in shape, and the clause records that the `[]` case now means the **composed** set and that a Host verb named in `tools:` is no longer an unknown name.
- **The `[]` arm's composition is belt-and-braces deduped, and that is stated so it is not mistaken for load-bearing.** `host_entries` already drops a Host spec whose name shadows an engine tool, so the two halves cannot collide in practice; the dedupe keeps this site from becoming the place a future composition order makes them able to.
- **Falsifier for the dedupe claim: if `host_entries` ever stops dropping engine-name collisions** — the shadowing rule ADR 0102 rejected on purpose — this site's first-occurrence-wins rule becomes the arbiter of which implementation a child gets, and a name present in both tables would silently resolve engine-first. That is the condition under which this clause stops being defensive and becomes the decision.
