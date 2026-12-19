---
status: current
last-verified: 2026-12-15
verified-by: local measurement — the ratchet's own `code_lines` instrument over `git ls-files -- crates`, plus `git log` provenance, 2026-12-15, at HEAD 38e0335d
task: tsk_896c8818-77c2-4e6b-8930-1112e8bacaec
---

# The file-size ratchet is blind to `crates/` — measured blast radius, and whether the thresholds transfer

## Executive Summary

The card this report was filed from is **correct about the defect and understated about the
consequence**. Three of its claims are confirmed, one is refuted, and two questions it asked are
answered with measurements.

**Confirmed.** `scripts/check-file-size.sh` walks
`git ls-files -z -- src-tauri/src src-tauri/tests src` (`scripts/check-file-size.sh:516`). The
string `crates` appears in **0** occurrences in that script and in **0** occurrences in either
baseline. The guard is green today (`bash scripts/check-file-size.sh` exits 0, "502 production
file(s) walked … 410 test file(s) walked") **over 181 engine files it never opened**.

**Measured — the blast radius the card called "unmeasured and probably large":**

| Quantity | Value | Instrument |
|---|---|---|
| Tracked `crates/**/*.rs` | **181** | `git ls-files -z -- crates` + `.rs` filter |
| Production-class / test-class | **146 / 35** | the guard's own `classify_file` rule (`:545-554`) |
| Code lines (aggregate) | **98,581** | the guard's own `code_lines` regex |
| Raw LOC | **149,131** | `wc -l` over the same file list |
| **Production-class over the 800 gate** | **31** | `code_lines > 800` |
| **Test-class over the 1,000 gate** | **12** | `code_lines > 1000` |
| Production-class over the 700 **seed** | **35** | `code_lines > 700` |
| Widened walk | 912 → **1,093** files | current guard output + 181 |
| Reseed size | prod 13 → **48** rows, test 18 → **30** | `--update` seeding rule |

So: **widening without a simultaneous ledger reseed reddens CI on 43 files.** Widening *with* a
reseed freezes all 43 at their current size and gates only growth.

**Refuted.** The card's `bridge.rs` figures are stale and conflate two instruments. Measured at
this HEAD: **1,762 raw / 1,359 code lines** (card: 1,713 / 1,342), and its "462-line inline test
module" is the module's **raw** line count — under the gate's own instrument the region is **354**
code lines, so the file reads **production 1,005 + inline tests 354**. The *shape* of the card's
claim survives; the numbers do not.

**The two decisive new findings.**

1. **The gap is an oversight from a merge, not a recorded decision.** `docs/agents/file-size.md`
   (703 lines) contains **zero** occurrences of `crates/`, `engine`, or `workspace`. The engine
   move `265c2a6c` (2026-12-14) touched **none** of `check-file-size.sh`,
   `check-file-size.test.sh`, either ledger, `AGENTS.md`'s size bullet, or `file-size.md`. And
   harness case **15b** does not merely omit `crates/` — it **positively asserts** the path is out
   of scope (`scripts/check-file-size.test.sh:853-860`), written in `22f61dd1` on 2026-11-17,
   **27 days before the engine re-entered this repo**.
2. **The thresholds cannot have been calibrated on engine code.** Every threshold decision falls
   in a window where `crates/` did not exist: the ratchet was born in `22f61dd1` (2026-11-17) with
   **0** `crates/` files, and the 800 gate plus its explanatory doc landed in `d3e552ea`
   (2026-11-23) also with **0**. The 800 gate's own stated justification is a measurement that
   **widening falsifies on day one**.

**The fact that should drive the decision:** the engine's breaches are overwhelmingly **inline
`#[cfg(test)]` regions**, which the whole-file instrument counts on purpose. `tool_specs.rs` is
1,385 code lines of which **1** is production. `anthropic.rs` is 2,862 = 718 production + 2,144
inline tests. **104 of 146** production-class engine files carry an inline test region, and **19 of
the 31** over-gate files have one over 700 code lines — precisely the shape `scripts/check-file-size.sh:43-49`
and ADR 0112 exist to make visible. Nothing in this repo sees it today.

---

## Findings

### Q1. What is the engine's true size distribution against both gates?

Measured with the guard's **own** functions rather than a reimplementation, so the arithmetic cannot
disagree with the gate: `code_lines` (`scripts/check-file-size.sh:380-389`, the regex
`grep -vcE '^[[:space:]]*(//|\*|/\*|$)'`) and `classify_file` (`:545-554`).

Classification is a **pure path rule**, not a content rule: a path containing a `/tests/` component
is test class, `*.test.ts(x)` is test class, **everything else is production** — including
`src/fixtures/` and `test_support.rs` test-support files, and including files whose bulk is an
inline `#[cfg(test)]` module. All 181 files resolved; none was ambiguous.

**Production class, gate 800 — 31 breaches (top 12 by excess):**

| File | Code | Over |
|---|---:|---:|
| `core/src/harness/provider/anthropic.rs` | 2,862 | +2,062 |
| `core/src/harness/provider/openai.rs` | 2,635 | +1,835 |
| `core/src/harness/provider/responses.rs` | 2,333 | +1,533 |
| `core/src/normalize.rs` | 2,060 | +1,260 |
| `worker/src/worker/protocol.rs` | 1,827 | +1,027 |
| `coding/src/interactive/mod.rs` | 1,796 | +996 |
| `mcp/src/manager.rs` | 1,697 | +897 |
| `core/src/harness/compact.rs` | 1,616 | +816 |
| `worker/src/worker/client.rs` | 1,576 | +776 |
| `core/src/harness/catalog.rs` | 1,544 | +744 |
| `worker/src/worker/manager/subagent_flow.rs` | 1,533 | +733 |
| `mcp/src/oauth.rs` | 1,504 | +704 |

(paths abbreviated under `crates/archimedes-codes-harness-*`; the remaining 19 run from
`mcp/src/http.rs` 1,338 down to `core/src/provider_auth/gcloud.rs` 810.)

**Test class, gate 1,000 — 12 breaches (top 6):**

| File | Code | Over |
|---|---:|---:|
| `worker/src/worker/manager/tests/mod.rs` | 3,462 | +2,462 |
| `worker/src/harness/loop/tests/turn_lifecycle.rs` | 3,290 | +2,290 |
| `worker/src/harness/loop/tests/policy_gate.rs` | 2,500 | +1,500 |
| `worker/src/harness/launch/tests/mod.rs` | 2,229 | +1,229 |
| `worker/src/harness/loop/tests/codemode.rs` | 2,060 | +1,060 |
| `worker/src/harness/loop/tests/tools_enabled.rs` | 1,469 | +469 |

**The distribution is not merely larger, it is differently shaped.** The desktop tree's governed
production ledger holds **13** entries; its largest production file is `naming.rs` at 2,007. The
engine puts **31** production files over the gate, four of them over 2,000. On the test side the
shape matches what ADR 0112 was written about — the desktop's largest test file is
`sessions.test.ts` at 5,537, the engine's is `manager/tests/mod.rs` at 3,462.

**Inline-region split of the six largest production breaches** (measured: whole-file count minus the
count above the first `#[cfg(test)]`):

| File | Total | Production | Inline tests |
|---|---:|---:|---:|
| `anthropic.rs` | 2,862 | 718 | 2,144 |
| `openai.rs` | 2,635 | 572 | 2,063 |
| `responses.rs` | 2,333 | 586 | 1,747 |
| `normalize.rs` | 2,060 | 563 | 1,497 |
| `tool_specs.rs` | 1,385 | **1** | 1,384 |
| `bridge.rs` | 1,359 | 1,005 | 354 |

`tool_specs.rs` is the maximum-dodge shape: a 1,385-code-line file whose production content is one
line. `bridge.rs` is the *opposite* shape — mostly real production code — which is why the card's
example is the least representative of the population it was filed about.

**On the raw/code ratio.** Aggregate raw LOC is 149,131 against 98,581 code lines — raw is **51.3 %**
larger, which sits **inside** `AGENTS.md`'s stated 40–60 % band. (An earlier pass in this run
reported 159,131; that figure was wrong and is corrected here — see *Unresolved Contradictions*.)

