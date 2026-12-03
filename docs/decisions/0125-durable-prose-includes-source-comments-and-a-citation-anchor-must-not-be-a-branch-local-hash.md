---
status: accepted
date: 2026-12-01
superseded-by:
---

# **Durable prose includes source comments**, a citation anchor must not be a **branch-local hash**, and the citation rule stays **unguarded**

The squash-merge convention at `AGENTS.md`'s `## Conventions` bullet *"Squash-merge feature branches
into `main`"* makes every per-issue commit on a branch unreachable the moment the branch is deleted. The
rule that follows from it has been **recited by name in seven files, reproduced in full in four ADRs,
and enforced by nothing** — and until this file there was **no ADR for it**. It lived in the *gotchas*
corpus (`docs/agents/repo-gotchas.md`), not the *decisions* corpus, despite `AGENTS.md`'s own
**Docs** bullet prescribing an ADR for a durable decision with rejected alternatives. That absence is
why ADR 0119 and ADR 0120 each had to restate the reasoning inline rather than point at it, and it is
why the rule's scope sentence — *"in durable prose"* — was **never tested against code comments**. It
was never tested, and the tree answers the question anyway: `src/` holds **0 reachable hash citations
out of 23**, while `docs/decisions` + `docs/features` sit at **48% reachable**. That is exactly the
distribution a rule that never applied to code would produce.

This file states the four decisions, in the durable corpus, so the next branch does not re-create the
bug.

**Nothing here cites a commit hash as its evidence.** `docs/agents/repo-gotchas.md` records why: the
squash-merge convention makes every per-issue commit on a branch unreachable the moment the branch is
deleted, so in durable prose the citation is the **file, the symbol and the test name** — which cannot
be orphaned at all — or the **ADR / issue number**, or the **PR number**. An ADR about orphaned hashes
that cites an orphaned hash is the bug reproducing itself, and this branch's own PR number was not
known when this file was written. The only short hashes that appear below are in **§6's table of the
things being removed**, in a column whose heading says they are unreachable, plus the **false-positive
table in §5**, whose every token is an example of a string that is *not* a commit. Nothing else.

## 1. **"Durable prose" includes `.ts`/`.tsx`/`.rs` comments and doc-comments**

