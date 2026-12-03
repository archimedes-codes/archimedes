---
status: accepted
date: 2026-12-03
superseded-by:
---

# A `permission:` `deny` on a recognised key that has an **advertised twin** removes the tool from the child as a **capability control**, and that is the **whole** of its effect — the gate never sees those four names

**Shipped: `fulcrum-harness` 0.12.1 + the pin commit on top** (fulcrum `0bbf6c8`, whose parent `0d4d656` **is** tag `v0.12.1`; no version bump, no `Cargo.lock` change — pins only). One ruling, and it is a ruling about a **class**: eleven `ToolKey` variants project to a tool name through `tool_key_name` (`harness/launch.rs`), and **seven** of them also have a `POLICIED_TOOLS` direction (`harness/loop/gate.rs`). The **other four** — `ask`, `read_skill`, `web_search`, `fetch_content` — have an advertised `tool_specs()` twin and **no policed direction**. A whole-tool `deny` on any of those four **removes the name from the child's `enabled_tools`**, and after that removal the tool is **refused**, not offered: `dispatch_tool` answers `tool not enabled: <name>` (`harness/loop/tools.rs`) and codemode's nested route answers the identical wording (`harness/loop/codemode.rs`). It is a working control. **And it is only that** — no gate verdict is ever produced for those four tool names, so the sentence "a definition refuses only at the gate" does not describe them.

That is the entire content of this ADR, and it is stated as a class rather than as a list because the finding is the class. **`ask` is not special.** The card that opened this work believed it was, and §*What was found* says what that belief cost.

## What was found — and what was wrong with the card's framing

The card that opened this work asserted that `ask` was **"the one recognised-unpoliced key that has an advertisement twin"**, and the feature page carried the consequence in its own voice: a `deny` there is **"a disclosure, not a control"**.

**Both statements are false, and they are false for four names, not one and not zero.**

- The premise is false. `ask`, `read_skill`, `web_search` and `fetch_content` are **structurally identical**: each is a recognised `ToolKey` variant, each projects to a `Some(name)` through `tool_key_name`, each appears as a `name:` in `tool_specs()`, and none of the four appears in `POLICIED_TOOLS`. Measured at the tag, `POLICIED_TOOLS` holds **exactly seven** entries — `bash`, `read`, `find`, `grep`, `ls`, `write`, `edit` — and not one of the four is among them. There is no property in the tree that separates `ask` from its three siblings.
- The conclusion is therefore false in the **opposite direction** from the one the card suspected. It did not overstate a control; it **understated** one. A `deny` on any of the four removes the name from the child's advertised set and the name is then refused at dispatch — a **live capability control**, on all four, pinned by `a_whole_tool_deny_drops_each_unpoliced_key_that_has_an_advertised_twin` and proved end-to-end across real Workers by `a_dropped_advertised_twin_is_absent_from_the_child_s_enabled_tools`.

**The larger finding is the class, not `ask`.** Had the work stopped at `ask` it would have shipped a true sentence about one key and left the false generalisation standing in three places, and the next reader would have re-derived the same wrong conclusion for the other three. The fix that matters is the class statement; the four names are its extension.

**And the one place the card WAS right, it was right for the wrong reason.** `ToolKey::Unrecognized` — opencode's `task`, `glob`, `lsp`, any spelling this desktop does not know — really is disclosure-only, and it is the **only** case that is. `tool_key_name` answers `None` for it, so `names.retain` is never reached with a name to remove, and `policed_direction` was never going to speak either. A `task: deny` announces and enforces nothing. **`Unrecognized` is the disclosure-only case; the four recognised-unpoliced keys are not.**

## The matrix, at the tag

