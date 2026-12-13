# CI trigger deduplication: `on.push.branches` is `[main]` on purpose

Read this before adding `feature/*` (or any other glob) back to `on.push` in
`.github/workflows/ci.yml`, before adding a `paths:` filter to either trigger, and
before reaching for a job-level `if:` or a unified concurrency key to stop two runs
becoming one.

The measurements behind the shape live in
`docs/research/ci-duplicate-runs-the-merge-gate-hazard-is-untested-not-present.md`,
written on branch `feature/ci-duplicate-runs-research` and **not merged to `main`**
at the time of writing — so a reader on `main` will not find it in the tree, and this
file is the durable copy of what was decided from it. Every figure below is carried
with the instrument that produced it.

**This file carries no front matter, deliberately.** The `status:` / `last-verified:` /
`verified-by:` triple is the `docs/features/` and `docs/research/` convention; none of
the six files that were here before it carries a `---` fence, and bolting one on would
make this the only one of the seven doing so. A note for whoever adds front matter
later: AGENTS.md's bare-`#` truncation rule (write `(#113)`, never a bare `PR #113`,
because a bare ` #` inside a YAML **value** silently truncates it — the 2026-12-02 sweep
of 37 such keys in `9a83bdbf`) has no mechanism to bite in a file with no front matter,
and that is the only reason it is unenforced here rather than obeyed.

## The decision

