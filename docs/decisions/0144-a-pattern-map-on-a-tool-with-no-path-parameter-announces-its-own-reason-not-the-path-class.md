---
status: accepted
date: 2026-12-14
superseded-by:
---

# A pattern map on a tool that takes NO path announces `NonPathToolPatternRules` — a third reason, not a fourth arm's silence, and `read_skill` stays in the path class because its advertised spec really does declare a `path`

ADR 0136 recorded a live user-visible inaccuracy and deferred it. Its *Honest limits* bullet — the one about `PathPatternRules`, which lives under that heading and not under the *Consequences* heading below it — says the announcement arm classifies `ReadSkill`, `Ask`, `WebSearch` and `FetchContent` as `UnsupportedReason::PathPatternRules`, *"so a **pattern map** on `ask` or `web_search` makes the modal print **"path pattern rules are parsed but NOT enforced"** for tools on which a *path pattern* has no meaning at all"*, and that *"**Card #70 owns it.**"* Card #75 discharges that deferral. This ADR is the ruling; ADR 0136's body is **not** edited — it is a merged ADR, and nothing here supersedes a clause of it. What changes is that the deferral it recorded is now discharged, which `docs/features/permissions-model.md`'s stamp records.

## The defect, stated at the wire

One `notes.push` site in `definition_permission.rs` decides *why* a per-pattern ruleset cannot be used, and it did so with a `match` over `ToolKey` that had **two** announcement arms and one `None`. The second arm admitted ten keys: the six worktree-path keys plus `read_skill`, `ask`, `web_search` and `fetch_content`. Seven of those ten take a path; **three do not**:

| Key | Its parameters, as advertised | Path? |
|---|---|---|
| `ask` | `questions` only (`"required": ["questions"]`) | no |
| `web_search` | `query` / `queries` / `num_results` / `provider` / `recency_filter` / `domain_filter` | no |
| `fetch_content` | `url` (plus extraction options) | no |

So `permission: {ask: {"*": deny}}` made this app print **"path pattern rules are parsed but NOT enforced"** about a tool that has no path parameter for a pattern to match. The defect is not that enforcement was missing — it never was, and ADR 0084's standing rule keeps it that way. The defect is that **the sentence named a mechanism that does not exist**, on a page whose whole subject is whether a file is enforced. A person reading that line learns something false about their own configuration.

## The measured scope: THREE keys, not four

ADR 0136's bullet names four keys in its first clause (`ReadSkill`, `Ask`, `WebSearch`, `FetchContent`) and then describes the mislabel with two of them. The four is the count of *recognised unpoliced keys*, which is a different set from the count of *keys with no path*. The measured split is **seven path-taking, three path-less**, and the difference between the two sets is exactly `read_skill`:

- **Seven, path-taking:** `edit` / `read` / `write` / `find` / `grep` / `ls` — six worktree paths — **plus `read_skill`**.
- **Three, path-less:** `ask` / `web_search` / `fetch_content`.

Deriving "four move, six stay" from ADR 0136's clause would have moved `read_skill` out of the path class and left the modal claiming *this tool takes no path* about a tool that takes one. That is the same class of error in the opposite direction, and it is the one this ADR exists to price.

### The `read_skill` ruling, and its evidence

**`read_skill` STAYS path-classified.** Not by symmetry with the other six, and not because moving it would be untidy — because its own advertised spec declares a path parameter. `tool_specs.rs`'s `read_skill` entry declares, inside its `parameters` object, a `"path"` property described as *"A file inside the skill's directory (e.g. a referenced ./format.md)"* alongside `"name"`, with `"required": ["name"]` — so `path` is a **real optional** parameter, and a pattern map over it is a pattern map over a path, which is precisely what `PathPatternRules` means. (Per ADR 0136's own instrument note, the symbol is cited rather than a line number: a line number in a file about to change is a citation that decays on touch.)

The three that move are the ones with no such property at all, and the engine's own enum doc records the same three as the answer: *"Saying "path pattern rules" about any of them describes a mechanism that does not exist."*

## The decision