### Q2. Does `check-lib-size.sh` need an engine-side counterpart?

**No — and the measurement settles it rather than an opinion.** All seven engine `lib.rs` files are
re-export shells, two orders of magnitude below any gate:

| Crate | Code lines |
|---|---:|
| `archimedes-codes-harness-core` | 41 |
| `archimedes-codes-harness-web` | 26 |
| `archimedes-codes-harness` | 24 |
| `archimedes-codes-harness-mcp` | 24 |
| `archimedes-codes-harness-coding` | 18 |
| `archimedes-codes-harness-worker` | 12 |
| `archimedes-codes-harness-codemode` | 7 |

For scale, the app's `src-tauri/src/lib.rs` — the only subject `check-lib-size.sh` guards — has no
ledger row today and runs on the script's 800 fallback. A counterpart for the engine would guard
nothing: the engine's size gravity lives in module bodies (`anthropic.rs`, `openai.rs`,
`normalize.rs`), which is exactly what widening the **walk** covers and what a per-file `lib.rs`
guard cannot reach.

### Q3. Were the thresholds written with the engine in scope?

**No — structurally impossible for the founding commits, and untouched since the engine arrived.**

The timeline, from `git log`:

| Hash | Date | Event | `crates/` files |
|---|---|---|---:|
| `eb8ac18b` | 2026-11-05 | engine moved in as `fulcrum-core` — the only pre-guard appearance | 157 |
| `820baf6b` | 2026-11-05 | engine **removed**, became a rev-pinned git dependency | 0 |
| `22f61dd1` | 2026-11-17 | **the ratchet is born**: `HARD_GATE=1000`, `SEED_THRESHOLD=700`, both ledgers, and case 15b pinning `crates/` out of scope | 0 |
| `1c302095` | 2026-11-22 | ADR 0112 + 0113 committed | 0 |
| `d3e552ea` | 2026-11-23 | **`HARD_GATE` 1000 → 800**; `AGENTS.md`'s 600–800 band; `docs/agents/file-size.md` created | 0 |
| **`265c2a6c`** | **2026-12-14** | **engine moves IN as seven `archimedes-codes-harness-*` members** | **202** |
| `38e0335d` | 2026-12-15 | HEAD — the card's filing branch | 202 |