`on.push.branches` was narrowed from `[main, feature/*]` to `[main]`, on
**2026-12-13**, by the **repo owner**, on card **(#113)** — the card **(#112)**
filed the duplicate as a decision rather than an edit, because the only shapes that
collapse it touch `on.push.branches` and card **(#112)**'s plan had explicitly
forbidden that.

The one-line reason: **once `feature/*` leaves the `push` filter, `pull_request` is the
only trigger left that can fire for a feature branch, so the duplicate is gone by
construction rather than cancelled after the fact.**

`pull_request:` is left **bare and filterless**, and `main` is left in the `push`
filter untouched. The `main` half is the post-merge net on the branch the ruleset
(`23875921`) protects, and a squash-merge creates a commit on `main` that no
`pull_request` event ever reports on. `[main]` rather than `[]` is not a stylistic
choice: an empty list makes `on.push` match **every** branch, which would make the
duplicate worse, not better.

### What it bought

Of the last **300** `ci.yml` runs (a 10.16-day window, 12-03 → 12-13, measured over
1,122 runs in total):

| Figure | Value |
|---|---|
| Duplicate pairs (`feature/*` push whose head SHA also has a `pull_request` run) | **96 of 300 runs** |
| …as a share of all runs in that window | **32.0 %** |
| …as a share of that window's **101 `feature/*` pushes** | **95.0 %** |
| Runner-minutes on the duplicate legs (1,192 job records, per-job timestamps) | **4,197 min** = **413 min/day** |
| …of which unambiguously redundant (finished *after* an identical verdict existed) | **2,048 min** = **14.6 %** of all the window's CI minutes ≈ **204 min/day** |
| …of which produced a *contradictory* second opinion | **801 min** = **5.7 %** |
| …the remainder, which finished *before* the PR leg (so on a first-verdict-wins reading, the verdict someone read) | ≈**1,348 min** |

**The two denominators are not interchangeable.** "32.0 % of all runs" answers "how
much of CI is duplicate work"; "95.0 % of that window's `feature/*` pushes" answers
"how often does a feature push duplicate", and it is the second one that makes the
change worth making. Quote both or neither, and never blend the 10.16-day run window
with the 37-day merged-PR window below.

Queue time was **not** part of the cost: duplicate legs' `createdAt → startedAt` median
is **0.00 min**. The cost is runner occupancy, Actions-page noise, and contradictory
verdicts.

### What it did NOT buy — stated so nobody re-argues it from the old figure

- **No money.** `gh api repos/archimedes-codes/archimedes --jq '{private,visibility}'` →
  `{"private":false,"visibility":"public"}`, so macOS's 10× multiplier does not apply.
  Every minute above is queue and wall-clock cost, not spend. The hypothetical
  ≈13,647 billed-minutes-if-private figure is hypothetical and is not a saving this
  change claims.
- **No merge-latency win.** Card **(#112)**'s framing was "the merge waits on both."
  Measured over 41 PRs merged in that window (40 with run data, **25 duplicated**):
  **0 of 25** merged while the later of the two legs was still in flight. The two
  legs' conclusions land a **median 3.3 min** apart; human merge lag is a **median
  10.2 min** and a **max of 848 min**. The merges that looked CI-caused were human
  latency, an order of magnitude larger than the inter-leg gap. The old comment in
  `ci.yml` carried "9 merged with a RED run on that SHA and 5 merged before their own
  CI had finished" as measured cost; that figure is a rate over 42 of 99 merged PRs
  whose own caveat called it inference, and the wider measurement attributes it to
  latency.

### Why the two legs were only ever ONE required context

This is the finding that dissolved the merge-gate hazard the card predicted, and it
is the reason no design here has to care which leg wins.

Both runs' check runs land on **the same commit** — the PR's head SHA. Verified
directly on head `4f4733a1` (PR **#286**): both runs report `head_sha`
`4f4733a1b050d8a58271d027708ad0a81009b216`, and the check-runs API returns **eight**
check runs on that commit — four per run — all named identically
(`Lint, test, and build (macos-latest)`, …). Two same-named check runs on one commit
are **one required context**, not two, because GitHub's rule is name-only matching:
*"Required status checks do not take workflow, matrix, or event trigger types into
account."*

**The tie-break between two same-named eligible check runs with different conclusions
is undocumented**, and this repo never exercised it while the ruleset was live: across
96 duplicate pairs the two legs disagreed about the required context in **22 (22.9 %)**,
but **all 22 predate the ruleset going live** (`2026-12-12T07:31:47Z`) and **0 of the 13
post-ruleset pairs disagree**. The one documented same-name rule (check-run vs commit
status) is conjunctive rather than latest-wins, and pinning an expected source app
cannot separate two runs of the *same* Actions app.

So: **do not design anything that depends on which leg wins.** And whoever reintroduces
a second trigger must run the probe first — a `feature/*` branch with a PR open, one leg
engineered red on `macos-latest` and one green, merge attempted. It is recorded as
**known-unmeasured** rather than closed, and it stopped being a prerequisite only because
there is no second leg to disagree with any more.

## The four shapes that do NOT work

Each is listed here so that it does not have to be re-derived by somebody who can see
it and not the measurement.

### 1. A job-level `if:` guard — turns the required check into decorative green

There is **no workflow-level `if:` key**: the docs' context-availability table lists
`if` only at `jobs.<job_id>.if` and `jobs.<job_id>.steps.if`, so a guard has to be
repeated on every job. A job-level `if:` does **not** prevent the run — the trigger
fires, the run is created, and only then is the condition evaluated. And the dangerous
part:

> "A job that is skipped will report its status as **'Success'.** It will not prevent a
> pull request from merging, even if it is a required check."

Applied naively, `if: github.event_name == 'push' && github.ref == 'refs/heads/main'`
on the jobs of a workflow that also has `pull_request:` turns `Lint, test, and build
(macos-latest)` into a **zero-work green** on every feature push. The gate becomes
decorative for exactly the branch pattern it exists to validate. **Zero of the 18
upstream repos sampled use it** to dedupe a `push`/`pull_request` pair; rust-analyzer
documents the same hazard in-file with `if: ${{ !cancelled() }}` and the comment *"a
skipped job is considered a success by GitHub."* It saves job time, never the duplicate
run, and it cannot be a correctness gate without something that fails closed.

### 2. A unified concurrency key — strictly worse than two runs

`ci-${{ github.head_ref || github.ref_name }}` **does** unify the two legs, because
`github.head_ref` is `""` on a `push` and falls through to `ref_name`:

| Event | `head_ref` | `ref_name` | resulting group |
|---|---|---|---|
| `push` to `feature/x` | `""` (falls through) | `feature/x` | `ci-feature/x` |
| `pull_request` #N (`feature/x` → `main`) | `feature/x` | `N/merge` | `ci-feature/x` |

The key unifies; the outcome does not help. Concurrency's documented verbs are
**cancel, queue and pending — nothing suppresses a run**, so both runs are still
created and the check-run count is unchanged. Then one is **cancelled**, and which one
is **not deterministic** (the docs: ordering in a group "is not guaranteed"), and
`cancelled` sits **outside** the success set (`success`, `skipped`, `neutral`) — so a
cancelled required context **blocks the merge**. That converts a duplicate-verdict
problem into a nondeterministic-verdict problem, using the exact mechanism
`ci.yml`'s own comment names as the failure the `concurrency:` block exists to
prevent. Concurrency remains the right tool for its real job — stopping *successive*
pushes to one branch stacking up — and it cannot produce "one verdict per commit."

### 3. A `paths:` filter on either trigger — leaves the required check Pending

A filter-skipped workflow leaves a required check **Pending**, which **blocks merges**
— the opposite failure to the one being fixed. This is the single trap in the whole
change: the trigger narrowing is safe precisely because it removes a *run*, not because
it skips one. `on.pull_request` stays filterless, and no `paths:` / `ignore-paths:` key
exists on either trigger.

### 4. `merge_group:` / a merge queue — the field's convergence point, not a cheap fix here

It gives exactly-once verification of the merged commit, and it is where the 18
sampled repos converged (`zed`, `rust-analyzer`, `vscode`). But it is a **third event
class** that is mandatory only when a merge queue is enabled, and **this repo has no
merge queue**. Added speculatively it does not remove a run, it **adds a third**. It is
listed as un-built and uncosted rather than rejected on the merits.

## The cache writer, and why losing a leg of it is benign here

Upstream research surfaced a real failure mode: a repo that removes its default-branch
`push` run can stop its cache ever refreshing, producing cold builds and *more* compute.
It does not bite here, and the reason is measurable rather than hopeful.

`Swatinem/rust-cache@v2` is used with **no `save-if` key at all**, and the action's
default is `save-if: "true"` (verified in `Swatinem/rust-cache/action.yml:47-50`), so
**both legs wrote**. Measured on PR **#286**'s pair, both legs report `Cache mode: write`
and both restore the same key (`Cache hit for:
v0-rust-lint-test-build-Linux-x64-d9d5f2f9-1b12b383`, `Cache Size: ~1351 MB`), 4 s apart.
The key is per-OS/per-arch/per-toolchain, **not** per-branch, so *any* run refreshes it —
including a `pull_request` run.

Dropping the `feature/*` half therefore removes a **redundant** writer, not the only
one. **Removing the `main` half would be a different question**, and it is the half that
is also the post-merge safety net on the branch the ruleset protects — so it is kept
regardless of the cache argument.

## The branch-naming distribution — what the narrowing costs, and what it does not

Of the last **100 merged PRs** (PR **#164** → **#286**, 2026-11-06 → 2026-12-13;
instrument `gh pr list --state merged --limit 100 --json headRefName,number`, **branch on
exit status** — `gh` writes its error body to stdout, so a `-n "$(...)"` truthiness test
is true for every failure): **70 matched `feature/*` and 30 did not.** The 30 were
`docs/` 6, `feat/` 6, `bugfix/` 6, `fix/` 4, `chore/` 3, `perf/` `test/` `stack/`
`release/` 1 each, plus one hyphen-less branch, `feat-consume-turn-disposition`.

**The narrowing costs those 30 nothing**, because `pull_request:` is filterless and
already carried them. **Re-measure this figure rather than trusting it** — the window
slides on every merge, and an earlier draft of the plan carried 69/31 against a tree
that said 70/30. And note it is a **different window** from the run-data measurements
above (37 days of merged PRs against a 10.16-day run window), so the two denominators
must not be blended.

What the distribution does **not** answer is the research's actual question — *whether
anybody works on non-`feature/*` branches as a matter of workflow* — which is a question
about people, not about names. The residual cost of the narrowing lands on one shape
only: a `feature/*` branch with **no PR open yet**. **5 of that window's 101 `feature/*`
pushes had no matching PR run**; those get no CI until a PR is opened, and nobody has
said whether that shape is common here.

## What is still unmeasured after this change

Named as unmeasured rather than closed, so that a future reader does not mistake silence
for a measurement:

1. **The disagreeing-legs probe** (the research's Gap 1) — what GitHub actually does
   when two same-named check runs on one commit disagree. Unmeasured, and unmeasurable
   now that there is only one leg. **Run it before reintroducing any second trigger.**
2. **The `cancelled` step's identity.** `gh api …/actions/jobs/<id>` returns
   `"steps": []` for a cancelled job, so which step got cancelled could not be read.
   7 of the 22 disagreeing pairs carried a `cancelled` leg and the data cannot separate
   cancellation from ordinary flake variance.
3. **The post-merge `main` run's verdict.** A squash-merge's commit fires a third run
   (`event: push`, `head_branch: main`); its cost, its verdict and whether it ever
   disagreed with the pre-merge legs were never measured. It is the run on the branch
   the ruleset protects, and the one with the least data.

## Observed outcome

> **ALL THREE OBSERVATIONS OBSERVED — this block is the prescription, not the evidence.**
>
> **Status as of 2026-12-13:** observations **1**, **2** and **3** are **all observed**, and the
> record of what was measured is in the three dated subsections under this block. Observation 1
> by the probe this block prescribes; 2 on PR (#289)'s own head rather than on a purpose-built
> probe branch; 3 on the squash-merge commit itself, run `49153840026`. The numbered list below
> is the **prescription** and is kept because it is how each observation was made and what
> would have falsified it; where it and a dated record disagree, the record governs.
>
> No automated gate can prove this change, so the acceptance evidence is a run observed
> in Actions, not a green local suite. Nothing in the repo reads `on:` — no assertion on any
> trigger key exists in `scripts/`, so no local gate can go red on a trigger edit. The
> workflow files that ARE read are `ci.yml` (twice: the name-assertion step's anchored grep
> on the job-name template, and `scripts/check-release-signatures.test.sh`'s exactly-once
> assertion on its own filename) and `release.yml` (read by eight scripts; the two asserted
> call-site pins live in `scripts/compose-updater-manifest.test.sh`). None of them can go
> red on a trigger edit.
>
> Three observations are required, in this order:
>
> 1. **Probe push, no PR open.** Branch off `main` matching the glob that was just
>    removed — `feature/ci-duplicate-run-probe` or similar. The branch name is
>    load-bearing: a scratch branch that does *not* match `feature/*` produced zero
>    `push` runs *before* this change too, so a non-matching probe would "prove" the
>    change while testing nothing. One trivial commit, pushed, then **two guards** before
>    a zero count may be recorded:
>    - prove the pushed SHA carries the new `on:` block —
>      `gh api "repos/archimedes-codes/archimedes/git/refs/heads/<branch>" --jq '.object.sha'`
>      must equal local `git rev-parse HEAD` (**not** `--jq '.sha'` — a git *ref* object has no
>      top-level `.sha`, so that form returns an empty string with exit 0 and the `?ref=` call
>      below then silently falls back to the default branch; see *Guard 1 satisfied* below), and
>      `gh api "repos/archimedes-codes/archimedes/contents/.github/workflows/ci.yml?ref=<sha>" --jq .content | base64 -d | sed -n '/^on:/,/^  pull_request:/p'`
>      must show `branches: [main]`;
>    - then **wait** before recording a zero, and size that wait from the **intra-pair spread**
>      — the gap between the two legs of a duplicate *starting* — because that is the quantity
>      that decides how long a run which was going to appear takes to show up. Measured on this
>      repo the intra-pair spread is **3–15 s, median 4 s**. **The gap between successive
>      *separate* CI runs is a different and much larger quantity — 19–50 minutes on this repo**
>      (`2026-12-12T15:42:58Z` → `16:02:10Z` → `16:22:00Z`) — and the two must not be confused.
>      This bullet used to read "at least two median run-start intervals (≈2 min on this repo)",
>      which was false twice over: two median run-start intervals of a 4 s spread is **8 s**, not
>      2 min, and two of the 19–50 min inter-run intervals is **~40–100 min**. A zero count on its
>      own is not falsifiable — what makes it falsifiable is the **measured counterfactual**: a
>      pre-change `feature/*` push with no PR open is *known* to have fired a `push` run, on three
>      SHAs with all of their check runs `completed`, so a zero now can only mean the trigger
>      stopped. See the run ids in *2026-12-13 — observation 1 observed* below. **This bullet's
>      reason used to be the opposite claim** — that a no-PR `feature/*` push was already silent
>      before the change, carried in from card **(#113)**'s plan text verbatim and refuted: it
>      conflated a branch that does not match `feature/*`, which really was silent pre-change,
>      with one that does.
>
>    Expected: **0 `ci.yml` runs.** Observed runs: **0**, on probe branch
>    `feature/ci-duplicate-run-probe` — measured 2026-12-13; see the dated subsection
>    *observation 1 observed* below.
>
> 2. **PR push, PR open.** Open a PR from that branch, push one more trivial commit, and
>    confirm exactly **ONE** `ci.yml` run for that head SHA with `event: pull_request`:
>    `gh api "repos/archimedes-codes/archimedes/actions/runs?per_page=20" --jq '.workflow_runs[] | [.id,.event,.head_sha] | @tsv'`
>    (**branch on exit status**). Expected: **1 run**, previously 2. Observed run ids:
>    *pending*.
>
> 3. **Post-merge `main` run.** After the PR is squash-merged, the merge commit on `main`
>    still produces exactly **one `push`** run. ⚠ This step **merges**, `main` is
>    protected by ruleset `23875921`, and nothing authorises an agent to merge — so it
>    needs a human with merge rights. Expected: **1 `push` run** on the merge commit.
>    Observed run id: **`49153840026`**, `event: push`, `head_branch: main`, on squash-merge
>    commit `f0e1feca` (PR (#289), merged 2026-12-13T19:32:19Z). **Exactly one run.**
>
> When all three are observed, replace this block with the run ids and the counts, and
> date it. **A plan that names a criterion as "observed, not asserted" and then asserts it
> is the exact failure this card exists to correct** — so if an observation cannot be
> made, the placeholder stays and the report says `DEVIATION:`.

### 2026-12-13 — observation 2 observed: one run on PR (#289)'s head, and the same-day pre-change contrast

**Observation 2 of the three, and not the way the block above prescribes it.**
The block stood as written when this subsection was recorded, with observations **1** and **3**
both then **pending**. *(Both have since been discharged the same day — observation **1** in the
subsection below, observation **3** in the one after it — so this subsection's measurement now
stands complete. It is kept verbatim, including the "PARTIAL" framing it was written under, so the
order in which the evidence arrived stays legible.)* The prescribed shape — a probe branch with a PR
open, one more trivial commit pushed — arrived by accident instead: PR **#289** is itself
opened from a `feature/*` branch, which is exactly the shape the change targets, so its
head became the first post-change head measured. These observations were made on
**2026-12-13**, and the runs themselves are timestamped in UTC on that same day.

**Post-change.** Head `f17911b947420b58ac26a8efdfd019b3b982d186`, branch
`feature/ci-push-filter`, PR **#289** (`state: OPEN`, `mergedAt: null`, `baseRefName:
main`), counted with `gh api
"repos/archimedes-codes/archimedes/actions/runs?per_page=100" --jq '[.workflow_runs[] |
select(.head_sha=="f17911b947420b58ac26a8efdfd019b3b982d186")] | length'`. **Exactly one
`ci.yml` run: `49144298962`, `event: pull_request`, `path: .github/workflows/ci.yml`,
`status: in_progress`.** Expected **1**; the pre-change shape measured below produced
**2**. The count is the number of runs *created* for that SHA, and the run had not
finished when it was taken — a `pull_request` run is created at PR-open time, so what can
still move is its conclusion, not the count.

**The guard this file demands is satisfied.** `gh api
"repos/archimedes-codes/archimedes/contents/.github/workflows/ci.yml?ref=f17911b947420b58ac26a8efdfd019b3b982d186"
--jq .content | base64 -d | sed -n '/^on:/,/^concurrency:/p' | grep -vE '^ *#'` prints
`on:` / `push:` / `branches: [main]` / `pull_request:` — so the SHA carrying this
observation is provably the SHA carrying the fix. The same instrument on the base
`cf99998b` prints `branches: [main, feature/*]`, so the edit is in the branch and not in
`main`. `git ls-remote origin refs/heads/feature/ci-push-filter` returns the same SHA, and
`pull_requests[]` on run `49144298962` names **#289**, so the one run is this PR's.

**The same-day pre-change contrast — what makes the count falsifiable.** A bare "one run"
is not evidence on its own, because before this change a `feature/*` push **fired** a run — the
counterfactual is a run, not a silence, and the no-PR form of it is measured in the observation-1
subsection below, which is also why observation 1 needs its two guards. So the pre-change shape
was measured the same day, same repo: `gh api
"repos/archimedes-codes/archimedes/actions/runs?per_page=15" --jq '.workflow_runs[] |
[.id,.event,.head_branch,.head_sha[0:8],.status] | @tsv'` (**branch on exit status** —
`gh` writes its error body to stdout), then the same full-SHA filter widened over a
60-run page (2026-12-12T07:20:37Z → 2026-12-13T18:03:02Z):

| Head SHA | Branch | Runs on that SHA (pre-change) |
|---|---|---|
| `0bf6af2a` | `feature/ask-card-redesign` | `49138596948` push + `49138603188` pull_request |
| `106299c5` | `feature/usage-bar-hover-target` | `49138534551` push + `49138538783` pull_request |
| `36f64070` | `feature/usage-bar-hover-target` | `49136757168` push + `49136784531` pull_request |
| `4f434f8a` | `feature/ask-card-redesign` | `49135596015` push + `49135602886` pull_request |
| `4f4733a1` | `feature/external-harnesses` | `49112180217` push + `49112187268` pull_request |

Five SHAs, **10 of 10 runs completed**, the pair on each SHA a median **4 s** apart
(3–15 s), and all **40** of their jobs — four per run, on both legs — **completed**, so
every leg ran to a verdict rather than one being queued while the other carried the
answer. The 60-run page
widens it to **13** further `feature/*` head SHAs carrying both legs (18 in
all, the five above included), against three `feature/*` SHAs carrying a single `push` run
and no `pull_request` run at all — `ec20c546`, `b78cdaf8`, `fd368f63`, each with all of its
check runs `completed`, so each got a full verdict with no PR leg — which is the no-PR
shape, observation **1**'s subject, and is not counted here as a duplicate.

**And the `main` leg is untouched — the half of the acceptance criterion that does not
need a merge to observe.** `cf99998b`, `8f67a5d8` and `aeb2ad04` each produced an
`event: push` run (`49141212803`, `49141189949`, `49113852325`), one run each,
`head_branch: main`. **What that does and does not prove:** all three are commits that
landed on `main` *before* this branch, so they show a `main` push still fires — they say
nothing about this change's own `main` leg, which is not exercised until something merges.
The post-merge run of *this* merge is observation **3**, and is recorded in the subsection below.

**Still pending, plainly.** Observation **1** — a `feature/*` probe push with **no PR
open**, expecting **0** runs under the two guards the block above describes — **has been
discharged since this subsection was written**, on the prescribed probe rather than on a
stand-in, and the record of it is the subsection below; nothing above substituted for it,
because this branch has a PR open by construction. Observation **3** — the post-merge `main`
run after this PR is squash-merged, expecting exactly one `push` run — **still needs a human
with merge rights on ruleset `23875921`**; nothing authorises an agent to merge `main`. Until
it lands the placeholder above stays, and this subsection remains a **partial** record rather
than the completed observation the card asks for.

### 2026-12-13 — observation 1 observed: a probe push with no PR open produced **0** `ci.yml` runs

**Observation 1 of the three, performed in the shape the block above prescribes** — a
`feature/*` probe push with **no PR ever opened** on it — and the count came back **0** where
the pre-change shape produced a `push` run on every one of three comparable SHAs. Measured
**2026-12-13**; the push landed **2026-12-13T18:19:45Z**. Observation **3** is recorded below.

**The probe.** Branch `feature/ci-duplicate-run-probe`, created off `origin/main` `cf99998b`
— the base of this PR — and carrying one trivial commit whose only content is
`.github/workflows/ci.yml`. **Its SHA is `b0b6db3b74089e47280ac898b99abedf4981916b`**, quoted
here only as the object the guards and the run query were aimed at; it is deliberately **not**
a citation anchor, for the reason Guard 2's paragraph gives.
The branch name is the load-bearing part: it matches the `feature/*` glob the change removed
from `on.push.branches`, and a scratch branch that does *not* match the glob would have
been silent before the change too, so it would have "proved" nothing.

**Method note, disclosed because it limits what the branch can carry.** That commit's
`ci.yml` was **checked out verbatim from `f2145d1f`** (this PR's head), **not** checked out
from the PR branch: `git diff` between the two touches only `ci.yml`, and the `on:` block is
byte-identical. So the probe branch is **not** the PR branch, and the guard that verifies the
remote object is what carries the observation — not the branch's provenance.

**No PR was ever opened on it**, which is the whole point of the shape.
`gh api "repos/archimedes-codes/archimedes/pulls?state=open&per_page=100"` filtered on
`head.ref` → **0** matches, and the commit-scoped lookup
`gh api "repos/archimedes-codes/archimedes/commits/<sha>/pulls"` → **`0`**. Both instruments
branch on exit status.

**The count: 0 `ci.yml` runs, polled 10 times at 25 s intervals over 250 s after the push**,
plus a final count at the end of the wait, with
`gh api "repos/archimedes-codes/archimedes/actions/runs?head_sha=<sha>&per_page=50"`.
**That instrument was branched on exit status**, so a `0` here is a real zero and not a
suppressed API error — `gh` writes its error body to stdout, which is the failure mode the
pre-change contrast above had to branch on too. Expected **0**; observed **0**.

**Guard 1 satisfied — and the plan's instrument for it was itself wrong, so the correction is
part of the record.** The block above *originally* said
`gh api …/git/refs/heads/<branch> --jq '.sha'` must equal local `git rev-parse HEAD`; that is the
plan's text as it stood when the probe ran, and it has since been **repaired in place** — the
bullet now prescribes `.object.sha`. **As written that returns EMPTY**: a git *ref* object carries
its SHA at **`.object.sha`**, not at `.sha`. The empty capture is worse than an error, because
the follow-up `?ref=` call then silently falls back to the default branch and returns
`branches: [main, feature/*]` — output that looks exactly like a failed guard. The correct
instrument is `--jq '.object.sha'`. With it: the remote `object.sha` equals local
`git rev-parse HEAD` equals `b0b6db3b…`, and `ci.yml` at that SHA shows `branches: [main]`.

**Guard 2 satisfied, and the counterfactual is what makes it falsifiable.** A zero count on its
own is not evidence, because a `feature/*` push with no PR open **did** fire a `push` run
before this change. Measured on three pre-change SHAs, each with all of its check runs
`completed`:

| Pre-change SHA | Branch | Run | Event |
|---|---|---|---|
| `ec20c546` | `feature/external-harnesses` | `49104713379` | `push` |
| `b78cdaf8` | `feature/name-assertion-teeth-proof` | `48950505792` | `push` |
| `fd368f63` | `feature/name-assertion-teeth-proof` | `48949653494` | `push` |

So **"0 runs now" is not the same observation as "0 runs before"**, and those three run ids are
the durable evidence for the change having done something. **Cite the run ids, not the probe's
own hash.** `b0b6db3b…` is deliberately not cited as an anchor anywhere in this file: it is a
branch-local, PR-less hash, and ADR 0125 §2 forbids a branch-local hash as the citation. **The
probe branch is deleted once this record is written, so the run ids above and this prose are all
that survive of it.**

### 2026-12-13 — observation 3 observed: the post-merge `main` run fired exactly once

**PR (#289) was squash-merged** at `2026-12-13T19:32:19Z` — merge commit `f0e1feca`, on
`origin/main`. **Exactly one `ci.yml` run fired for it: `49153840026`, `event: push`,
`head_branch: main`.** Instrument, branch on exit status:

```
gh api "repos/archimedes-codes/archimedes/actions/runs?head_sha=f0e1feca32556061f772cd27b74ad050bb01c26e&per_page=50"
```

One row, `event: push`. That is the whole of what observation 3 asks: the `main` half of
`on.push.branches` was not narrowed by this change, and a commit landing on `main` still gets a
run of its own. **This is the leg the duplicate had no counterpart on** — a squash-merge commit
exists only as a `push`, never as a `pull_request`, so nothing in this change could have
suppressed it and nothing did.

**The three observations together are the acceptance criterion, and they close it.** One
`feature/*` push with no PR open → **0** runs (was 1). One `feature/*` push with a PR open →
**1** run (was 2). One `main` push → **1** run (unchanged). The duplicate is gone by
construction rather than cancelled after the fact, which is what the plan's `done-when` asked
for: *"A push to a `feature/*` branch with an open PR produces exactly ONE `ci.yml` run
(observed in Actions, not asserted)."*

**What the merge did NOT settle, stated so it is not read as settled.** The run's *conclusion*
was still `in_progress` when this was recorded; the observation is the **count and the event**,
which the run API reports at creation, so a still-running run does not weaken it. And the
`cancelled`-step identity gap the plan names as unmeasured stays unmeasured — the jobs API
returns `"steps": []` for a cancelled job.