This was the blocking question, and it was a **human decision, not a measurement** — `docs/research/orphan-commit-hash-citations-in-src.md`
named it as the one gap that had to close before any sweep, because it decides whether the sweep is a
*fix* or a *scope expansion*. Both normative statements of the rule (`AGENTS.md`'s squash-merge bullet
and `docs/agents/repo-gotchas.md`'s first bullet) said *"in durable prose"* and then immediately scoped
their own measurement to `docs/decisions` + `docs/features`. Nothing extended or narrowed it for code.

**Decision: it includes them.** A comment in a shipped `.ts`, `.tsx` or `.rs` file is prose that outlives
its branch exactly as an ADR does — it is read on the same path, cited by the same readers, and it dies
to the same squash. The distinction that was never available is the useful one: a comment is *more*
fragile than an ADR, not less, because the file it lives in is refactored and moved while the ADR is
append-only.

The evidence that the ambiguity was load-bearing rather than academic is the reachability asymmetry,
re-measured at this branch's HEAD with the `{7,8}` instrument (§7):

| Tree | Hash citations that resolve to commits | Reachable from `main` |
|---|---|---|
| `docs/decisions` + `docs/features` | 463 | **224 (48%)** |
| `src/` (TypeScript) | 23 | **0** |
| `src-tauri/` (Rust) | 7 | **2** |

The `src-tauri/` pair matters more than it looks. Both of those two sit on `main`'s **first-parent**
line — the durable, survive-the-squash line, which is what the rule asks for — and one of them is a
`parents=2` squash commit, the canonical compliant shape. (The other is a single-parent commit that was
merged rather than squashed; what makes it compliant is that `main` reaches it, not its parent count.)
So the compliant behaviour already
exists in first-party code, twice, and the other five do not — this is not a rule code cannot follow, it
is a rule code was never told it had to follow.

**The scope sentence is amended in place** in `docs/agents/repo-gotchas.md`, and the `AGENTS.md` bullet
now says *"source comments are durable prose too"*. Both point here.

## 2. The anchor is **content-first**: a four-step ranking, and a branch-local hash is never the citation

Ranked, in order. Take the first anchor that exists and is reachable from `main`:

1. **The file + symbol + test name.** `lib/workflowEdgeWrite.ts`'s `nextSlugsAfterConnect`;
   `the_three_task_tables_are_in_schema_and_have_no_gate_entry`. This cannot be orphaned, because it is
   not a pointer into the object store — it is a pointer into the tree the reader already has. ADR 0119
   and ADR 0120 both promoted it above `AGENTS.md`'s two original options and both cite this way; that
   promotion is adopted here as the *first* rank rather than a third option.
2. **The ADR / issue number.** `ADR 0035`, `issue #179`. Structurally orphan-proof, and by measured
   prevalence already the dominant citation shape in this repo by nearly two orders of magnitude: **2,544
   `ADR NNNN` references in `src/` + `src-tauri/` alone** (1,431 more in `docs/`), against **30 hash
   citations that resolve to commits** in those same two directories. That margin is why this rank sits
   second and not third — the shape is already what a reader of this codebase expects to find.
3. **The PR number.** `(#151)`. The rule's own historical first choice, and well used in `docs/`. It is
   rank 3 rather than rank 1 for a reason the corpus already wrote down twice: **at authoring time the
   branch is unmerged and `gh` may be unauthenticated, so the number cannot be read.** A rule whose
   first choice is unknowable at the moment of writing is a rule that gets skipped.
4. **The `main`-reachable squash hash.** The last resort, and the only hash form this rule permits.
   Measured: in first-party code it is all but absent — **2** reachable hash citations in `src/` +
   `src-tauri/` combined, against **28** unreachable ones. It is permitted and it is rare; the ranking
   keeps it last so it stays that way.

**A branch-local hash is never the citation.** Not as a dating anchor, not as credit for a landing, not
as "the tree I measured this at". If none of ranks 1–4 exists, the sentence must be rewritten so it does
not need one — which is possible in every case examined here, because in every case the prose already
contained the claim it was pointing at.

Two blockers to rank 3 that are already recorded and are not solved here: the number is unreadable at
authoring time, and `AGENTS.md` warns that a plan carries stale baselines within hours. Both are reasons
the ranking starts with content, not reasons to skip the ranking.

## 3. When a hash was the **evidence**, quote the evidence into the prose **before** the hash goes

The existing clause — *"when a hash is the evidence for a claim, quote the text verbatim so the claim
survives the object"* — is kept, and this ADR adds the ordering the sweep needs: **quote first, then
delete the hash.** Deleting first and remembering to quote later is how a claim gets silently downgraded
to an unverifiable assertion, which is the failure the sweep exists to remove.

The ordering is not stylistic. Four of the sites in §6 nominate the object as the version of record in
so many words — one says the commit *"and its message are the record of the attempt"* — and one records
a re-derivation of a **frozen wire contract** whose tree has left this repository entirely. For those,
removing the hash without first transcribing what it held destroys the claim while leaving a sentence
that reads as though it still supports one. A citation that reads as supported and is not is worse than
an honest gap.

Corollary, and it is the test to apply at each site: **if you cannot quote the evidence, the sentence
must lose the claim too.** Several of the objects in §6 have empty bodies, so there is nothing to quote;
the prose that pointed at them must therefore be rewritten to assert only what the tree still shows.

## 4. **No CI guard**, and the reason

The card this ADR closes assumed a guard was impossible because the regex was noisy (dozens of raw hits
against a handful of real citations). **That premise is obsolete** — see §5's discriminator. The guard is
therefore *feasible*, and it is still declined, for two reasons.

**Its verdict is clone-dependent, so it can report violations a contributor cannot reproduce.** Eight of
the thirteen `src/` hashes resolve in a clone that has fetched the pull refs and resolve in no fresh
clone, because `refs/pull/*/head` is not in `.git/config`'s fetch refspec. CI would have to run the
incantation `docs/agents/repo-gotchas.md` documents —
`git fetch origin '+refs/pull/*/head:refs/remotes/origin/pr/*'` — deliberately, just to agree with a
developer's machine. A green/red that depends on which refs you happen to hold is not a measurement.

**`AGENTS.md` already refuses this class of gate, in the corpus's own words.** Its ADR-number bullet,
after explaining that an "expect nothing" collision gate can never be satisfied, says:

> a gate that always fails is worse than no gate, because it trains the next agent to wave the check off
> as broken noise and skip it.

That sentence was written about a different gate and it transfers exactly. A guard that reddens on
citations nobody can fix from a fresh clone does not fix citations; it teaches the next agent that the
citation check is broken noise. The rule is culturally binding and the corpus treats it as such — seven
files recite it and four ADRs reproduce it in full. That is the enforcement mechanism, and it is the one
this repo has chosen for prose rules generally: **zero** of the existing `scripts/*.test.sh` guards reads
`docs/` for content.

### The revisit condition, and the discriminator that will make it cheap

**Build a guard only if a second sweep finds new orphan-hash citations *after* this rule is
unambiguous.** §1 and §2 are the disambiguation; until they have been in the tree long enough to be the
rule a writer actually reads, every new orphan is evidence about the ambiguity, not about enforcement,
and a guard would be built to fix a problem the ADR was the fix for.

When it is built, the false-positive problem that killed the idea is **already solved and costs one
line**: the discriminator is not a regex, it is

```sh
git cat-file -e "$h^{commit}"
```

and it kills every known false-positive class for free, because none of these strings resolves to a
commit object (each verified at this HEAD):

| Token | What it actually is | `git cat-file -e "$h^{commit}"` |
|---|---|---|
| `6e6a861a` | a palette alpha hex | fails — skipped |
| `00001243` | a decimal cost fixture | fails — skipped |
| `1664525` | the LCG multiplier constant | fails — skipped |
| `a3f9c10` | the deliberate `"a3f9c10", // seven chars` counter-example | fails — skipped |

That last row is the reason the discriminator is the right shape rather than a merely convenient one:
the tree contains a token that exists *specifically* to defeat a length-and-charset regex, in a file
whose author put it there on purpose. Any guard built on pattern matching has to special-case it; a
guard built on object resolution never sees it.

## 5. The instrument: `gh api` is sound, and **`git fetch origin <sha>` is vacuous**

The one place the corpus says a claim is re-runnable currently offers a broken instrument, so this
section exists to be quoted into `docs/agents/repo-gotchas.md`:

```sh
# SOUND — asks the server, and answers even for an object your clone holds
gh api "repos/archimedes-codes/archimedes/commits/<full-sha>" --jq '.commit.message'

# VACUOUS as a server test — do not use it to claim "this hash is reachable"
git fetch origin <sha>
```

`git fetch origin <sha>` is vacuous **for any object the clone already holds**: git never contacts the
server. Measured under `GIT_TRACE=1`, a fetch-by-sha of a held object emits no ssh and no upload-pack —
only a local `rev-list` and a `FETCH_HEAD` write. So every fetch-by-sha "success" proves **locality**,
not server availability, and a loop written this way reports the unreachable as reachable with complete
confidence. This is the same class of error `docs/agents/repo-gotchas.md` already records for `gh api`
(a loop that printed "all 11 commits present on GitHub" for 11 that were all absent): a wrong answer that
is well-formed and fast.

Two further cautions, both already paid for:

- **`gh api` writes its error body to STDOUT, not stderr**, so `2>/dev/null` does not suppress a 404/422
  and a `-n "$(...)"` truthiness test is *true for every failure*. Branch on exit status.
- **Prefer the full sha** (`git rev-parse <h>`, which is itself a locality test and not a reachability
  one). A 7- or 8-hex prefix *is* accepted by the endpoint — measured — but it is an abbreviation, so it
  can be ambiguous and it makes the recorded claim less reproducible than the object it names.

The containment question is a third, separate instrument — `git for-each-ref --contains <h>` answers
"does any ref here hold it", which is neither of the two questions above — and it **over-counts dead**,
because GitHub can serve commits reachable from nothing it advertises.

## 6. The 28 citations being removed, and their strata

Every token in the **Hash** column below is **unreachable from `main`** — that is the column's meaning,
and it is the only reason any short hash appears in this file. Counts re-measured at this branch's HEAD
with the `{7,8}` instrument (§7): **28 citations, 17 distinct hashes, 0 reachable from `main`** — 23
citations on 21 lines across 12 files in `src/`, plus 5 in `src-tauri/`. (`src/` shows 21 lines for 23
citations because two lines each carry two hashes; one of those lines carries the worst site and a
decorative one in the same sentence, which is why the fix's unit is per-hash, not per-file.)

The **Server** column is `gh api`, the only sound instrument: `422` means the object is gone from GitHub
and unrecoverable anywhere; `pull-ref` means a local ref that came from a pull-ref fetch holds it, so a
plain clone does not have it but the fetch in §4 recovers it. The five `422` rows were re-tested at this
HEAD; the `pull-ref` rows are the local-ref measurement and were not re-sent to the server here.

| Site | Hash — **unreachable from `main`** | Server |
|---|---|---|
| `src/components/ChatStreamDirectoryCompletion.test.tsx:1154` | `2562452` | `422` |
| `src/components/ChatStreamDirectoryCompletion.test.tsx:1308` | `560f610` | `422` |
| `src/components/ChatStreamDirectoryCompletion.test.tsx:1343` | `560f610` | `422` |
| `src/components/ChatStreamDirectoryCompletion.test.tsx:1369` | `560f610` | `422` |
| `src/components/ChatStream.tsx:459` | `560f610` | `422` |
| `src/components/CodemodeCard.test.tsx:40` | `0966c4c0` | `pull-ref` |
| `src/hooks/useMentionPicker.ts:275` | `86afd0d` | `422` |
| `src/lib/attention.test.ts:984` | `4a6dd8d` | `422` |
| `src/lib/attention.test.ts:1020` | `4a6dd8d` | `422` |
| `src/lib/paletteCompleteness.test.ts:1712` | `73d667fd` | `422` |
| `src/lib/skills.test.ts:1037` | `2562452` | `422` |
| `src/lib/skills.ts:482` | `2562452` | `422` |
| `src/lib/skills.ts:490` | `560f610` | `422` |
| `src/lib/taskPrompt.test.ts:237` | `3ebab9e2` | `pull-ref` |
| `src/lib/taskPrompt.ts:55` | `3ebab9e2` | `pull-ref` |
| `src/lib/tauriBoundary.test.ts:35` | `9fa594e` | `pull-ref` |
| `src/lib/tauriBoundary.test.ts:35` | `c4c10a0` | `pull-ref` |
| `src/lib/tauriBoundary.test.ts:36` | `bc77cb8` | `pull-ref` |
| `src/lib/toolDetailsRegistry.test.ts:47` | `29b16df` | `pull-ref` |
| `src/lib/toolDetailsRegistry.test.ts:60` | `1483d94` | `pull-ref` |
| `src/lib/toolDetailsRegistry.test.ts:60` | `db4f4ca` | `pull-ref` |
| `src/lib/toolDetailsRegistry.test.ts:141` | `db4f4ca` | `pull-ref` |
| `src/lib/toolDetailsRegistry.test.ts:217` | `29b16df` | `pull-ref` |
| `src-tauri/src/commands/files/completion.rs:436` | `560f610` | `422` |
| `src-tauri/src/storage/db/tests/advise_outcome.rs:16` | `f5de1834` | `pull-ref` |
| `src-tauri/src/test_support.rs:213` | `5e3cfc6` | `pull-ref` |
| `src-tauri/tests/ipc.rs:14` | `5d87ecf` | `pull-ref` |
| `src-tauri/tests/permission_gate_db.rs:8` | `27e367cd` | `pull-ref` |

`src-tauri/` holds two further hash citations that **are** reachable and are **not** part of this sweep —
the two first-parent commits of §1. They are the compliant shape, they stay, and a reader who greps
`src-tauri/` and finds seven rather than five should read them as the target, not as a missed site.

## 7. Re-measuring any number in this file

Every count above is a claim about a moment. `AGENTS.md` warns that plans carry stale baselines within
hours, and the research report this file supersedes in part was measured at a different HEAD, so
re-measure before quoting:

```sh
# first-party code: the off-main citations (this branch's HEAD: 28 lines)
grep -rEno '\b[0-9a-f]{7,8}\b' src/ src-tauri/ | while IFS=: read -r f l h; do
  git rev-parse --verify -q "${h}^{commit}" >/dev/null 2>&1 || continue
  git merge-base --is-ancestor "$h" main 2>/dev/null || echo "$f:$l $h"
done

# docs: the reachable share, SCOPED TO THE TWO DIRECTORIES THE RULE'S OWN MEASUREMENT USED
for d in docs/decisions docs/features; do
  grep -rEno '\b[0-9a-f]{7,8}\b' "$d" | while IFS=: read -r f l h; do
    git rev-parse --verify -q "${h}^{commit}" >/dev/null 2>&1 || continue
    git merge-base --is-ancestor "$h" main 2>/dev/null && echo R || echo O
  done
done | sort | uniq -c
```

**Do not fold `docs/research` into that second one and keep the percentage.** The 48% figure is
`docs/decisions` + `docs/features` only; with `docs/research` folded in the site count changes and the
share moves with it. A percentage quoted outside the directory pair that produced it is a number whose
scope has been silently widened, which is the failure mode this whole card is an instance of.

## Considered options

**Quote-then-strip as the *general* policy (rejected).** `AGENTS.md`'s recipe — transcribe the message
verbatim, then drop the hash — is correct in principle and has been executed once in this repo. It cannot
be the *general* rule for three measured reasons:

- **Impossible for three of the thirteen hashes.** One has an empty body (a 63-byte message, subject
  only) and two are **merge commits** (`parents=2`, empty body) — there is no text to quote. A policy
  that cannot be executed on 23% of the population is not a policy, it is an exception list.
- **Unnecessary where the message is already durable.** For five of the thirteen, the full body already
  appears verbatim inside a `main`-reachable squash commit. Quoting it again duplicates text that is
  already safe, in the file least able to hold it.
- The remaining five are the real case: reasoning already tracked, **only quantitative tails**
  object-only. §3 is the rule for those, and it is a narrow rule, not a policy.

**Re-point to the squash hash as the *default* (rejected).** This was the research report's adopted
policy and it is declined here as the *default*, though it survives as rank 4. Two reasons, both
measured:

- **It is unavailable exactly where it is needed.** Five of the thirteen have no citable PR number *and*
  no server object at all — their squash targets are the ones that landed without a PR, so a reader
  cannot reach GitHub from them either. And three of the seven squash targets carry **no PR number in
  their subject** at all, so for those, the squash hash is the *only* thing a re-point could produce.
- **It ships new bare hashes into the tree — the exact class being swept.** A sweep that replaces 28
  unreachable hashes with 28 reachable ones has not reduced the population of hash citations; it has
  renewed it, in the one hash form that first-party code has almost never used (2 reachable sites against
  28 unreachable, §2 rank 4). §2's ranking
  puts the squash hash last for this reason: it is the only permitted hash form *and* the one most likely
  to be cited lazily.

**A CI guard (rejected).** §4. Clone-dependent verdict, and the corpus's own standing refusal that a gate
which always fails trains the next agent to skip the check. The discriminator (`git cat-file -e
"$h^{commit}"`) removes the false-positive objection entirely, so this rejection rests on the verdict's
reproducibility and on the corpus's stance on prose gates — **not** on the regex being hard to write. The
revisit condition in §4 is what has to change.

## Consequences

- **The sweep's unit is per-hash, not per-file.** Two of the hashes in §6 each span three files, two span
  two, one pair shares a single line, and one line carries a load-bearing citation and a decorative one
  in the same sentence. A per-file plan splits those and produces a half-fixed sentence.
- **`src-tauri/` is inside the rule.** Its five off-`main` citations are swept with `src/`'s 23. The card
  that started this measured `src/` only, and stopping at that boundary would re-create the scope
  ambiguity §1 exists to close, one directory over.
- **`docs/` is out of scope, and that is a decision, not an oversight.** `docs/` holds **318** off-`main`
  hash citations under the same instrument, **counted with this card's own research report excluded** —
  include it and the figure is 433, because the report that found the bug is itself a large holder of the
  thing it describes (see below). One file alone holds 120 of the 318
  (`docs/features/improvement-correctness-seams-closeout.md`). The truly-gone subset is counted at **35
  citations** in the upstream report, a figure **not reproduced here** — this branch re-measured the
  first-party-code counts and the `docs/` reachable share, and did **not** re-run the server-side `gh api`
  sweep over the whole `docs/` population, so 35 is carried as the report's claim and not as this branch's
  measurement. **None of the `docs/` sites has had a load-bearingness read.** Sweeping 318 sites without
  knowing which handful strand a reader is a mechanical diff that destroys claims to hit a number, so it is
  its own card. Note the recursion the docs card inherits: the research report which *discovered* this bug
  is, at this HEAD, the second-largest holder of off-`main` hash citations in `docs/` — **115** of them —
  every one named as an object being removed rather than cited as evidence, which is the same distinction
  §6's column heading draws. That is the correct shape for a report, and it is still 115 tokens; the docs
  card starts by deciding whether that shape is exempt or simply next.
- **`AGENTS.md:130` is untouched on purpose.** *"Squash-merge feature branches into `main`"* is the cause
  of this entire class of defect and it stays exactly as written. The convention is right; the citations
  were wrong. Anyone tempted to soften that bullet has misread this file.
- **ADR 0119 and ADR 0120 are not amended.** Their inline restatements are history and are correct as
  far as they go; new prose points here. ADR numbers are append-only and immutable in this repo.
- **The ADR-number collision set is stale in the corpus and this file does not fix it.** `AGENTS.md`'s
  ADR-number bullet asserts `0086` is the only duplicate; the directory now holds a second pair. That is
  the same rot class as this card — a durable doc carrying a count that rotted — and it is its own card,
  not this one's business. What this file *does* owe that bullet is the discipline it prescribes: the
  collision check was run for this file, the gate is **"no NEW duplicate"** and not "no duplicates", and
  the number was verified against the directory rather than derived from `max+1`.

## Amendment (2026-12-02) — `docs/` is in scope now, and the treatment is per-directory

**AMENDED 2026-12-02 — the `## Consequences` bullet that scoped `docs/` out has been discharged, and what
replaces it is a per-directory treatment, not one policy for the whole directory.** What stands unchanged,
and stands *harder* for having been tested against a classified corpus rather than asserted against an
unmeasured one: §1's ruling that a shipped `.ts`/`.tsx`/`.rs` comment is durable prose, §2's content-first
ranking with **a branch-local hash never the citation**, §3's ordering (quote the evidence *before* the
hash goes) and its corollary *"if you cannot quote the evidence, the sentence must lose the claim too"*,
§4's refusal of a CI guard with its clone-dependency argument and its revisit condition, §5's three
instrument warnings, §6's 28 first-party sites and the meaning of its **Hash** column, §7's warning not to
fold `docs/research` into a percentage, and all three rejections in `## Considered options`. This ADR is
NOT superseded and its `status` is unchanged — `accepted`, `date: 2026-12-01` and the empty
`superseded-by:` all stay, because nothing below reverses a decision; only the scope moves.

**The sentence this amendment exists to retire, quoted:** the `## Consequences` bullet at 325–339 says
**"None of the `docs/` sites has had a load-bearingness read."** That was true on 2026-12-01, and it is
the stated reason the bullet declined to sweep. It is false now. It is deliberately left standing above
exactly as written rather than edited — the accounting ADR 0016 and ADR 0082 both use, where the shipped
text is a true record of what was knowable the day it was written and the correction belongs below. The
read has been done: `docs/research/off-main-hash-citations-in-docs-the-classification.md` classifies every
site in the corpus, and Tasks 1–7 of `bugfix/orphan-hash-citations-in-docs-sweep` executed that
classification. Note what is *not* being corrected: the bullet's **conclusion** — that sweeping
unclassified sites "is a mechanical diff that destroys claims to hit a number" — was right, and is exactly
what made the eventual sweep safe. Only its premise has been overtaken.

### The per-directory treatment

The population is the **325** sites measured at `main` = `92822352` with the three exempt files excluded
(the instrument is §7's, `{7,8}`, tracked files only, kept = the token resolves to a commit **and** is not
an ancestor of `main`). `docs/roadmap/`'s 120 are a *separate* population — see below, they are not part of
the 325 and are not reachable by this instrument at all.

| Directory | Sites at `main` | Treatment | Still carrying a hash at this HEAD |
|---|---:|---|---:|
| `docs/features/` | **192** | **re-anchor** (157) + **exempt** (35 re-run coordinates) | **35** |
| `docs/decisions/` | **48** | **re-anchor**, all 48 | **0** |
| `docs/agents/` | **16** | **re-anchor** (14 provenance revs) + **quote-then-strip** (2 command operands) | **0** |
| `docs/research/` | **60** | **explicitly-marked-historical** (prose route, 19 files) | **60** |
| `docs/reviews/` | **9** | **explicitly-marked-historical** (prose route, 2 files) | **9** |
| `AGENTS.md`, `CONTEXT.md` | **0** | nothing to do | **0** |
| **Tracked population** | **325** | | **104** |
| `docs/roadmap/` (untracked) | 120 | **out-of-scope-by-disposability** — a measurement, not a judgement | not measurable |

Per-directory, not uniform, and the reason is that the directories do different jobs: `docs/decisions/` and
`docs/agents/` are *always-loaded current context* that a reader is told to act on, so a dead rev in one is
a broken pointer; `docs/research/` and `docs/reviews/` are *dated artefacts* whose revs are part of the
record of what was observed on a day, so rewriting them falsifies the artefact to tidy the count. The
residual is therefore **104 sites by decision**, not 104 oversights, and the classification file names each
one. A survivor not named there is an oversight — that is the whole point of writing the table down.

### Which clauses of the bullet above are overtaken, and on what

The bullet's figures were measured at `ac48f121` and the corpus moved. Each is corrected here rather than
edited there, and each correction names the one clause it touches — ADR 0082's accounting idiom.

- **`318`** is overtaken **on the count only**: the tracked population is **325** at `main` = `92822352`.
  The delta is exactly one site, and it is not this card's doing — one site arrived at
  `docs/agents/repo-gotchas.md:238` via **PR #233** *after* the classification was written, and the
  classification file names its rev. Everything else reads identically at both commits.
- **`433`** is overtaken **on the count only**: it is `318 + 115`, and the same sum at `main` is
  **453** = `325 + 128`. The instrument's *own* exemption is a third figure again: with all three exempt
  files un-filtered the corpus reads **481 sites / 58 files** at `main`, because ADR 0125's own §5/§6
  tables hold **28** and are themselves exempt (below).
- **"One file alone holds 120 of the 318"** is overtaken **on the denominator only** — 120 of the **325**.
  The concentration claim holds: that one file is
  `docs/features/improvement-correctness-seams-closeout.md`, and its 120 split 85 re-anchored to PR and
  symbol against the **35** coordinates named below.
- **"The truly-gone subset is counted at 35 citations in the upstream report, a figure not reproduced
  here"** is overtaken **on the not-reproduced clause**: the server sweep over the whole `docs/` population
  has now been run — all 143 distinct tokens of the 325-site population through `gh api`, branched on exit
  status per §5 — and it returns **21 objects / 35 sites**. The number was right; the caveat is what aged.
- **"the second-largest holder … 115 of them"** is overtaken **on both of its claims**. At `main` the
  salvage report holds **128**, which makes it the **largest** holder in `docs/`, above the closeout's 120;
  and the question it left open — *"whether that shape is exempt or simply next"* — is now answered
  **exempt**, on the ground §6's column heading already establishes: every token there names an object
  being removed, not a claim's evidence.

### `docs/roadmap/` is excluded by measurement, not by judgement

The 120 `docs/roadmap/` sites are out of scope because **they are not in the repository**, not because
they were judged not to matter. Measured here: `.gitignore:36` ignores the directory, `git ls-files
docs/roadmap/` returns **2** files against the 24 present in a full checkout, and those 2 tracked files
together hold **0** hash tokens. A session starting from a fresh clone cannot see the 120 sites, cannot
sweep them, and cannot measure having swept them; `finish` deletes the files on ship. That is a fact about
the instrument's reach. Anyone tempted to read this row as a verdict on the roadmap corpus should read
instead the classification file's *`docs/roadmap/`: out of scope, and the two tracked files stay*, which
records that the two tracked files hold facts with no second home — including the corpus's only citation-rot
measurement, which is part of the empirical basis this ADR's rule rests on.

### The coordinate exemption, and why a re-run address must not become a PR number

**35 sites are exempt**: `29d9563` ×33 and `93b6901` ×2, all in
`docs/features/improvement-correctness-seams-closeout.md`, named and justified in that file under *Re-run
coordinates*. They are not citations. They are **addresses a claim can be re-run against** — the prose
reads `re-run at \`29d9563\`, same` and `measured at \`29d9563\`, not at \`HEAD\`` — and the file states its
own reason at line 107: *"that is why the commands above name `29d9563` rather than `HEAD`."*

Substituting a PR number for one is not a downgrade, it is a destruction, for two reasons. A PR number
names a **diff**; a re-run address names a **tree state**, and the two are not interconvertible — the diff
does not tell a reader which tree to check out to reproduce a gate figure. And the mapping is not even
mechanical. Measured at this HEAD: both objects are merge commits (`parents=2`) unreachable from `main`,
which squash-merge erases by construction, and `gh api …/commits/<sha>/pulls` answers **PR #137 for both** —
while `29d9563`'s own subject carries **`#136`** (*"Merge origin/main (0.9.2, two-stage titling #136) into
feature/improvement-correctness-seams"*), a number belonging to a **different** PR, the one whose commits it
merged in. So "use the PR number" has two defensible answers for one token and they disagree, and neither
#136 nor #137 denotes the tree a reader checks out to re-run a gate. A PR number pasted over a coordinate
leaves a well-formed citation that points at nothing a reader can re-run against: the failure §3 exists to
prevent, wearing a compliant costume.

**This exemption is a declared exception to §2, and it is narrow.** §2 rank 4 permits only a
`main`-reachable hash, and these two are not reachable from `main` — that is why they are *exempt* and not
merely *re-anchored differently*, and why the exemption is written here rather than left to be inferred.
Both were re-tested at this HEAD through §5's sound instrument and both are **server-present**, so they are
recoverable by a reader who holds them even though `main` does not reach them. The recorded fallback, if a
future reader finds a coordinate unreadable, is to **translate it into a durable description of the tree
state** — not to re-anchor it, which is the move just rejected.

**Do not conflate the two 35s.** *35 sites are exempt* because they are re-run coordinates on 2
server-present merge commits. Separately, *35 sites cite one of the 21 objects the server refuses with
`422`*. The sets are **disjoint — measured intersection: 0 sites** (the 422 set sits 22 in
`docs/decisions/`, 6 `docs/reviews/`, 6 `docs/features/`, 1 `docs/research/`). A reader who merges them will
either salvage objects the server still serves or delete dead ones that were decided to stay.

**This amendment's own tokens are exempt on the same basis as §5 and §6's.** The two coordinates named
above are the **only** hashes this amendment adds, and they appear in a table whose column heading says
what they are — the sanctioned shape this file established for itself at 31 and §6. That is a deliberate
**third** home for a hash in this file, and it is an exception to the line above at 31 which claimed §5's
and §6's tables were the *only* ones; the exception is taken here, in the open, rather than by editing that
sentence. This file's own off-`main` count moves from **28** to **35** — the 28 of §5/§6 plus the **7**
coordinate tokens named in this amendment, and nothing else. The `main` identifier `92822352` appears here
too but is **not** in that count: `main` is an ancestor of `main`, so the instrument rejects it, and it is a
compliant rank-4 citation rather than an exempt one. The file remains exempt, and the exemption is stated
here in prose. **It is not enforced by a filter** — the instrument's three `grep -v` exclusions are a
convenience for reading a task total. With them removed the same instrument reports **481 sites / 58 files**
at `main`, and **383 / 25** at this HEAD: the **104**-site residual plus **279** sites in the three exempt
files (35 here + 151 in the salvage report + 93 in the classification file). A reader who wants the
population runs the instrument *without* the filters and reads the exemption here.

## Considered Options (amendment)

**§6's existing `## Considered options` is not edited.** All three of its rejections stand as written;
nothing below contradicts them. This section records what *this* decision rejected, in the house idiom
(`0025:52`, `0025:126`, `0080:247` all carry a separate `## Considered Options (amendment)`).

- **Uniform re-anchoring across all of `docs/` (rejected).** One rule for every site, the shape a
  mechanical sweep would take. Rejected on two measured grounds, each independently fatal. **(a) It deletes
  tree-state addresses.** The 35 coordinates and the 69 marked-historical sites are not stale breadcrumbs;
  they are the address a claim was measured at and the record of what was observed on a dated day.
  Re-anchoring `re-run at \`29d9563\`` to a PR number converts a reproducible instruction into a citation of
  a diff that no longer describes a tree — and it does so silently, because the result reads as fixed.
  **(b) It invents PR numbers for ambiguous tokens.** Two distinct failures, both measured. 42 sites in
  `docs/features/` sit on 17 hashes whose matched `main` squash carries **two** `(#NNN)` tags
  (stacked squash-merges) — there the sweep does not find the right number, it **picks** one. And 43 sites
  sit on 4 branch-side merge commits that squash-merge erases by construction, whose subjects never appear
  on `main` at all — there there is no number to find, so the sweep **manufactures** one. In both cases
  **a wrong PR number is worse than an orphan hash**: an orphan is visibly dead, a wrong number is
  confidently wrong, which is the exact failure mode §5 spends its whole section on. A policy that has to
  guess on 42 sites and invent on 43 more is not a policy, it is an exception list, and
  `## Considered options`'s first rejection above already refused that shape for being "an exception list".
- **A filter-enforced exemption (rejected).** The three exempt files could have been excluded by a guard,
  making the exemption self-executing. Rejected: a filter makes an exemption invisible, and an invisible
  exemption is indistinguishable from a blind spot — the next reader cannot tell a deliberate survivor from
  a directory nobody looked at, which is the exact ambiguity this amendment exists to close. The exemption
  is therefore declared in prose in all three exempt files *and* here, and the filters in §7's reading are
  documented as a convenience rather than as the mechanism. This is the same reason §4 declines a CI guard:
  a check that hides its own scope teaches the next agent to trust a number it cannot audit.
- **A new ADR (rejected).** The classification is substantial enough to want its own number and its own
  `## Considered options`, and the classification file said so. Rejected: a second ADR would duplicate a
  scope claim that already has a home in this file's `## Consequences`, and ADR numbers here are
  append-only and immutable — a rival ADR cannot amend the bullet it is superseding, it can only contradict
  it. `0126` is taken (PR #232); `0127` would create no new duplicate and was still not used, because the
  human chose an amendment and this file's own Consequences already model the in-place pattern at §1. The
  collision gate was re-run for this change: `ls docs/decisions/ | grep -oE '^[0-9]{4}' | sort | uniq -d`
  prints **`0086` and `0121`**, and this change adds no file, so it adds no new duplicate. The gate is
  *"no NEW duplicate"*, never *"empty output"* — a gate that can never pass is the failure `AGENTS.md`
  refuses in terms, and this ADR quoted it in §4 for exactly that reason.

## Amendment (2026-12-03) — §7's own figures are stale, and a third block reports what the first two skip

**Append-only, and it stayed that way.** Nothing above this heading was edited: `git show` of the commit
that adds this paragraph deletes **zero** lines under `docs/decisions/`, and §7's fenced `sh` block is
byte-for-byte what it was — same two fence lines, same two stanzas. **Read the next sentence carefully,
because a naive run of block 2 over the tree that contains this amendment does NOT print its documented
numbers, and that is expected rather than a regression.** Block 1 prints exactly its two documented lines
— `src/lib/palettes/default.ts:61 25eeaa12` and `src/lib/palettes/default.ts:63 f23487a1` — because `src/`
and `src-tauri/` were not touched. Block 2 prints its documented `70 O` / `252 R` when run against the tree
as it stood before this amendment existed (verified at `11109433` on 2026-12-03 by extracting
`git archive <pre-amendment> docs/decisions docs/features | tar -x -C "$SCRATCH"` and running the stanza
over the extracted files with **both** git calls pointed back at a real repo — `git -C "$SRC" rev-parse`
and `git -C "$SRC" merge-base`, which is what reproduces `70 O` / `252 R`), and
prints **`82 O` / `259 R`** when run over the tree of the commit that introduced this amendment —
for a reason stated in full below, "This file scans itself". **If block 1's two lines ever change, or block 2
changes on a pre-amendment tree, then a fenced block was edited: revert and append only.**

**And the recorded pair above is itself one line off, which is worth stating because it is this file's own
defect reproduced on this file's own sentence.** Re-run over the tree of the commit that introduced this
amendment it prints **82 O / 258 R**, not 259; over the merge commit that fans the two task branches
together it prints **82 O / 268 R**; and over the tree that carries this paragraph it prints 268 again. The
`O` figure is stable at 82 across all three, so the drift is entirely in `R` — reachable citations, which is
what prose edits add. Two readings, both true: the number was transcribed one off, and the paragraph two
paragraphs below correctly warns that this pair moves with the prose, so any single value recorded for it is
already history. **Therefore: never quote a second stanza `O`/`R` pair as a standing fact. Run it, name the
tree it ran on, and diff against a pre-amendment tree.** That is the instruction this file gives for every
other number in it, and the paragraph above had not followed it about itself.

**Two figures inside §7 are now stale, and they stay stale because append-only means exactly that.** The
in-fence comment on §7's first stanza says *"this branch's HEAD: 28 lines"* and §6 says *"28 citations,
17 distinct hashes"*. Both were true of the branch that wrote this ADR. The sweep §6 describes then landed,
so the same stanza at `11109433` on 2026-12-03 prints **2** lines — **stale by 26** — and those two lines
are the census coordinates the 2026-12-02 amendment deliberately left in place, not surviving rot. The
comment still says 28 because editing it in place would silently rewrite the baseline that §6's table was
written against; the current value is recorded here instead, and dated, which is what §7 itself preaches: a
count is a claim about a moment, and the moment belongs to the sentence that made it.

### Unresolvable, not absent: a third block, for the tokens the first two `continue` past

Both stanzas above drop every token `git rev-parse` cannot resolve, and they drop it invisibly — `||
continue` at each of the two `rev-parse` guards — so a reader who runs them sees a clean tree and cannot
distinguish "no citation is broken" from "the instrument never looked at the unresolvable ones". The third
block prints them instead of skipping them. **Its name carries the whole warning: UNRESOLVABLE IS NOT
ABSENT**, and the expected members are named below, because the raw output is ~170 lines and a reader who
meets it unbriefed sees a hundred fresh violations and waves the instrument off as noise — the exact
failure §4 refuses a CI guard for.

**Precondition, stated by PATH only: `../fulcrum` must exist and be a git repo.** Do not bake in a sibling
HEAD. This plan's own draft quoted one and it had already moved twice within a single drafting session, and
a fulcrum commit is precisely the `ENGINE` class this block classifies as correctly-unresolvable-here, so
such a hash cannot serve as an anchor for the thing that detects it. The precondition is load-bearing, not
decorative: measured at `11109433` on 2026-12-03 **against the tree as it stood before this amendment
existed**, the block prints **NUM 73 / ENGINE 36 / CHECK 61** (170 lines). With `FULCRUM` pointed at a
nonexistent path the same block prints **NUM 73 / ENGINE 0 / CHECK 97** — the 36 engine commits fall into
`CHECK`, which is precisely where a false "dead citation" verdict comes from.

```sh
# ── 3. UNRESOLVABLE tokens: reported, never skipped ──────────────────────────
# UNRESOLVABLE is NOT ABSENT. Only two classes are decided mechanically, because
# only these two CAN be: an all-digit token is not a citation (NUM), and a token
# that resolves in the ENGINE repo is a `fulcrum` commit, correctly unresolvable
# HERE (ENGINE). Everything else prints as CHECK with its file:line for a human.
# A path-based allowlist was tried for that third class and is WRONG: the walk
# classifies per FILE while a token is shared across files, so one token came out
# "expected noise" in src-tauri/Cargo.toml and "dead citation" in a docs/decisions
# ADR. Do not re-introduce one.
FULCRUM="${FULCRUM:-../fulcrum}"
{ grep -rEno '\b[0-9a-f]{7,8}\b' src/ src-tauri/ docs/decisions docs/features \
  | while IFS=: read -r f l h; do
      git rev-parse --verify -q "${h}^{commit}" >/dev/null 2>&1 && continue
      case "$h" in *[!0-9]*) ;; *) echo "NUM    $h $f:$l"; continue ;; esac
      if [ -d "$FULCRUM" ] && git -C "$FULCRUM" rev-parse --verify -q "${h}^{commit}" >/dev/null 2>&1; then
        echo "ENGINE $h $f:$l"; continue
      fi
      echo "CHECK  $h $f:$l"
    done
} | sort -k1,1 -k2,2
```

**This file scans itself, so the block's own counts move when this file is edited — and that is the one
thing about these numbers you must not misread.** The counts above were taken against the tree as it stood
*before* this amendment existed, and they are the ones to compare a future run against only if that run
excludes this file. Run over the committed tree, the same block reported **CHECK 77 / ENGINE 36 / NUM 73**
(186 lines) and §7's own second stanza reported **82 O / 259 R** rather than its documented 70 / 252 —
**that pair is one measured instance, dated 2026-12-03, of what the effect looks like. It is an illustration
of the mechanism, not a target, and it will not reproduce from any later state of this file.** Every one of
those moves is this amendment's own
prose: it is made of hash citations, and an amendment about hash citations cannot avoid being one. **So the
invariant this file actually holds is narrower than "block 2 always prints 70 and 252", and the amendment
says so instead of hiding it: the fenced block is byte-unchanged (its `sh` fences are still the only pair in
§7, at the same two lines, and `git show` of this commit deletes zero lines from `docs/decisions/`), block
1's output is byte-unchanged because `src/` and `src-tauri/` were not touched, and block 2's output returns
to exactly 70 O and 252 R the moment you run it against a tree that predates this paragraph.** **Do not
record the size of the delta either — it moves the same way.** Every mention of this branch's own short sha
in prose is one more `R`, and every token named to explain the instrument is one more line in the
instrument's output. The durable statement is the method: extract `git archive <pre-amendment> docs/decisions
docs/features | tar -x -C "$SCRATCH"` to a scratch directory, run the stanza over the extracted files, and
diff — **but keep a real repository behind the resolution: both `git rev-parse` and `git merge-base` in that
stanza need `git -C <a real clone>` (or `--git-dir`).** `git archive` exports file contents with **no**
`.git`, so a stanza run bare inside the scratch directory resolves nothing, every token dies at
`|| continue`, and the run prints **nothing while exiting 0**. Measured 2026-12-03: the stanza verbatim in
an archive-only scratch dir printed **zero lines, exit 0**; the same stanza with both git calls given
`git -C <the source clone>` printed the documented **70 O / 252 R**. A vacuous green of exactly the shape
§5 refuses to accept from `git fetch origin <sha>`. **A future reader whose run reports a
raised `O`/`R` pair has not found new off-`main` citations; they have found this file. Diff against a
pre-amendment tree before believing any delta, and treat an EMPTY run as a broken harness, not as a clean
tree.**

**Keep `{7,8}`; do not "simplify" it to `{7}`.** `git rev-parse --short` emits **8** characters on this
machine (verify with `git rev-parse --short HEAD | wc -c` → 9, the ninth being the newline), and
`\b[0-9a-f]{7}\b` cannot match an 8-hex token at all, because the trailing `\b` fails against the 8th hex
character. **Do not overstate that fact: `{7}` does not match nothing.** Run over this block's own four
directories at `11109433` on 2026-12-03 against the tree as it stood before this amendment, it matches
**278 sites** — and 286 against the tree that contains this paragraph, because these eight characters are
eight more seven-hex tokens (a plan draft recorded 272 at its own earlier HEAD; the figure moves with the
prose, so re-run the method rather than trusting any of the three numbers), and among them are genuine seven-character citations, this ADR's own
`a3f9c10` counter-example in §4's table among them. The true claim is that `{7}` matches the **wrong**
things, and the corollary is the one that matters: **a `{7}`-only sweep is blind to every 8-hex citation**,
which is exactly why all seven revs named as orphanable by a prune in `docs/agents/repo-gotchas.md`
(`25eeaa12`, `f23487a1`, `bfc34f98`, `10829a68`, `6a173d70`, `f1b0cbdd`, `338cb051`) were invisible to it.

**What `CHECK` actually contains — and what this amendment pointedly does not claim.** It is mixed, and it
is mostly not rot.

- **Colour values quoted in prose are indistinguishable from short SHAs by pattern.** `#rrggbb[aa]` is
  eight hex characters, so a palette file and an orphaned commit look identical to this instrument. The
  largest `CHECK` contributors are `fcf8ecbd` and `6e6a8633` with **12 sites each** measured against the
  tree before this amendment, **13 each** once it lands — those two tokens are named in this very bullet,
  which is the self-reference above at work again — and every one of those sites is a colour.
- **`a3f9c10` is this ADR's own §4 deliberate counter-example** (the `"a3f9c10", // seven chars` literal
  in `src-tauri/src/test_support.rs`, quoted in §4's table). It is supposed to be there.
- **This ADR documents no table of ADR 0081's hashes, and nothing here should be read as endorsing them as
  citations.** The sentence this bullet replaces asserted that a `grep -c` for `0081` on this file returned
  **0**, and that assertion was false on the very tree that carried it: naming ADR 0081 in order to say its
  rows are not findings puts the four characters in the file, so the count is whatever this section's own
  prose makes it. **No number is given here for that count, on purpose** — the bullet that corrected the old
  one had to name the file to correct it, and so moved the count by one more, which is the self-reference the
  "This file scans itself" paragraph above is about, caught in a second instrument. A claim about a count
  that the claiming sentence perturbs is unfalsifiable, so the durable claim is about what those rows **ARE**
  — see the next bullet — and not about how many times this file is permitted to mention them.
- **ADR 0081's six "Hash / Verdict" rows (`0081:146-151`: `ae015d29`, `2c9da05b`, `55f28c0e`, `16ab538d`,
  `fc8295c8`, `5471f9c5`) are NOT discovered dead citations.** `0081:142` says in terms that they are
  `sed`-extracted **function-body content hashes, not commits**. None of the six resolves here (re-checked
  at `11109433`), and that is expected: a content hash of a Rust body was never a git object. They are a
  false-positive class this instrument produces, not a finding.
- **The four tokens an earlier pass called "genuinely dead" are OUT-OF-REPO coordinates, not rot**:
  `38341e7`, `98b1609`, `c5c0e27`, `b1573f1`. Each is unresolvable here, unresolvable in `../fulcrum`, and
  server-MISSING for this repository — because each names a commit in *another* repository (the
  `~/.agents/skills` tree, `tauri-action`, the upstream harness). This instrument cannot resolve them **by
  design**, since it only knows two clones. Record them as out-of-repo coordinates. **Four tokens, but
  five sites** in the block's scope: `38341e7` appears at both `docs/decisions/0107-…:38` and
  `docs/features/task-board-known-gaps.md:572`, and a third mention sits in
  `docs/research/drop-seeded-discuss-stage.md`, which the four-directory walk does not cover. A child
  diffing this against a four-line expectation will therefore see a phantom extra line; the expectation is
  five `CHECK` lines for those four tokens.

**The two `default.ts` sites are census coordinates, so they are the worst candidates for a hash-free
anchor.** `src/lib/palettes/default.ts:61` and `:63` cite `25eeaa12` and `f23487a1` as *"read 47 / 31 / 20 /
3 at `25eeaa12`"* — the numbers **are** the claim, and the commit is the only thing that makes them
reproducible. If they are ever re-anchored it has to be **quote-then-strip**, never a PR number, because a
PR number does not pin a tree and the whole point of the site is that a different tree gives different
figures. Their own line numbers moved from `:52` and `:54` to `:61` and `:63` when `be2a128f` landed — a
file's line numbers are not stable enough to anchor anything, which is §2's argument restated by events.

### What would change this verdict

The verdict recorded above is that the `CHECK` set is an unsorted pile of *unresolved* tokens and not a list
of violations. It changes only on evidence, not on a run: a `CHECK` token that is shown to be a first-party
commit of this repository **and** load-bearing in tracked prose (the shape of the seven prune-orphanable
revs, not the shape of a colour) would be a real finding and would want its own dated entry here; a
`CHECK` count that moves because a palette changed colour is not. Re-measure with the block above, name the
HEAD and the date, and state whether `../fulcrum` was present when you ran it — without that last clause
the three counts are not reproducible, and the `ENGINE`-to-`CHECK` collapse documented two sections up is
exactly the misreading this amendment exists to prevent.


## Amendment (2026-12-03) — rank 1 is **conditional on the tree the symbol lives in**, and a pure path-token swap is carved out of the append-only rule

**AMENDED 2026-12-03, appended below everything above.** What stands unchanged and is not touched by a
word: §1's ruling that a shipped `.ts`/`.tsx`/`.rs` comment is durable prose, §2's four ranks and **a
branch-local hash never the citation**, §3's ordering and its corollary, §4's refusal of a CI guard with its
revisit condition, §5's three instrument warnings, §6's 28 sites and the meaning of its **Hash** column, §7's
scope warning, all three rejections in `## Considered options`, and the whole of the 2026-12-02 amendment
including its 35-coordinate exemption and its `## Considered Options (amendment)`. `status` stays `accepted`,
`date` stays `2026-12-01`, `superseded-by:` stays empty. Nothing below reverses a decision; it narrows the
conditions under which one applies.

**Why an amendment and not a new number:** the mechanism being narrowed is §2's, and it is narrowed by the
instrument §2's rank 1 assumed would always be available and no longer is. The alternative was a second ADR
contradicting this one's ranking; `## Considered Options (amendment)` refuses that shape for the reason the
2026-12-02 amendment gave for the same rejection.

### Rank 1 is conditional: *which* tree the file lives in

§2 rank 1, quoted:

> **The file + symbol + test name.** … This cannot be orphaned, because it is not a pointer into the object
> store — it is a pointer into the tree the reader already has.

The second half of that sentence is the load-bearing half and the first amendment did not test it. **It is
true of a pointer into the object store and it is not true of every pointer into a tree.** The engine
extraction moved much of what was `src-tauri/src/agent/` into the `fulcrum-harness` crate, which is consumed
here as a registry version pin — so a doc that cites a moved file by its old desktop path points at **a tree
the reader does not have**, at a path that does not exist in the tree the reader *does* have. Rank 1 survives
that; its premise does not. **Rank 1 is therefore conditional on the file named by the anchor existing in the
tree the anchor claims.** Where it does not, rank 1 is not unavailable — it is being *misused*, and the
sentence has to say which tree it means.

The distinction is why this class is worse than the one this ADR was written about. A dead hash is visibly
dead. A plausible-looking symbol reads as trustworthy, and nothing in the validation bar reads `docs/` — no
test and no CI step can catch it, which is by design per §4.

**The two permitted spellings for an engine-side file.** Both name the crate in a form a reader can follow;
both are measured as resolving against the pinned crate at the rev this amendment was written:

1. **A crate-relative path** — the path as it exists under the crate's own `src/`, e.g. `harness/loop.rs`, or
   `src/provider_types.rs` rooted at the crate. Permitted because the desktop's own `src/` holds **zero**
   `.rs` files, so a bare `src/`-rooted token cannot be a desktop claim; it is the crate's source root.
2. **An explicitly engine-repo-prefixed path** — a token that names the engine repo on its face, e.g.
   `fulcrum:src/harness/loop.rs`. Permitted for the same reason: the prefix is the reader's instruction about
   which tree to look in.

A token spelled as a **desktop** path (`src-tauri/…`, `agent/…`, `crates/…`) whose file is absent here is a
**defect, with no exemption** — that is the shape of the bug, and the canonical instance is the desktop-shaped
`agent/harness/loop.rs`, which resolves nowhere in this checkout. **`origin/main:`-prefixed tokens are not
rescued by their prefix either**: that prefix names a rev of *this* repository, and the one such anchor in the
corpus points at a file deleted when the engine moved, so it is dead today although it was honest when
written. Honesty at authoring time is not reachability at reading time — the whole subject of this file.

### A pure path-token swap is carved out of the append-only rule — and the rule it narrows is **not a clause of this ADR**

**Stated plainly, because the honest thing is to name what is being narrowed and where it lives.** The rule
this carve-out narrows is **not** §2, §3, or any other clause of this file. It is the repo-wide convention
whose canonical sentence is `0093-the-per-session-todo-surface-is-renamed-to-checklist-and-the-tool-keeps-its-name.md`'s
Consequences clause **"`docs/decisions/` is append-only — never edit a merged decision's body"**, and that
convention is restated — in each file's own words, not as a quotation of 0093 — in `0025`'s *Considered
options* clause rejecting an in-place edit, `0036`'s clause on a superseded ADR's empty `superseded-by:`,
`0049`'s clause on amending 0048's id names, `0057`'s clause on the pushed-to-`main` ADR it supersedes,
`0062`'s clause on 0027's untouched body, `0079`'s clause on why there was no host to append to, `0081`'s
*Considered Options* and *Consequences* clauses, `0082`'s clause on 0046, and `0083`'s clause on the same
0046 bullet. Ten files, one convention. **This amendment does not amend any of them and edits none of them.**
It declares an exception to a convention they collectively restate, in the open, here, where the instrument
that makes the exception necessary is described.

**The carve-out, defined narrowly.** A **pure path-token swap** is permitted inside a merged decision's body:
replacing one backticked source-path token that resolves in no tree a reader has with one that resolves in a
tree they can reach, **and nothing else**. It licenses **that substitution alone**. It does **not** license a
changed figure, a changed count, a changed percentage, a changed conclusion, a changed decision, a changed
test name, a changed symbol, a reworded clause, or a deleted sentence. If the correct fix requires any of
those, it is **not** a pure path-token swap and it goes **below the shipped text as an amendment**, which is
the rule this repo already has and which stays exactly as strict as it was. The test a fixer applies is
mechanical: `git diff` on the file must show the change confined to the path tokens, with every figure and
every claim byte-identical.

**The precedent, named honestly, including the part that does not support this.** PR **#241** — landed as
`f64f9628` — carried a commit (`2336502e`, and its companion `2cb914f3` at the branch head) that edited
merged ADR bodies in place: **13 files, +63 insertions / −39 deletions**, of which
`0034-the-file-listing-is-decided-by-the-repo.md` was **8/8** and
`0081-a-lenient-deny-list-entry-needs-a-lenient-compare-one-half-alone-is-a-silent-no-op.md` was **2/2**. The
pure-subset precedent is real: 0034's 8/8 and 0081's 2/2 are equal-line-count edits, the shape a token swap
produces. **But the commit as a whole is not a pure-swap commit and cannot be cited as one.** 39 deleted lines
inside merged ADRs is not a token swap; several files there are +12/−3 and +10/−3, which is prose being
rewritten. So the precedent establishes that in-place edits of merged decisions have happened with human
approval and a documented census; it does **not** establish that the carve-out below has already been granted.
That is precisely why the carve-out is **written down here** rather than inferred from a diff.

**What this amendment's own tokens are.** It adds **no** hash citation used as evidence. `f64f9628` is the
`main`-reachable squash of #241 and is a **compliant rank-4 citation**, not an exempt one. The two short
hashes naming the commits inside that branch, `2336502e` and `2cb914f3`, are **objects under discussion, not
evidence** — they are branch-local and unreachable from `main`, which is exactly why the durable citation for
the act is the PR number and its squash — and they are named in the same sanctioned shape §6's **Hash** column
establishes and the 2026-12-02 amendment reused for its own tokens. Recorded here so §7's census reads the
delta rather than discovering it, counted the way that amendment counted it (token occurrences, §7's
instrument): this file moves from **35 off-`main` + 4 reachable** to **40 off-`main` + 7 reachable**. The
whole delta is the five occurrences of the two branch-local objects and the three occurrences of `f64f9628`,
and nothing else — 2 + 3 + 3, re-measured at this HEAD on both sides of the append.

### Prose **this amendment** writes names the crate and never its version, and cites no crate-internal line number

**The rule for new prose.** An anchor written from now on names the **crate** and points at the pin
(`src-tauri/Cargo.toml`) for the number; it does not hard-code the number, and it does not cite a line inside
the crate. The reason is measured rather than stylistic: PR **#241**'s follow-up commit `2cb914f3` exists for
no other purpose — its entire diff was **one line** in
`docs/reviews/2026-10-04-codebase-improvement.md`, replacing a hard-coded crate version in prose that rotted
the moment `main` bumped the pin, with a pointer to the pin itself. A version in an anchor is a countdown
timer. Crate-internal line numbers are the same defect at a shorter fuse: the crate is a separate repo and its
line numbers move without this tree's history recording it.

**This rule does not license rewriting inherited prose that already names a version honestly.** It governs
what is written from here, not what was true when something else was written. A sentence naming the crate
version it actually read — the coordinate in `0123-user-supplied-tool-code-is-declined-the-registered-tool-surface-is-mcp-and-data.md`
is the best-formed anchor in the corpus, crate named, version dated, path and line range valid **in that dated
version** — is a record, and a record is not a stale field. Fixing it would replace a true statement with a
vague one and destroy the only evidence of what was read. The carve-out above is the instrument that keeps
those two apart: it licenses a **path token** and nothing else, so it cannot reach the version, the line
range, or the claim.

### The dated crate-version coordinate is exempt — a **second narrow exception to §2**, alongside the 35-coordinate one

§2 rank 4 permits only a `main`-reachable hash; the 2026-12-02 amendment exempts **35** sites that are not,
on the ground that they are **re-run addresses** rather than citations. **The same argument applies, unaltered,
to a dated crate-version coordinate.** `~/.cargo/registry/src/…/fulcrum-harness-0.7.0/src/web/tools.rs` is a
re-run address into an **immutable published artefact**: a published crate version is a tree state that
cannot move, so the anchor cannot rot, and rewriting the number to today's pin would convert a true statement
about the tree the author read into a false statement about a tree they did not. **Declared exempt, and
declared here rather than enforced by a filter**, for the reason the 2026-12-02 amendment gives for its own
exemption: a filter makes an exemption invisible, and an invisible exemption is indistinguishable from a blind
spot.

The two exceptions are **separate and disjoint** — one is hash coordinates on two server-present merge
commits in one feature file, the other is crate-version coordinates across **12 files / 19 sites** — and the
enumeration with every site named is `docs/research/engine-side-symbol-anchors-the-classification.md`, §5 of
that file. A reader who merges the two lists will either salvage objects that were decided to stay or delete
addresses that were decided to stay, which is the same failure the 2026-12-02 amendment warned about when it
warned not to conflate its own two 35s.

### The instrument, and what it does **not** claim

`docs/research/engine-side-symbol-anchors-the-classification.md` holds the instrument verbatim, its six
proofs, the classification, the per-file table, the exemption list, and its own limitations stated as
limitations. Two of those limitations bind any use of §2 rank 1 and are repeated here because they are easy to
lose in a summary: **the gate does not judge whether a symbol named beside a live path still exists there**,
so a file at zero gate sites is not a file whose anchors are all correct; and **the classifier is conservative
where a token's basename resolves in both trees**, declining to guess which tree the author meant and
therefore leaving a bounded set of engine-side tokens unflagged — 6 occurrences in the narrow case, 37 in the
wide, both enumerated there. It errs toward "leave it" on purpose. **Do not widen that gate to make a
sweep's number look better**: widening it changes every in-flight task's acceptance criterion after the
fixers have started, which is the one thing a shared instrument must never do.

## Considered Options (amendment)

**The 2026-12-02 amendment's `## Considered Options (amendment)` is not edited** and none of its three
rejections is disturbed; §6's original `## Considered options` is likewise untouched. This section records
what *this* decision rejected, in the same house idiom those two sections established.

- **A new ADR number (rejected).** The mechanism being narrowed is §2's rank 1, and an ADR cannot narrow a
  clause of another ADR in place — it can only contradict it, because numbers here are append-only and
  immutable. That is the identical ground on which the 2026-12-02 amendment rejected a new ADR for its own
  scope change, and it holds harder here, since a rival ADR would leave two documents each stating the rank-1
  rule differently with no order of precedence. Availability was checked and is not the reason: the collision
  probe `ls docs/decisions/ | grep -oE '^[0-9]{4}' | sort | uniq -d` still prints exactly **`0086`** and
  **`0121`** — the same pair the 2026-12-02 amendment recorded — this change adds **no file**, so it adds no
  new duplicate, and the gate is *"no NEW duplicate"*, never *"empty output"*, for the reason §4 quotes
  `AGENTS.md` refusing to accept a gate that can never pass.
- **Treating every crate-side path as a defect (rejected).** Measured, and it would have manufactured
  hundreds of false defects: **1,001** anchors in the corpus resolve in **both** trees, because the extraction
  was partial and the desktop genuinely kept `agent/harness/{mod.rs, store.rs, trust.rs}` and the whole of
  `agent/session/`; and **27** more are crate-relative tokens a reader can open right now. A rule that flags
  those tells the next agent the anchor check is broken noise — §4's refusal, in a new costume — and it
  destroys the best-formed anchor in the corpus as collateral.
- **The module-reachability exemption (rejected, and it must not come back).** "The Rust module still resolves
  here, so the file path is close enough." It fails mechanically — the module's real name is `harness::r#loop`,
  `loop` being a keyword, and its children are declared **privately** with no `pub use`, so the compiler
  cannot reach through the re-export shell to the thing the prose named — and it fails measured: a draft
  granted on basename reachability **kept 91 anchors pointing at files that do not exist** while **flagging 38
  resolvable ones as defects**. It did not resolve the ambiguity; it re-labelled it, in the direction that
  hides the bug. This is the same error `## Considered options` already refused for being "an exception list",
  and the same error §5 exists to prevent: a check that reads as conclusive and is not.
- **A CI guard (rejected).** §4, unchanged, and its grounds transfer verbatim because they were never about
  hashes: the verdict here would be **checkout-dependent** in exactly §4's clone-dependent way — the crate
  index comes from a registry directory that exists only after a fetch, so the same doc would pass on one
  machine and fail on another — and a gate that reddens on anchors nobody can fix from a fresh tree does not
  fix anchors, it trains the next agent to wave the check off. §4's revisit condition governs: build a guard
  only if a second sweep finds new dead anchors **after** this amendment has been in the tree long enough to
  be the rule a writer actually reads. Until then the enforcement mechanism is this file, the classification
  record, and the instrument a person runs.