**Chosen: a third reason, `UnsupportedReason::NonPathToolPatternRules`, serialising camelCase as `nonPathToolPatternRules`, and a `match` with three announcement arms and the same `None`.** The arm is:

- `ToolKey::Bash` → `BashPatternRules` — unchanged;
- the **seven** path-taking keys → `PathPatternRules` — unchanged in membership;
- `ask` / `web_search` / `fetch_content` → `NonPathToolPatternRules` — the new arm;
- `ToolKey::Unrecognized(_) => None` — **unchanged**, and deliberately so: an unknown key's path semantics are unknown to this desktop, so announcing any of the three classes about it would be a falsehood. That arm was already right and this change does not touch it.

The desktop mirrors it in four places, because the wire union is a hand-copy with no parity test (see *Honest limits*): the `AgentUnsupportedReason` union and its attribute table in `src/lib/tauri/types.ts`, **both** `describeNote` renderers, and the one existing modal pin. The two renderers phrase the new arm in **their own** house casing — `PermissionReport.tsx` says *"pattern rules are parsed but NOT enforced — this tool takes no path"*, `AgentCard.tsx` says *"Pattern rules are parsed but not enforced — this tool takes no path"* — and neither copy-pastes the other. Both keep the `unsupported matcher: ${…}` fall-through, which is what catches a variant nobody has phrased yet.

**The pin is renamed, because its old name became false.** `pattern_matching_applies_to_path_taking_tools_only` asserted that matching applies to path-taking tools and, implicitly, that every one of its ten keys is one. It is now `pattern_matching_announces_the_right_reason_per_key_class`: same ten keys, each still asserting **exactly one** note, but each against the variant **its own class** must announce — seven against `PathPatternRules`, three against `NonPathToolPatternRules`. The rename is what keeps the loop honest: a key that announces the wrong reason fails, where the old name would have passed it. The rename cost nothing outside the crate (`grep -rln` for the old name in `docs/decisions/` → no matches **outside this ADR**, which spells the old name twice in the sentence reporting the rename), and one historical mention is left deliberately: `docs/features/backlog-empty-content-and-permission-notes-known-gaps.md`'s record of what #124 shipped keeps the OLD name, because renaming a record of what shipped at the time misreports history.

## The rejected option: drop the keys from the arm

**Option B — take `ask` / `web_search` / `fetch_content` out of the announcement `match` so they announce nothing — is rejected.** It is the #124 defect class exactly: #124 existed because the announcement had one guard and a pattern map on a path tool was **silent**, and the fix was to announce rather than to stop claiming. Option B would reintroduce silence on a *different* key set — a `permission:` map on `ask` would parse, be dropped by the modal, and look to its author like a line the file never had. It buys a shorter enum by making the modal lie by omission, which is the failure mode this whole feature exists to remove: **a note is a report, never an error, and it must NAME what the file said.**

Also rejected, for the record:

- **Enforce path patterns on the three.** Not available — ADR 0084's standing rule is that the definition layer resolves **no paths at all**, and for these three keys there is no path to resolve. A `url` is not a worktree path and a `questions` array is not a matcher input.
- **Rename `PathPatternRules` instead of adding a variant** (e.g. widen it to "pattern rules, class unnamed"). Rejected: the wire token is consumed by a hand-copied TS union and by a modal sentence, so a rename changes both sides' vocabulary while leaving the *distinction* the user needs unexpressed. Adding a variant keeps `bashPatternRules` and `pathPatternRules` stable for anything already reading them.

## No serde risk, measured rather than assumed

`UnsupportedReason` derives `Serialize` **only** — no `Deserialize` — under `#[serde(rename_all = "camelCase")]`, and it is a unit-only enum with **no `#[serde(tag = …)]` and no externally-tagged payload**. A new unit variant therefore:

1. cannot break deserialization, because nothing deserialises it;
2. cannot change any existing wire token — the three existing spellings are byte-identical, and the fourth is new;
3. cannot be confused with the `FrontmatterNote` externally-tagged shape, which is a different type; and
4. needs no `#[serde(other)]` or catch-all on the consuming side, because no consumer pattern-matches exhaustively on it in Rust.