All twelve variants, re-read from source at `v0.12.1` (the pin commit's parent). Anchored by **file + symbol + test name**, never by a branch-local hash — ADR 0125's rule, and this table is durable prose.

| `ToolKey` variant | frontmatter key | `tool_key_name` (`harness/launch.rs`) | advertised twin (`harness/tool_specs.rs`) | `POLICIED_TOOLS` (`harness/loop/gate.rs`) | effect of a whole-tool `deny` |
|---|---|---|---|---|---|
| `Edit` `Read` `Bash` `Write` `Find` `Grep` `Ls` | `edit` `read` `bash` `write` `find` `grep` `ls` | `Some(name)` | yes — `name: "bash"`, `"read"`, `"write"`, `"edit"`, `"find"`, `"grep"`, `"ls"` | `Write` `Read` `Shell` `Write` `Read` `Read` `Read` | **gate verdict AND** capability drop |
| **`ReadSkill`** | `read_skill` | `Some("read_skill")` | yes — `name: "read_skill"` | **none** | **capability drop ONLY** |
| **`Ask`** | `ask` | `Some("ask")` | yes — `name: "ask"` | **none** | **capability drop ONLY** |
| **`WebSearch`** | `web_search` | `Some("web_search")` | yes — `name: "web_search"` | **none** | **capability drop ONLY** |
| **`FetchContent`** | `fetch_content` | `Some("fetch_content")` | yes — `name: "fetch_content"` | **none** | **capability drop ONLY** |
| `Unrecognized(String)` | any other spelling (`task`, `glob`, `lsp`) | `None` | n/a | none | **nothing, ever** |

Three structural notes on the table, because each is a place a reader can go wrong:

- **The eleven recognised keys are the ones `from_frontmatter_key` (`definition_permission.rs`) knows**; everything else is `Unrecognized` and is **retained verbatim and announced** (`FrontmatterNote::UnrecognizedToolKey`), never dropped — #101's premise.
- **The twin column is what makes the drop possible at all.** The drop is `names.retain(|n| n != name)` inside the `tools.map(…)` in `resolve_agent_launch`; it can only remove a name that is a name. `Unrecognized` yields `None` from `tool_key_name`, so it never reaches the `retain` with anything to remove — that is the whole of its "nothing, ever", and it has nothing to do with how dangerous the tool is.
- **The `Unrecognized` example list is about spellings, not about families of tool** — and the near miss a reader must not stumble over is `grep` vs `glob`. `grep` is a **recognised** key: `from_frontmatter_key` (`definition_permission.rs`) maps it to `ToolKey::Grep`, and it is judged in the Read direction (`POLICIED_TOOLS`). `glob` is an opencode spelling this desktop has no variant for, so it lands in `Unrecognized`. One letter apart, and they sit in **different rows of the table above**; `grep` is not an example of the `Unrecognized` row and never was — the engine's own tests carry `glob`, `task` and `lsp` as that row's exemplars.

The three tests that hold this table, by file and name:

- **`a_whole_tool_deny_drops_each_unpoliced_key_that_has_an_advertised_twin`** (`harness/launch/tests/mod.rs`) — the drop fires for **all four** keys, and the same test asserts the `tools:`-absent case is a **no-op**. Both directions, one pin.
- **`a_definition_ask_on_an_unpoliced_tool_stays_as_self`** (`harness/loop/tests/policy_gate.rs`) — now covers `ask` and `fetch_content` in addition to `web_search` / `read_skill` / `Unrecognized("task")`, still asserting the gate answers `None`. **This is the pin that keeps the gate's silence true while the drop became true**, and it is why "the gate never sees those four names" is a measured claim rather than an inference.
- **`a_dropped_advertised_twin_is_absent_from_the_child_s_enabled_tools`** (`worker/manager/tests/mod.rs`) — the composed version: real `resolve_agent_launch` output → `SubagentDispatchWire.launch` → manager dispatch → `enabledTools` read off the `subagent-session-started` payload. Not a unit test of the filter; the route.

## The truth table the feature page was missing

The drop's effect on these four keys depends entirely on whether the resolver produced a list. Three rows, and the third is the sharpest consequence in the whole finding:

| the definition's `tools:` | + a whole-tool `deny` on `ask` / `read_skill` / `web_search` / `fetch_content` | status |
|---|---|---|
| **names the tool** | the name is dropped from the child's `enabled_tools`; `dispatch_tool` answers `tool not enabled: <name>` (`harness/loop/tools.rs`) and codemode's nested route answers the same (`harness/loop/codemode.rs`) | **Live** |
| **exists but does not name the tool** | `names.retain` removes nothing — there is nothing to remove | **Inert**, and this is the **common case**: a `tools:` list that omits a tool already denies it |
| **no `tools:` key at all** | the resolver produced no list, `Option::map` never runs (`harness/launch.rs`), and — unlike the seven policed names — **there is no gate behind it** | **A total no-op** |

**Read the third row against its policed counterpart, because that contrast is the finding.** For `bash`, `read`, `write`, `edit`, `find`, `grep`, `ls`, a `tools:`-absent `deny` loses the advertisement half and **keeps the gate**: `policed_direction` knows the name, `policy_verdict` runs row 4, the call is refused. For the four unpoliced names the same file shape leaves **nothing at either layer**. The engine comment at the drop site calls that leg **"unhandled"** (`harness/launch.rs`) and then prices the word itself — *"WHAT `unhandled` COSTS depends on which of the two key classes the denied name belongs to, and the difference is the whole point"* — and for these four names the price is total: *"It is not a weaker narrowing; it is silence."* **"Unhandled" understates it**, because unhandled is what a leg is called when *something else* catches the case; here nothing does. The pin asserts the no-op in the same test that asserts the drop, so the two halves cannot drift apart.

The second row deserves its own sentence rather than a shrug: it is **inert but not broken**, and it is the row a reader is most likely to mistake for a bug when they go looking. Denying a tool the definition already left off its list is a no-op in the same way that writing `subagent: deny` in a file whose `tools:` is `[bash]` is a no-op. It is a redundant statement, not an ignored one.

## The decision, and the alternatives that were rejected

**Chosen: keep `ToolKey::Ask => Some("ask")` in `tool_key_name`, and state the class.** A definition may refuse to be allowed to interrupt the person. `ask` is the tool whose whole function is to **stop and consult a human**, and an agent definition that says `ask: deny` is saying "this agent may not put up a prompt" — a coherent, useful, authoring-level statement, and one the layer can honour **without any new matcher**, because a whole-tool `deny` needs `Rules::is_deny()` and nothing else (ADR 0084's enforced scope, untouched here). The three siblings already behave this way, so `ask` is the **consistent** case, not the exception. The alternative was to weaken a working control so that a sentence written from one key's story could stay true.

- **Remove `Ask` from `tool_key_name`** (rejected — the option the card's framing invited). This would make `ask: deny` a **total no-op in every row of the truth table above**, including the live one, and would make `ask` the **inconsistent** one: the only recognised-unpoliced key whose deny drops nothing, against three siblings whose deny drops. It buys nothing except the survival of a claim about one key, and it buys it by **deleting enforcement**. When a control and a sentence disagree, the sentence is the thing that was wrong.
- **Rename the key** (rejected). Measured cost, re-measured for this ADR: `grep -rnE '^[[:space:]]+(ask|web_search|fetch_content|read_skill):' docs/` → **0**, and across all four live definitions in `~/.agents/agents/` → **0** (`explore.md`, `general.md`, `researcher.md`, `reviewer.md`; the only `permission:` block on disk there declares `edit`/`bash`/`task`). Zero affected files, so a **frontmatter-breaking** change purchases zero migrated users. A rename that breaks every existing file to fix a name nobody misreads is the definition of a change that costs more than it buys.

**What this ADR does NOT decide.** It does not widen `ToolKey`, does not make a Host verb permissionable, and does not add a policed direction for any of the four; the question of making a Host verb permissionable is **not decided here** (card #45, whose board state this ADR does not restate), and ADR 0127's *capability control vs consent control* distinction still applies verbatim. A `deny` that removes a tool is not a prompt about a tool, and no sentence here should be read as putting the four keys into the consent column.

## Why the four gate arms stay, though unreachable for their own names

`tool_key_matches` (`harness/loop/gate.rs`) has `ReadSkill`, `Ask`, `WebSearch` and `FetchContent` arms, and for their **own** names those arms can never be taken: `policy_verdict` opens with `let dir = policed_direction(&tc.name)?;` and `POLICIED_TOOLS` names none of `read_skill` / `ask` / `web_search` / `fetch_content`, so it **returns before** `definition_verdict` is ever called. The arms are unreachable by control flow, not by luck.

They stay anyway, and deleting them is not available:

1. **The `match` is exhaustive over `ToolKey`.** Removing four arms is a type-level edit, and the projection is **shared with the policed keys** — so deleting them changes what the shared function means for `bash` and `read` too, not just for the four.
2. **A fifth-direction tool that ever joins `POLICIED_TOOLS` needs its arm already present and correct.** An arm added at the moment a direction is added is an arm that was never reviewed against the tool it gates.
3. **They are load-bearing for the type, not for the current verdict table** — which is exactly what the comment at `tool_key_matches` records, addressed to the reader tempted to tidy them.

An unreachable arm is not a dead arm, and the distinction is why `a_definition_ask_on_an_unpoliced_tool_stays_as_self` asserts `None` **rather than deleting the assertion**. The silence is a ruling; a test is what keeps it a ruling instead of a drift.

## Honest limits

- **The drop is a capability control by ONE route only.** It works when the resolver produced a list that named the tool. The `tools:`-absent case is a **real hole**, not a stylistic note and not a documentation gap: the file's most restrictive possible shape on an unpoliced name does literally nothing, and closing it needs either a policed direction for those four names (which is #45's territory and needs its own ruling) or a refusal at the composition point (which is ADR 0127's gate, on a different axis). This ADR records the hole; it does not fix it and does not describe it as small.
- **What this ADR did NOT verify, and did not need to verify:** no measurement of what the Agents modal **renders** for these four keys was needed, because `src/components/agents/PermissionReport.tsx` makes **no enforcement claim on a whole-tool row** — the `rules.whole_tool` branch prints the tool name and `→ <action>` and nothing else, so it cannot be wrong about whether the deny bit. (Its pattern-row note is a different row and the next bullet is about that.)
- **The `PathPatternRules` mislabel is deferred to card #70, and it is a live user-visible inaccuracy, not a non-issue.** The announcement arm in `definition_permission.rs` classifies `ReadSkill`, `Ask`, `WebSearch` and `FetchContent` alongside the seven path-taking keys as `UnsupportedReason::PathPatternRules`, so a **pattern map** on `ask` or `web_search` makes the modal print **"path pattern rules are parsed but NOT enforced"** for tools on which a *path pattern* has no meaning at all. That is a sentence about the wrong mechanism, displayed to a person who is trying to learn whether their file is enforced. **Card #70 owns it.** It is not listed here as a harmless wording nit: the reason this whole class of defect keeps recurring in this repo is that display text describing enforcement gets treated as cosmetic.
- **The `tools:`-absent no-op has a live-file shape and it is worth naming.** The motivating file `~/.agents/agents/researcher.md` has **no `tools:` key** (ADR 0084 measured `grep -c '^tools:'` → **0**), so if its block declared `ask: deny` today, that line would be a pure no-op. It does not — it declares `edit`, `bash` and `task` — so nothing on this machine is currently silently ignored. The shape is one edit away, though.

## Consequences

- **ADR 0084 gets two additive Consequences amendments, not a rewrite.** Its decision — one consultation point at the tail of row 4, narrowing-only, an emptied list stays `Some(vec![])` — **stands untouched**, and so do its Considered options and its `## The number 0084` section. What was wrong was two adjacent Consequences bullets: the one that called the un-policed keys "announced and unenforceable" while naming three of the four and omitting `ask`, and the one above it that says a definition refuses **only at the gate**, which is true of a **verdict** and false of the **drop**. Both gain scoping notes in the house `*Partial:*` form. 0084 is **not superseded** and its `status` is unchanged.
- **`docs/features/permissions-model.md` must stop calling the four keys a disclosure.** Its bullet *"Announced and UNENFORCEABLE: a whole-tool deny on a key with no gate hook"* (`## Scope of the third layer`) names `web_search`, `read_skill` and `fetch_content` alongside `task` and closes with **"A deny there is a disclosure, not a control."** For three of those four that sentence is false — the drop removes the name and dispatch then refuses it — and the bullet omits `ask` entirely, so it repeats ADR 0084's two errors in the page users read. What it must say is the truth table above: **live** when `tools:` names the tool, **inert** when `tools:` omits it, **nothing** when there is no `tools:` key. That rewrite is a separate task and this ADR is the durable statement it points at.
- **The engine carries the class in its comments and cites this ADR by number**, in the pattern ADR 0125 records for durable prose: `definition_permission.rs`'s `ToolKey` doc comment, the `tool_key_matches` comment in `harness/loop/gate.rs`, and the drop-site comment in `harness/launch.rs`. Those three files' diffs are **comment-only** — no behaviour in them changed in the pin commit.
- **`docs/decisions/` is append-only for a merged ADR**, so nothing here rewrites a merged ADR's body. The `*Partial:*` note is the instrument and it is what was used.
- **The pin has teeth, measured rather than asserted.** Temporarily setting `launch.rs`'s `ToolKey::Ask => Some("ask")` to `=> None,` made the new launch test **fail on the `ask` case** (`left: Some(["bash", "ask"])`, `right: Some(["bash"])`), and reverting it returned the suite to green. A pin that cannot fail is a comment with a `#[test]` on it, so the mutation was run rather than reasoned about.

## Honesty about what this ADR could not check

- **Nothing was executed here.** This is a **docs-only** task in the desktop repo: no `cargo`, no `pnpm`, no `tsc`, no build of any kind. Every behavioural claim above is **read from source** at the engine commit Task 1 reports, and pinned by the three tests named in §*The matrix* — not observed by this task.
- **The base and the pin are Task 1's measurements, re-verified by this task before being written down:** `git log --oneline -1 feature/ask-key-collision-pins` → **`0bbf6c8`**, its parent **`0d4d656`**, and `git describe --tags 0d4d656` → **`v0.12.1`**. Re-run here, matching exactly. The **durable anchor is the tag `v0.12.1`**, not the hashes: `0bbf6c8` lives on an **unmerged** branch and is branch-local in exactly the sense ADR 0125 forbids as a citation anchor, so it is recorded here as provenance for a specific commit and every claim in the body is anchored instead by **file + symbol + test name**, which survive a squash.
- **The test counts are Task 1's reported numbers, not numbers measured here:** `cargo test` **1862 passed / 0 failed / 3 ignored**, clippy **0 warnings**, `cargo fmt --check` exit **0**, Windows `cargo check --target x86_64-pc-windows-gnu --all-targets` exit **0**, `check-versions.sh` printing `versions match: 0.12.1`, no version bump and no `Cargo.lock` change. This task ran none of them and cannot corroborate them; they are attributed rather than adopted.
- **The `tool_specs.rs` line numbers are deliberately NOT quoted.** They were re-read at the pin (the eleven `name:` entries for the recognised tools all exist) and the table cites the **symbol** instead, because a line number in a file that is about to change is a citation that decays on touch. Same reason the matrix has no hashes in it.
- **The rename-cost measurement is about the files reachable from here.** `docs/` and `~/.agents/agents/` were both measured at **0** occurrences of a `permission:` key naming any of the four. A user's private definitions elsewhere on the machine, or in another repo, were not measured — so *"zero affected files"* means zero found in the two places this desktop actually reads, which is what licenses rejecting the rename, and is not a claim about every file on every machine.
- **The `PathPatternRules` mislabel is read from the `match` arm, not from a rendered modal.** The arm includes the four keys and the desktop's note string exists and is asserted in `src/components/AgentsDialog.test.tsx`; nobody here opened the dialog and read the sentence on screen. Card #70 inherits a claim about code, not a screenshot.