Every threshold decision falls inside the **39-day window (2026-11-05 → 2026-12-14)** in which
`crates/` did not exist. `git log 265c2a6c..HEAD -- docs/agents/file-size.md docs/decisions/0112-* scripts/check-file-size.sh` is **empty**: neither the instrument, nor its doc, nor
either ADR has been touched since the engine arrived.

**What each number actually rests on:**

- **800 (production gate)** — `docs/agents/file-size.md:83-84` is explicit: *"the 600–800 bar below
  is a **judgment band chosen from the repo's split precedent**, not a figure derived from a
  measurement; do not cite it as measured."* Its only measurement is a blast-radius count:
  `scripts/check-file-size.sh:257-259` — *"MEASURED blast radius at the commit this moved: ZERO
  un-ledgered production files sit at or above 800, so the tightening reddens nothing that exists."*
  **That property is true today and widening breaks it**: 31 engine files sit at or above 800 with
  no entry. The gate's founding justification and its widened reach are in direct conflict.
- **1,000 (test gate)** — ADR 0112 chose it by **dodge arithmetic, not size opinion**
  (`docs/decisions/0112-…:26-32`). The argument is *formally* tree-agnostic — it is about where
  lines live — but **all six of its evidence rows are app-tree paths** (`naming.rs`, `config.rs`,
  `router.rs`, …), and the ADR itself concedes at `:48-62` that *"the 1,000 gate does not close the
  dodge for a file whose inline region is smaller than 1,000."* Applying it to `crates/` without
  re-running that table asserts an untested equivalence between the two trees' test layouts.
- **700 / 1,000 (seeds)** — ratchet mechanics, not size claims (`scripts/check-file-size.sh:262-267`).
  The seed/gate asymmetry matters concretely here: **35** engine files are over the 700 seed, so a
  reseed carries **four files in the 700–800 band that the gate does not refuse**.

**Was there ever a decision about engine file sizes? No — and the absence is documented.** Four
independent forms:

1. **Case 15b positively pins `crates/` out of scope** (`scripts/check-file-size.test.sh:853-860`):
   it plants `crates/other/src/elsewhere.rs` at 1,100 lines and asserts exit **0** and *"and it is
   not named"*. Its header frames this as guarding against *accidental* widening. This is the
   strongest evidence in the repo — not silence, but an assertion written when `crates/` was a
   plausible future path and never revisited.
2. **ADR 0140 states the pathspec as a fact about the app** (`docs/decisions/0140-…:70-72`), dated
   three weeks *after* the move, to argue that `.md` files are out of scope — and never notices that
   `crates/` is also outside. The cleanest available proof the pathspec was never re-examined.
3. **The engine move carried zero size-gate discussion.** `265c2a6c`'s message discusses three CI
   guard defects and a run-marker rename; its CI additions are stray-process and lock-yank guards
   only.
4. **One stale doc claims the opposite.** `docs/features/honest-turn-outcome-surfaces-known-gaps.md`,
   §5 item 8 ("`fulcrum`'s `normalize.rs` holds four subjects"), says *"Fulcrum has no file-size ratchet
   … its walk never sees fulcrum's `src/`"* — true when the
   engine was an external repo, false as a description of this tree. *(Dated note, 2026-12-18: this entry
   used to cite `…known-gaps.md:148-155`. That anchor was already stale before the retry-budget branch —
   the item sat at line 153 on `main` — and the branch kept moving the anchor, so even the figure the
   note first recorded for where it moved was stale by the time this sentence was written; chasing the
   number is a treadmill, and this fix deliberately re-cites no line.
   The repo forbids `file:line` citations for exactly this reason, so the anchor is replaced by the
   section + item name, which moves with content rather than with line count.)*

### Q4. What would closing the gap cost, and which option does the evidence support?

Five options were costed. **One is eliminated by the mechanism itself, not by cost.**

**(d) "Widen but exempt the pre-existing breaches" — NOT AVAILABLE.** An exemption buys exactly one
thing: *freedom from the ledger/ratchet*, never freedom from the hard gate. The code path is
explicit (`scripts/check-file-size.sh:856-861`, verified in this run):

```
if ((measured_count > gate)); then
  … printf '  %s: %s code lines%s — over the %s-line HARD GATE, and an exemption does not cover the gate\n'
```

**All 43 files are over their class gate** — that is how they were selected — so a 43-row exemption
table would gate exactly what the gate gates today while *removing* the ratchet from all 43. Three
further blockers: the exemption table is **production-only** and validated against the production
walk (`:1168`), so all 12 test-class breaches are unrepresentable; every row owes a **cited reason**
(`:1157-1159`) and the two existing rows are ~700 characters of argument each, with no such
available for `anthropic.rs`; and `:342-343` instructs readers to treat the reasons as *"WHAT IS
UNCOVERED, NOT AS COVERAGE"* — the repo has already **pruned** exemptions on that ground
(`:328-341`).

**(a) Widen the pathspec + reseed both ledgers.** Cheapest real option. One literal at `:516`, plus
~3 comment strings that state the pathspec. But the harness is where the cost is:

- **Case 15b must be rewritten**, not deleted — it is the one case whose entire purpose is to pin
  the boundary being moved.
- **The harness mirror's pathspec must move in lockstep** (`scripts/check-file-size.test.sh:1110`,
  deliberately duplicated from the guard) or the walk-count agreement pins redden.
- **The reseed must be COMMITTED, not staged.** The harness asserts the tracked ledger is clean
  (`:1705-1706`); a staged-but-uncommitted `--update` line reddens exactly one check, reproduced in
  this run. So the pathspec edit and the ledger reseed **cannot be split across commits** or `main`
  is red between them.
- **The guard's output changes**: case 18d's largest-production-file needle moves from
  `naming.rs 2007` to `anthropic.rs 2862`, and ADR 0112 quotes the former.