The only consumer that can be surprised is TypeScript, and it is surprised the same way every time this enum grows: `note(kind, value: string)` in `src/components/AgentsDialog.test.tsx` casts with `as`, so an unannounced variant passes the fixture helper unchanged and degrades to the renderers' raw-token fall-through instead of crashing. That gap is already recorded as open work at `docs/features/backlog-empty-content-and-permission-notes-known-gaps.md` (the no-parity-test bullet); this ADR does not close it and does not widen it.

## Consequences

- **`docs/features/permissions-model.md` moves WITH the code, in the same commit.** Its `## Scope of the third layer` bullet does not merely list keys — it **describes the `match` arm** — so a literal "the list becomes seven" edit would have left a two-arm sentence describing three-arm code. The clause is now three arms plus the `None`, and the pin cite names the renamed test. The card's done-when for this item was that the page's list moves with the code and not ahead of it; this commit is that move.
- **The user-visible sentence changes for three keys only.** A pattern map on `ask` / `web_search` / `fetch_content` now reads *"pattern rules are parsed but NOT enforced — this tool takes no path"* in the Agents modal. Enforcement is unchanged at `AsSelf` for every key, before and after: `definition_verdict` still reads only `Rules::catch_all_action()`.
- **The desktop pin moves to `fulcrum-harness` 0.12.12.** `src-tauri/Cargo.toml`'s pin and `Cargo.lock` both name it, the lock refreshed by `cargo update -p fulcrum-harness` and never by hand. `@tauri-apps/cli`'s pin is unrelated and does not move: it tracks `tauri`, not this crate.
- **`ToolKey::Unrecognized` keeps answering `None`,** and the docs page's disclosure-only bullet is unchanged by this ADR. The `Unrecognized` arm and the new arm answer different questions: one says "we do not know what this key is", the other says "we know exactly what this key is, and it has no path".

## Honest limits

- **Nothing in this ADR was verified by opening the modal.** Both renderers' new arms are read from source and the desktop sentence is asserted by the pin in `src/components/AgentsDialog.test.tsx`'s `unrecognised_and_unsupported_rows_are_named_not_dropped`; nobody read the sentence on a screen. ADR 0136 said the same about its own claim, and the same caveat applies here.
- **That pin covers ONE of the two renderers this ADR names — `src/components/agents/PermissionReport.tsx`, and not `src/components/settings/AgentCard.tsx`.** The pin drives the Agents modal, whose note row is `PermissionReport.tsx`'s `describeNote`; `AgentCard.tsx` has its own private `describeNote` of the same name and no `AgentCard.test.tsx` exists (`git grep -ln "AgentCard" -- 'src/**/*.test.tsx'` → no output). Its arms are therefore **read from source and asserted by nothing** — measured, not assumed: `AgentCard.tsx`'s only importer is `AgentsSection.tsx`, and the one test that renders `AgentCard` (`src/components/settings/AgentsSection.test.tsx`, which does import `AgentsSection`) reaches it through a fixture whose `frontmatterNotes` holds a single `unknownKey`, so the `unsupportedUnvalidatedMatcher` branch — all THREE variants and the `Unsupported matcher:` fall-through — executes in no test in this repo. A reader concluding "both renderers are pinned" from this ADR's first bullet or from `docs/features/permissions-model.md`'s stamp would be wrong.
- **The desktop's pin cannot catch the drift that caused this defect.** The reason travels through the fixture helper as a bare `string` behind an `as` cast, so a Rust-side rename or a new variant passes it unchanged; what the pin does catch is the renderer phrasing the wrong sentence for a reason it is given. The parity test that would close this is recorded as open work and is not this ADR's.
- **The parameter table is read from the engine's advertised specs, not from a runtime trace.** `ask`, `web_search` and `fetch_content` were checked by reading `tool_specs.rs`'s `parameters` objects, which is the same source the model is shown. A tool whose advertised spec disagrees with its handler's real argument handling would not show up here.
- **`docs/features/permissions-model.md`'s `## Scope — the five path tools, never bash` section is untouched**, deliberately. That section is the user-`filePolicy` axis, not the definition layer, and its `glob` count is a separate stale figure this card does not own. Reconciling it here would have widened a permissions-page change into an unrelated audit.