**(b) Widen with a separate ledger and possibly separate thresholds.** The script is shaped for it —
three `case` statements over a class name (`:585-604`), with `:581-584` stating the design rule
verbatim: *"the only thing that differs is these four values. A second copy of the machinery for the
test class is what would drift."* A third class costs ~150–250 lines across eight class-touching
sites, and fights two things: exemption validation is production-only (`:1168`), and the vacuity
floors measure the **combined** walk (`:1141-1148`). Its one real advantage is that the desktop
ledger stays byte-identical — which is not nothing, because `check-lib-size.sh:350` reads that file
at run time and `docs/agents/file-size.md:614` cites a row by number.

**(c) A new engine-specific gate script.** The only option touching no invariant-bearing file — and
the only one forfeiting every invariant. The `check-lib-size.sh` precedent is for a 488-line
one-file no-ledger script (`:17-22`); a `crates/` gate needs a walk, classifier, ledger and harness,
and copying `check-file-size.sh` is exactly the "second copy of the machinery" `:581-584` forbids.
A thin hand-rolled version loses the vacuity floors (`:136-142`, *"this guard's most important
line"*), the unreadable-file refusal (`:355-375` documents the confident-green failure it prevents),
the malformed-ledger refusal, and case 13's `#[cfg(test)]`-cut detector.

**(e) Do nothing to the gate; record the gap.** Smallest cost, and the repo does have the habit
(ADR 0112 `:54-62` records a dodge it does not close). But it is the one option that fails this
repo's own governing discipline, quoted at `AGENTS.md:60-68`: *"a command that checks less than you
think still exits 0, so read what a run actually selected."* The guard is precisely that command —
exit 0 over 181 files it never opened. The honest framing for (e) is not "the engine is out of scope
by decision" (no such decision exists) but "the engine arrived by merge and the pathspec was never
widened; this records that as a known, unfixed gap."

| | (a) widen + reseed | (b) widen + separate ledger | (c) new script | (d) exemptions | (e) document only |
|---|---|---|---|---|---|
| Script edits | 1 literal + ~3 comments | ~150–250 lines, 8 sites | 0 | 1 literal + 43 rows | 0 |
| Harness edits | 15b rewrite, mirror `:1110`, 1571/1579 | all of (a) + a third class | 0 | 15b rewrite | 0 |
| Gates engine's 181 files | **yes** | **yes** | only what you write | gate yes, ratchet no | **no** |
| Gates inline `#[cfg(test)]` regions | **yes** | **yes** | probably not | gate only | **no** |
| Keeps the guard's invariants | yes | yes | **no** | yes | yes |
| Atomic-commit constraint | **yes** | **yes** | none | n/a | none |
| Blocked on threshold provenance | yes | more so | yes | — | no |

### Q5. Does grandfathering 43 files defeat the gate's purpose?

**No — by this repo's own definition of what a ledger entry is, and the counter-consideration is
procedural rather than philosophical.**

The repo is explicit that a ledger entry means *"grandfathered, may not grow"* and is *"never
revisited"* (`docs/agents/file-size.md:441-443`, `:560-563`), and that **no trigger ever obliges a
split** — *"'Under the bar and not worth it' is a legitimate terminal state"* (`:672-674`). The
guard is *"a LOOK-AT TRIPWIRE, NOT A DEFECT THRESHOLD"* (`:8-17`). By that standard grandfathering
`anthropic.rs` at 2,862 does not bless 718 lines of provider code; it freezes 718 production + 2,144
test lines and makes every future test in that file a visible `--update` diff. The desktop tree
already grandfatheres a 2,007-line production file and a 5,537-line test file, and `file-size.md:672-674`
calls that the design, not a leak.

**The counter-consideration is one the repo names itself.** `file-size.md:583-587` records that a
**first** ledger entry is *"only a diff line"* and cites `bd3650dc` — an instance of one committed
unread and unactioned. A reseed adds **47 first entries at once**, in a PR whose headline number is
"+47 rows". That is the highest-volume instance of a failure the doc already documents. And
`:566-582` notes *"no CI in this repo reads a PR body"*, so the review obligation is a human promise.

The strongest form of the outcome: widening **with** a reseed gates every *new* engine file from day
one at 800/1,000 with no entry — which is the strongest form a ratchet can take for a tree it has
never seen.

### Q6. Is the "subject count decides whether a split is DONE" rule enforced?

**No. The gap is real, and it is load-bearing rather than cosmetic.** `grep -rn 'test attributes\|#\[test\]\|#\[tokio::test\]' scripts/ .github/workflows/` returns **0 hits**;
`docs/agents/test-counts-and-splits.md` offers only **manual** instruments (`:131-141`).

Three facts make it matter here:

1. **ADR 0112 makes the prose rule the sole defence for a known hole** (`:52-62`): *"The 1,000 gate
   does not close the dodge for a file whose inline region is smaller than 1,000. What closes that
   remainder instead is not a number: it is `AGENTS.md`'s subject-count rule."* The repo assigns its
   sub-1,000 remainder to an unenforced rule.
2. **The engine has that shape at scale**: 19 of the 31 over-gate production files have an inline
   region over 700 code lines — exactly where a relocation out of the production file lands the
   region under the 1,000 test gate while the parent drops under the 700 seed. `tool_specs.rs`
   (1,385 total / 1 production line) is the maximum case.
3. **The rule is already known-violated in-repo**, by its own doc's admission:
   `docs/agents/test-counts-and-splits.md:161-200` carries a "Known live violations" ledger and says
   the list is *"verified but NOT exhaustive."*

Note the enforcement trap, reported not designed: the rule forbids *">~25 **unrelated** tests"*, and
the doc explicitly rules that a 60-test block over ONE subject is correct. A hard gate at 25 would
gate the wrong quantity and redden a block the doc permits.

### Q7. What is the CI cost?

Only one job runs these: **`Shell scripts`** (`.github/workflows/ci.yml:486`), which runs the
harness (`:635-636`), `check-lib-size.sh` (`:661-662`), the real-tree guard (`:760-761`) and
`--self-test` (`:770-771`). Measured: the guard runs in **0.63 s**, the full harness in **21.4 s**.
Widening adds 181 files to 912 (+20 %); the harness re-walks the tree several times, so the realistic
delta is **+2–4 s on a 21 s job**. Immaterial as runtime.

The real cost is **failure surface and merge discipline**: three new things can red that cannot today
(an unreadable engine file, a malformed hand-edited ledger line, a dead row after an engine rename),
and under (a) the pathspec and the ledger **must land in one commit**. A contributor without the
reseed sees the same 43 files reported twice, in two steps, with two different framings.

---

## Evidence

**Instrument.** Every engine figure in this report comes from the guard's own functions rather than
a reimplementation, so it cannot disagree with what CI computes: `code_lines`
(`scripts/check-file-size.sh:380-389`) and `classify_file` (`:545-554`), over
`git ls-files -z -- crates` filtered to `.rs`. Classification is deterministic on path, so no file's
class was uncertain. Reproduce with:

```bash
git ls-files -z -- crates | tr '\0' '\n' | grep '\.rs$' | while read -r f; do
  n=$(grep -vcE '^[[:space:]]*(//|\*|/\*|$)' -- "$f")
  case "/$f" in */tests/*) c=test ;; *) c=production ;; esac
  printf '%s\t%s\t%s\n' "$c" "$n" "$f"
done | sort -t$'\t' -k2,2rn
```

**Verified at HEAD `38e0335d`** (2026-12-15) in worktree
`/home/daniel/Coding/Archimedes/archimedes-file-size-crates-research`, branch
`feature/file-size-crates-research`. The guard exits 0 and leaves both ledgers byte-identical;
nothing in this research modified the tree.

**Credibility.** Primary sources only: the scripts themselves, the committed baselines, the ADRs,
and `git log`. No web sources were needed — every question here is answerable from this tree, which
is itself a finding: the repo's own documentation was the only source for the thresholds' provenance,
and it does not mention the engine.

**Key citations.**

| Claim | Citation |
|---|---|
| Guard pathspec, `crates` absent | `scripts/check-file-size.sh:516`; `grep -c crates` → 0 in script + both ledgers |
| Instrument + classifier | `scripts/check-file-size.sh:380-389`, `:545-554` |
| Inline test modules counted | `scripts/check-file-size.sh:43-49` |
| Exemption does not cover the gate | `scripts/check-file-size.sh:856-861` (verified in-run) |
| Exemption table is production-only | `scripts/check-file-size.sh:1168` |
| 800 gate provenance + its blast-radius claim | `scripts/check-file-size.sh:249-261` |
| 600–800 is a judgment band, not measured | `docs/agents/file-size.md:83-84` |
| Test gate = dodge arithmetic, not size | `docs/decisions/0112-…:26-32`, `:48-62` |
| `crates/` pinned out of scope by test | `scripts/check-file-size.test.sh:853-860` (verified in-run) |
| Harness mirror pathspec | `scripts/check-file-size.test.sh:1110` (verified in-run) |
| Staged-ledger red | `scripts/check-file-size.test.sh:1705-1706`; `docs/agents/repo-gotchas.md:805-810` |
| Engine move touched no size file | `git show --name-only 265c2a6c -- <size files>` → empty (verified in-run) |
| ADR 0140 states the pathspec post-move | `docs/decisions/0140-…:70-72` |
| Stale "Fulcrum has no ratchet" claim | `docs/features/honest-turn-outcome-surfaces-known-gaps.md` §5 item 8 (symbol/name anchor, not a line range — see the dated note in Q3 item 4) |
| First ledger entries go unactioned | `docs/agents/file-size.md:583-587` (`bd3650dc`) |
| Subject-count rule is unenforced | `grep` over `scripts/` + `.github/workflows/` → 0 hits |
| "A command that checks less than you think still exits 0" | `AGENTS.md:60-68` |

---

## Unresolved Contradictions

**One, resolved by measurement.** A pass in this run reported `crates/` raw LOC as 159,131 and a
61.4 % raw/code ratio; a second reported 149,131. Direct measurement settles it at **149,131**
(`git ls-files -z -- crates | … | xargs cat | wc -l`), giving a ratio of **51.3 %** — which places
the engine *inside* `AGENTS.md`'s 40–60 % band rather than above it. The 159,131 figure is wrong and
should not be quoted.

**One, open.** Whether 800/1,000 is the *right* threshold for engine code cannot be settled from
this tree. The provenance finding says the numbers were never derived from engine files; it does not
say what engine files ought to be gated at. That is a decision for a person, and it is the hinge
between option (a) and option (b): if 800 is defensible for the engine, (b) collapses into (a) plus
machinery for the sole benefit of not shifting the desktop ledger's row numbers.

---

## Gaps

1. **The threshold decision is unmade.** Nothing in this report decides whether 800/1,000 applies to
   engine code or must be re-derived. A person must settle it before (a) vs (b) can be chosen.
2. **ADR 0112's dodge table has not been re-run against the engine.** Its form is tree-agnostic but
   all six evidence rows are app-tree paths. The engine's inline/extracted test distribution is
   measured here only at the level of "19 of 31 over-gate files have an inline region over 700".
3. **No precedent exists for recording a *guard-coverage* gap instead of closing one.** The repo
   records *file-size* gaps (ADR 0112's honest boundary; `docs/features/*-known-gaps.md`) but nothing
   found covers a gate that does not reach a whole tree. Option (e) has no in-repo precedent.
4. **Case 15b's rewrite is a decision, not an edit.** It is the only case pinning the boundary being
   moved, and its header states the pin as protection against *accidental* widening — so whoever
   widens must decide whether the guard was right for 27 days and say so.

### Next step

**Plan from this report — start with the threshold question (Gap 1), because it is the only fork
that changes the shape of the fix.** If 800/1,000 is defensible for the engine, the work is option
(a): one pathspec literal, case 15b rewritten, the harness mirror at `scripts/check-file-size.test.sh:1110`
moved in lockstep, and a **committed** (not staged) reseed of both ledgers — all in one commit. If
the engine needs different numbers, it is option (b) and the class machinery at
`scripts/check-file-size.sh:585-604` must be extended first.

Two things the plan must carry forward: **do not** hand-add a `bridge.rs` row to either baseline (the
pathspec was never meant to reach `crates/`, and a lone engine row in a ledger whose other rows are
all app-tree would misrepresent the gate's coverage), and note that `bridge.rs` at 1,005 production
code lines is the **least** representative example of the population — `tool_specs.rs` at 1
production line out of 1,385 is the shape the gate exists for.