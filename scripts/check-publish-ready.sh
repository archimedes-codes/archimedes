#!/usr/bin/env bash
#
# Preflight for the crates.io publish of the seven engine crates — THE LOCAL
# PUBLISH CEREMONY'S OWN PREFLIGHT. It is NOT a CI gate.
#
# ─────────────────────────────────────────────────────────────────────────────
# WHERE THIS RUNS, AND WHY NOT IN CI
# ─────────────────────────────────────────────────────────────────────────────
# The crates are published FROM A DEVELOPER'S MACHINE, as a manual ceremony, on
# purpose — never from GitHub Actions. `CARGO_REGISTRY_TOKEN` is set in that
# interactive shell environment and there is deliberately NO
# `~/.cargo/credentials.toml`: the token lives in the session and never in
# GitHub's secret store. A workflow cannot read a local shell environment, so an
# Actions publish job was never possible here, and the one that was tried on that
# assumption was deleted.
#
# That is also why this file is not wired into `ci.yml`. The dry-run sweep it
# runs answers at most ONE of the seven crates until the first publish lands (see
# the measurement below), so on a pull request it printed one green line and six
# skips-with-a-reason: noise on every PR, guarding nothing a human was about to
# do. The checks that matter run here instead, immediately before the irreversible
# act, which is the only moment where catching a defect is worth anything.
#
# The procedure this script belongs to is written down in
# `docs/agents/publishing-crates.md` — read that first. It covers the two version
# lines, the publish order, and what to do after a PARTIAL failure, which is the
# state this file exists to prevent and the one that must never be improvised.
#
# ⚠ DO NOT CONFUSE THIS WITH `release.yml`. Its `publish` job means the GitHub
# release plus the `latest.json` updater manifest — a completely different thing
# with a completely different irreversibility profile (a draft release can be
# deleted, an uploaded crate version cannot). This script and that workflow never
# touch each other, and `release.yml` is untouched by anything here.
#
# ─────────────────────────────────────────────────────────────────────────────
# WHY A GUARD EXISTS AT ALL: CRATES.IO HAS NO DELETE
# ─────────────────────────────────────────────────────────────────────────────
# A version on crates.io can be YANKED — hidden from fresh resolves — but it
# stays downloadable forever and the version number is burned permanently.
# crates.io supports neither delete nor rename; the proof is in this repo's own
# history: `fulcrum-harness` 0.12.12 is on the registry today under the old name,
# unreachable from here (nothing in the repo carries it), and it will be there in
# a hundred years.
#
# So THIS script is the only thing between a bad decision and an irreversible
# artifact. Nothing else in the toolchain will ever look at these seven again
# before they go up.
#
# ─────────────────────────────────────────────────────────────────────────────
# WHAT IT CHECKS, AND WHY EACH ONE IS HERE
# ─────────────────────────────────────────────────────────────────────────────
# In the order they run — every one of them BEFORE the first upload:
#
#   1. the eight `scripts/*.test.sh` harnesses (the guards are the instrument, so
#      the instrument is proved first),
#   2. the seven engine crates agree on ONE version — delegated to
#      `check-versions.sh`, NOT reimplemented here,
#   3. no uncommitted change to `Cargo.lock`, `Cargo.toml` or `crates/**` — a
#      package is built from the WORKING TREE, so a dirty manifest publishes a
#      crate that is not in git and therefore not reviewable,
#   4. HEAD is not detached and the commit exists on the upstream branch —
#      a published artifact must correspond to something reviewable on GitHub,
#   5. `CARGO_REGISTRY_TOKEN` is SET (never read, never printed, never passed on
#      a command line — it goes to cargo through the environment only),
#   6. every `version` this would publish does NOT already exist on the registry,
#   7. `cargo publish --dry-run` for every crate that CAN be answered, in publish
#      order — plus `cargo package --list` for all seven.
#
# Checks 1 and 7 are the expensive ones, and that is the point: the sweep is
# cheap next to the upload it prevents, and it is the reason a packaging problem
# stops the ceremony before a number is burned.
#
# ⚠ CHECK 7'S CEILING, STATED HERE SO NOBODY RE-DERIVES IT. A dry-run can answer
# only a crate whose siblings are ALREADY on crates.io. Before the first publish
# that is the graph root and nothing else, so the honest output of a first
# ceremony is "1 dry-run, 6 UNANSWERABLE" — and the script prints exactly that,
# never a pass and never a red. See the measurement in `check_dry_runs`.
#
# ─────────────────────────────────────────────────────────────────────────────
# THE REGISTRY CHECK, AND ITS HONEST BOUNDARY
# ─────────────────────────────────────────────────────────────────────────────
# The "does this version already exist" question is answered from cargo's OWN
# sparse index cache (`~/.cargo/registry/index/index.crates.io-*/.cache/…`), the
# same witness `check-lock-yanked.sh` reads and for the same two reasons: it is
# not a network dependency in a gate that must be runnable anywhere, and it is
# not a function of the moment it ran.
#
# ⚠ A CACHE HIT IS THE ONLY ANSWER THIS GUARD ACCEPTS. A name missing from the
# cache does NOT mean "not on crates.io" — the cache only holds crates cargo has
# fetched, and a crate never depended on by anything in this workspace is never
# fetched, so all seven engine names are MISSes on a cold `CARGO_HOME` today.
# Reporting that as "free" would be the permanently-green check this repo refuses
# everywhere else (`check-rquickjs-allocator.sh`'s `-p` form,
# `check-file-size.sh`'s empty walk, `check-lock-yanked.sh`'s own header): a
# guard that cannot see the thing it polices prints green forever. So it is
# printed as UNKNOWN and the operator refreshes it with `cargo update -w <pkg>`
# or a `curl` of the sparse index — the fix is stated in the message, not left
# implied.
#
# That boundary is measured, not assumed, and this repo's own history measures
# it from the other side: `fulcrum-harness` 0.12.12 IS in the local cache (this
# workspace pinned it as a dependency before the engine moved in as members), and
# the cache says the name exists at exactly that version — which is the positive
# control the self-test replays as a fixture.
#
# Usage: check-publish-ready.sh [repo-root] [flags]
#   repo-root   the checkout to certify (default: .) — a fixture tree only works
#               with the flags below, because a real publish needs a real toolchain
#   --skip-harness-tests   skip check 1 (the eight harnesses). For a rehearsal
#               that already ran them; a real ceremony should NOT skip it, since
#               `make check` runs ZERO of `scripts/*.test.sh` and this is the
#               only moment the operator sees them.
#   --skip-dry-run         skip check 7's dry-run half (needs cargo and a network)
#   --skip-registry-check  skip check 6 (offline rehearsal; prints what it skipped)
#   --self-test            plant fixtures and prove THIS guard can still fail
#   --print-order          print ONLY the seven crate names, one per line, in
#               publish order, and exit 0. For a publish loop to read so the
#               order lives in exactly one place — never duplicate it in a
#               script or a doc.
#   --verbose              list every crate in publish order, not just failures
#
# ⚠ THE EXIT CODE IS WHAT DECIDES, AND IT MUST BE READ UNPIPED. Success is 0.
# Any refusal is non-zero (1 = do not publish, 2 = the question could not be
# answered). A `| tail`, `| head` or `| grep` in front of this script reports THE
# PIPELINE'S status, not its own — a refusal has been read as a pass that way, so
# run it bare, or keep its status with `set -o pipefail`.
#
# ⚠⚠ AND A GREEN EXIT DOES NOT BY ITSELF AUTHORISE THE UPLOAD. On a first
# ceremony six of the seven crates are UNANSWERABLE to check 7 (their siblings
# are not on the registry yet), so `check_all` prints NOT READY YET with the
# counts and still exits 0 — there is no defect, only a question nothing can
# answer. Read the VERDICT LINE as well as the status:
#
#     READY: <version> …        every crate was actually dry-run
#     NOT READY YET: <version>  the answerable crates were; the rest are blocked
#                               on the first publish landing, by design
#
# An operator who runs this before the first upload and sees exit 0 has learned
# that checks 1–6 passed. The six skips are the expected shape, not a green
# light on all seven — `docs/agents/publishing-crates.md` says so in the same
# words, because it is the one place a human acts on this output.

set -euo pipefail

usage() {
  cat >&2 <<'USAGE'
usage: check-publish-ready.sh [repo-root]
       [--skip-harness-tests] [--skip-dry-run] [--skip-registry-check]
       [--self-test] [--print-order] [--verbose]

exit: 0 every check ran and passed   1 a check FAILED (do not publish)
      2 a question could not be answered (refused, never passed)

Read the VERDICT LINE too, not just the status: a first ceremony prints
"NOT READY YET" and still exits 0, because six of the seven dry-runs are
unanswerable until the first publish lands. Run it UNPIPED — a pipe reports
the pipeline's status, not this script's.
USAGE
}

die() {
  printf 'error: %s\n' "$1" >&2
  exit "${2:-1}"
}

# ── the publish order, and why it is an order ────────────────────────────────
#
# Every inter-crate dependency carries BOTH `version` and `path` (e.g.
# `archimedes-codes-harness-core = { version = "0.12.12", path = "../…" }`). Cargo
# resolves by path in-tree and by version for a consumer resolving from the
# registry, so a consumer that asks for `archimedes-codes-harness` needs its six
# siblings ALREADY on crates.io at that version. Publishing the umbrella first
# would put a crate on the registry whose dependencies resolve to nothing — a
# broken version nobody can take back.
#
# This list is the ONLY copy. The dry-run sweep reads it, and `--print-order`
# emits it so a publish loop (or an operator's own shell) can consume the order
# without a second transcription: a hand-typed `for c in …` in a runbook is free
# to drift from this array, and drifting means publishing the umbrella first.
# `docs/agents/publishing-crates.md` names the order for reading but tells the
# operator to get the machine-readable copy from `--print-order`.
#
# ⚠ NOT TOPLOGICAL. `mcp` depends on `coding` and `worker` depends on `mcp`, so a
# topological sort is also legal — but a stable, hand-written order that a human
# reads top-to-bottom is worth more than a machine-derived one nobody can audit,
# and it is what the owner specified. If a dependency is ever added that this
# order violates, `cargo publish` fails on the missing-version error and this
# list is wrong; fix the list, do not publish anyway.
PUBLISH_ORDER=(
  archimedes-codes-harness-core
  archimedes-codes-harness-web
  archimedes-codes-harness-codemode
  archimedes-codes-harness-coding
  archimedes-codes-harness-mcp
  archimedes-codes-harness-worker
  archimedes-codes-harness
)

repo_root="."
skip_harness_tests=false
skip_dry_run=false
skip_registry_check=false
# Default: the mode the registry's answer allows. `check_all` re-derives it from
# the registry check when that check ran, so the default only matters for a
# caller that skipped the registry check and asked for a dry-run anyway.
dry_run_mode="sequential"
published_only=false
expect_unresolvable=false
self_test=false
verbose=false
print_order=false
# The self-test's seam for the registry witness. UNSET in every real run, so
# `index_cache_roots` falls through to cargo's own cache; the harness sets it to
# a fixture index so a case can plant a taken version. This is the same shape
# `check-lock-yanked.sh` uses with `--index-dir`, and the same reason: the seam
# re-invokes the shipped logic instead of the harness keeping a second copy of it.
# Deliberately an ENVIRONMENT variable and not a flag: a `--index-dir` flag on
# the shipped CLI would be a door an operator could walk a publish through with a
# fixture index, which is the one thing this check must never have.
#
# `PUBLISH_FIXTURE_INDEX` AND NOT `PUBLISH_REGISTRY_INDEX`: the name says what it
# is. An env var called `CARGO_REGISTRIES_*_INDEX` would be a cargo config knob
# that changes where a REAL publish looks, and this guard runs beside the publish
# in the same shell — so a stray value there would be a publish against the wrong
# registry, which is the one irreversible mistake available here.
fixture_index="${PUBLISH_FIXTURE_INDEX:-}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    -h | --help)
      usage
      exit 0
      ;;
    --print-order)
      # One crate name per line, publish order. Read by a publish loop so there
      # is ONE copy of the order. Prints NOTHING else — a stray line here would
      # become a bogus `cargo publish -p` argument.
      printf '%s\n' "${PUBLISH_ORDER[@]}"
      exit 0
      ;;
    --skip-harness-tests)
      skip_harness_tests=true
      shift
      ;;
    --skip-dry-run)
      skip_dry_run=true
      shift
      ;;
    --expect-unresolvable)
      # "A crate cargo cannot resolve yet is EXPECTED, not a defect."
      #
      # ⚠ NO CALL SITE PASSES THIS ANYMORE, AND IT IS NOT DEAD CODE FOR THAT
      # REASON. It was written for a CI step that has been removed, and the
      # step went because on a pull request it printed one green line and six
      # documented skips. The flag stays because the LOCAL ceremony needs the
      # same honesty at a different moment: an operator re-running the preflight
      # to check ONE crate's fix, or certifying a tree mid-sequence, would
      # otherwise be stopped by six crates that are unanswerable rather than
      # broken.
      #
      # The reason it is a FLAG and not the default is that the default must be
      # the strict one: on the real upload, a crate cargo cannot resolve IS a
      # defect worth stopping for, before the next crate goes up.
      #
      # With it, a crate whose dry-run fails with cargo's registry-resolution
      # error is reported as UNANSWERABLE (skipped, with the reason) instead of
      # failed; any OTHER failure is still fatal. The discrimination is on
      # cargo's own error text, which is the one place this script reads another
      # program's output — and it is bounded to that: the exit code still decides
      # pass/fail, and the text only decides which of two FAILURES to report.
      expect_unresolvable=true
      shift
      ;;
    --published-only)
      # Only dry-run the crates that ARE on crates.io, i.e. skip the ones cargo
      # cannot resolve yet.
      #
      # ⚠ NARROWER THAN IT SOUNDS, AND THE NARROWING IS THE WHOLE STORY. It
      # skips a crate only when check 6 ANSWERED and said that name is free. If
      # the registry check is skipped or cannot answer, no crate is known to be
      # taken, so this skips nothing at all — measured, an earlier reading of it
      # skipped all seven and printed a green run that checked nothing.
      #
      # So on a first ceremony it is the wrong tool: the registry check cannot
      # answer (all seven names are cache misses), which makes it a no-op. Use
      # `--expect-unresolvable` there instead — that one keys on cargo's error,
      # so it works whether or not check 6 could speak.
      published_only=true
      shift
      ;;
    --dry-run-mode)
      # The registry's answer decides which dry-run mode is possible. See
      # `check_dry_runs` for the measurement that makes this a flag and not a
      # constant: `cargo publish --dry-run` resolves a sibling path dependency
      # against the REGISTRY until that sibling is published, so the six siblings
      # cannot be dry-run before the first publish — but once they are, the SAME
      # command resolves them locally and can check all seven.
      if [[ $# -lt 2 || -z "${2:-}" ]]; then
        usage
        die "--dry-run-mode requires a value: packed | sequential"
      fi
      case "$2" in
        packed | sequential) dry_run_mode="$2" ;;
        *)
          usage
          die "--dry-run-mode must be 'packed' or 'sequential' (got: $2)"
          ;;
      esac
      shift 2
      ;;
    --dry-run-mode=*)
      case "${1#--dry-run-mode=}" in
        packed | sequential) dry_run_mode="${1#--dry-run-mode=}" ;;
        *)
          usage
          die "--dry-run-mode must be 'packed' or 'sequential' (got: ${1#--dry-run-mode=})"
          ;;
      esac
      shift
      ;;
    --skip-registry-check)
      skip_registry_check=true
      shift
      ;;
    --self-test)
      self_test=true
      shift
      ;;
    --verbose | -v)
      verbose=true
      shift
      ;;
    -*)
      usage
      die "unknown argument: $1"
      ;;
    *)
      if [[ "$repo_root" != "." ]]; then
        usage
        die "unexpected argument: $1"
      fi
      repo_root="$1"
      shift
      ;;
  esac
done

# ⚠️ THE ROOT IS RESOLVED TO AN ABSOLUTE PATH ONCE, HERE, AND EVERY CHECK BELOW
# READS THE RESOLVED VALUE. A relative `repo-root` that is not `.` is resolved
# TWICE otherwise, and the second resolution is wrong: `check_harness_tests`
# enters `$root` and then hands the SAME relative path to `_run_harness_sweep`,
# which looks for `scripts/` BENEATH it again — so from the parent of a checkout,
# `check-publish-ready.sh archimedes` refuses a perfectly valid tree with "no
# scripts/ directory under archimedes", measured on this repo. A `cd` that has
# already happened is invisible to a path that was written relative to before it.
#
# Resolving here rather than at each use is the point: there is one root, in one
# spelling, and no check can be the one that forgot. `cd -P` in a subshell, so
# the resolution follows no symlinks and leaves this shell where it was; a path
# that does not resolve is refused here, before any check runs, rather than
# failing somewhere inside one with a message about a subdirectory.
if [[ "$repo_root" != "." ]]; then
  resolved_root="$(cd -P -- "$repo_root" 2>/dev/null && pwd -P)" ||
    die "repo-root $repo_root does not resolve to a directory" 2
  repo_root="$resolved_root"
fi

# ⚠ NO DISPATCH HERE, ON PURPOSE. `run_self_test` is defined hundreds of lines
# below (it needs the check functions and the fixture planters), and bash binds a
# function CALL at run time — so a `--self-test` dispatch at the top of the file
# would die with "run_self_test: command not found" and exit 127. Measured, not
# reasoned: that is exactly what the first draft did.
#
# The dispatch therefore lives at the BOTTOM of the file, after every definition.
# A guard that cannot run its own proof is the shape this repo refuses everywhere
# else, and 127 is the quietest way to ship it.

# ── the sparse index cache (the witness for "is this version taken") ─────────
#
# Same witness and same reasons as `check-lock-yanked.sh`: not a network
# dependency in a gate that must run anywhere, and not a function of the moment
# it ran. Globbed rather than named — the directory carries a hash of the index
# URL, which is cargo-internal and changes with the registry config, so a
# hardcoded suffix would be a blind root the day that changes.
#
# ⚠ THE `return 0` IS LOAD-BEARING AND `check-lock-yanked.sh` CARRIES THE SAME
# ONE FOR THE SAME REASON — see that file's `index_cache_roots` for the whole
# measurement. Short form: the loop's last command is `[[ -d "$d" ]] && printf …`,
# so a cold `CARGO_HOME` makes the function return 1, and the caller's
# `index_roots="$(index_cache_roots)"` (a LOCAL assignment inside
# `check_registry_versions_absent`) then… — note the asymmetry worth knowing: a
# `local` declaration's own status is 0, but here the declaration and the
# assignment are SEPARATE statements (`local index_roots` on one line,
# `index_roots="$(…)"` on the next), so the second one is a plain assignment and
# `set -e` does fire on it. Measured with a cold `CARGO_HOME`: the function's
# documented "error: no cargo sparse index cache under …" line never printed and
# the shell exited 1.
#
# This script is NOT run by CI — it is the manual pre-publish ceremony
# (`docs/agents/publishing-crates.md`) — so the bug was latent rather than red,
# but it is the same trap on the same witness, and a pre-publish refusal that
# exits 1 with no message reads as "a version is taken" rather than "I could not
# look". That is the wrong accusation to get at the one moment it is expensive.
index_cache_roots() {
  # The harness's fixture index wins when it is set; nothing else sets it.
  if [[ -n "$fixture_index" && -d "$fixture_index" ]]; then
    printf '%s\n' "$fixture_index"
    return 0
  fi
  local home="${CARGO_HOME:-$HOME/.cargo}"
  local d
  for d in "$home"/registry/index/index.crates.io-*/.cache; do
    [[ -d "$d" ]] && printf '%s\n' "$d"
  done
  return 0
}

# crates.io's sparse layout for one name, by name length. The SAME four branches
# `check-lock-yanked.sh` uses: 1 -> `1/<n>`, 2 -> `2/<n>`, 3 -> `3/<first>/<n>`,
# else `<n[:2]>/<n[2:4]>/<n>`.
index_rel_for() {
  local n="$1"
  local len=${#n}
  case "$len" in
    1) printf '1/%s\n' "$n" ;;
    2) printf '2/%s\n' "$n" ;;
    3) printf '3/%s/%s\n' "${n:0:1}" "$n" ;;
    *) printf '%s/%s/%s\n' "${n:0:2}" "${n:2:2}" "$n" ;;
  esac
}

# 0 when `name` has a record for `version` in an index blob, 1 when it does not.
#
# ⚠ THE PARSE IS A PARSE, NOT A GREP, AND THE `name` COMPARISON IS LOAD-BEARING.
# A blob is cargo's own framing (an ETag line, then NUL-separated JSON records,
# one per version), and `"vers":"0.12.12"` can appear in a record whose `name` is
# somebody else's if a grep only looked for the version. So each record is keyed
# on its own `name` AND its own `vers`, which is also what makes the fixture below
# honest: it plants a near-miss name on purpose.
version_present_in_index() {
  local file="$1" name="$2" want="$3"
  local lower
  lower="$(printf '%s' "$name" | tr '[:upper:]' '[:lower:]')"
  tr '\0' '\n' <"$file" |
    LC_ALL=C awk -v name="$lower" -v want="$want" '
      {
        if (match($0, /"name":"[^"]*"/)) rec_name = substr($0, RSTART + 8, RLENGTH - 9)
        else rec_name = ""
        if (match($0, /"vers":"[^"]*"/)) rec_vers = substr($0, RSTART + 8, RLENGTH - 9)
        else next
        if (rec_name == name && rec_vers == want) found = 1
      }
      END { exit(found ? 0 : 1) }
    '
}

# ── the checks, as functions so the self-test can re-invoke them ─────────────
#
# Deliberately NOT one flat script: the self-test below re-invokes individual
# checks against fixture trees, so a case is one function call and the shipped
# logic is never duplicated in the harness. `check_all` is what the ceremony
# calls.

# Check 1 — the eight guards' own harnesses.
#
# Why they are in a publish preflight at all: `make check` runs ZERO of
# `scripts/*.test.sh`, so a harness nobody runs on demand is a harness the human
# deciding "is this ready to publish?" never saw run. This is the one moment
# where re-running them is worth the seconds — and since nothing else runs them
# in a publish path any more, it is the ONLY moment.
check_harness_tests() {
  local root="$1" skipped="$2"
  if [[ "$skipped" == true ]]; then
    printf 'skip the eight script harnesses (skipped by request)\n'
    return 0
  fi
  # ⚠ THE CWD IS PINNED FOR THE WHOLE SWEEP. Check 7's cargo calls do
  # `cd "$root" && cargo …` in the SAME shell, so the shell is left sitting in
  # `$root` for everything after it. Nothing in the current flow reads that
  # (check 1 runs before check 7), so this is not fixing a live bug — it is
  # removing a trap: the harness paths below are built from `$root` by `find`, so
  # they are only correct relative to wherever the shell happens to be. Anyone
  # who reorders the checks, or calls `_run_harness_sweep` after a cargo sweep,
  # would otherwise get eight harness "failures" that are really eight bad paths.
  # Enter `$root` for the sweep, then leave it, so the sweep is correct on its own
  # terms and not by the accident of running first.
  local sweep_cwd="$PWD"
  cd "$root" || {
    printf 'error: cannot enter %s — is this a checkout?\n' "$root" >&2
    return 2
  }
  local rc=0
  _run_harness_sweep "$root" && rc=0 || rc=$?
  cd "$sweep_cwd" || true
  return "$rc"
}

# The sweep itself, split out so `check_harness_tests` can own the directory
# change and guarantee it is undone on every path, including a refusal.
_run_harness_sweep() {
  local root="$1"
  # A MISSING `scripts/` is a refusal (2) and not an empty set: the glob below is
  # how this check finds the harnesses, and a directory that is not there makes
  # the glob find nothing — which read as "nothing failed" is the permanently-green
  # shape this whole file exists to prevent. (`--skip-harness-tests` above is the
  # only way past this, and it is a deliberate, named skip rather than a silence.)
  if [[ ! -d "$root/scripts" ]]; then
    printf 'error: no scripts/ directory under %s — refusing to pass on a tree whose guards cannot be found\n' "$root" >&2
    return 2
  fi
  local harness=() h
  # ENUMERATED BY GLOB, never by a hardcoded list: a new `*.test.sh` that is not
  # in an array here still runs, which is the difference between a guard and a
  # stale checklist.
  while IFS= read -r h; do
    [[ -n "$h" ]] && harness+=("$h")
  done < <(find "$root/scripts" -maxdepth 1 -name '*.test.sh' | sort)
  if (( ${#harness[@]} == 0 )); then
    printf 'error: no scripts/*.test.sh found under %s — refusing to pass on an empty set\n' "$root" >&2
    return 2
  fi
  local failed=0 path
  for path in "${harness[@]}"; do
    if [[ "$verbose" == true ]]; then
      printf 'harness: %s\n' "$path"
    fi
    # `bash` explicitly: `make check` never reaches these and the executable bit
    # is not a contract worth relying on, so the interpreter is named.
    #
    # ⚠ ONE FAILURE DOES NOT END THE CEREMONY, AND ONE FAILURE IS NOT PROOF OF
    # ANYTHING. These eight are run as one gate, and at least one of them
    # (`check-temp-dir-census.sh`) is DOCUMENTED in its own header as a
    # whole-temp-dir delta whose intended failure mode is "a VISIBLE FALSE
    # POSITIVE (a foreign process writing into the temp dir mid-bracket)". On a
    # busy machine that fires here as often as it fires nowhere: measured on this
    # box, the sweep reported `check-temp-dir-census.test.sh failed` on one
    # consecutive run and passed on the very next, with the same tree and no
    # edits between. A ceremony that aborts on that is a ceremony the operator
    # learns to re-run until it goes green, which is worse than one that names
    # the flake.
    #
    # So: run ALL of them, report EVERY failure with its path, and still refuse
    # (1). Nothing is softened — the run does not pass — but the operator gets
    # the complete list and can tell a real regression from the documented
    # false positive in one read instead of re-running eight suites to find out.
    if ! bash "$path" >/dev/null 2>&1; then
      printf 'error: the harness %s failed\n' "$path" >&2
      printf '       re-run it directly to see why:  bash %s\n' "$path" >&2
      printf '       (a temp-dir-census failure may be the documented false positive —\n' >&2
      printf '        that guard watches the WHOLE temp dir and a foreign writer mid-run\n' >&2
      printf '        is a false positive it is designed to report, not a leak)\n' >&2
      failed=$((failed + 1))
    fi
  done
  if (( failed > 0 )); then
    printf 'error: %d of %d script harnesses failed\n' "$failed" "${#harness[@]}" >&2
    return 1
  fi
  printf 'all %d script harnesses passed\n' "${#harness[@]}"
  return 0
}

# Check 2 — the seven engine crates agree on ONE version.
#
# DELEGATED, never reimplemented: `check-versions.sh` already enumerates members
# from the root manifest (a check that hardcoded the seven names would read eight
# manifests and pass green over an eighth), already knows why the app's version is
# a SEPARATE line it refuses to compare, and already has 173 lines of harness
# proving it can fail. A second implementation here would be free to drift from it.
check_engine_version_agreement() {
  local root="$1"
  # The delegated script is the check. A missing one is a REFUSAL (2), never a
  # pass and never a generic failure: "the instrument is gone" and "the instrument
  # says no" need different fixes, and collapsing them is how a guard starts
  # reporting on the wrong thing.
  if [[ ! -f "$root/scripts/check-versions.sh" ]]; then
    printf 'error: scripts/check-versions.sh is missing — the version agreement is DELEGATED to it and cannot be checked without it\n' >&2
    return 2
  fi
  if ! bash "$root/scripts/check-versions.sh" "$root"; then
    return 1
  fi
  return 0
}

# Check 3 — nothing that goes INTO the package is uncommitted.
#
# `cargo package` builds from the working tree, so a dirty `crates/**` publishes
# bytes that exist in no commit — which is the same thing as check 4's argument
# ("a published artifact must correspond to something reviewable"), arrived at
# from the other end. Scope is the manifests, the engine sources and the lock:
# a dirty `README.md` at the repo root or a scratch file under `.tmp/` is nobody's
# business, and refusing on it would train the operator to add flags.
check_no_dirty_package_inputs() {
  local root="$1"
  local dirty
  dirty="$(git -C "$root" status --porcelain -- Cargo.toml Cargo.lock 'crates/**' 2>/dev/null)" || {
    printf 'error: git status failed in %s — is this a checkout?\n' "$root" >&2
    return 2
  }
  if [[ -n "$dirty" ]]; then
    {
      printf 'error: uncommitted changes to files that are packaged:\n'
      printf '%s\n' "$dirty"
      printf 'a dry-run packages the WORKING TREE, so this would publish bytes that exist in no commit\n'
    } >&2
    return 1
  fi
  return 0
}

# Check 4 — HEAD is attached, and the commit is on the upstream branch.
#
# Two halves, because they fail differently. A detached HEAD has no branch to
# push, so the SHA on crates.io corresponds to nothing on GitHub. An attached HEAD
# that is AHEAD of its upstream has a branch but no server-side commit: the
# ceremony publishes bytes that exist in no pushed ref, so the version now on
# crates.io cannot be traced to anything a reviewer can open — and crates.io has
# no delete, so that gap is permanent.
#
# `git rev-parse` is read via a sentinel because it prints the literal string
# `HEAD` for a detached HEAD and FAILS (exit 128) with no upstream configured;
# both are answers, and neither may be mistaken for the other.
check_head_is_reviewable() {
  local root="$1"
  local branch
  branch="$(git -C "$root" rev-parse --abbrev-ref HEAD 2>/dev/null)" || {
    printf 'error: cannot resolve HEAD in %s — detached, or not a git checkout\n' "$root" >&2
    return 2
  }
  if [[ "$branch" == "HEAD" ]]; then
    printf 'error: HEAD is detached (%s) — a published version must correspond to a branch on GitHub\n' \
      "$(git -C "$root" rev-parse HEAD 2>/dev/null || printf 'unknown')" >&2
    return 1
  fi
  # ⚠ TWO QUESTIONS, ASKED SEPARATELY, AND THE FIRST ONE IS THE ONE THAT WORKS.
  #
  # (i) DOES THE UPSTREAM REF EXIST? That is `%(upstream)`, and it is the answer
  #     that means "this branch has been pushed at some point".
  # (ii) IS THE LOCAL BRANCH LEVEL WITH IT? That is `%(upstream:track)`, and its
  #     EMPTY VALUE IS AMBIGUOUS: it means "in sync", and it ALSO means "the ref
  #     does not exist yet, because a push does not write
  #     `refs/remotes/origin/<branch>` — only a fetch or a push with the right
  #     refspec does". Measured, and it cost three drafts: a fixture built as
  #     init → commit → push → set-upstream has an empty track and a MISSING
  #     remote-tracking ref, so a guard reading the track string alone reported
  #     "no upstream" on a branch that had been pushed, and the positive control
  #     failed while every negative case passed for the wrong reason.
  #
  # So (i) decides "never pushed" and (ii) decides "ahead". Neither is inferred
  # from the other's silence.
  local upstream track
  if ! upstream="$(git -C "$root" for-each-ref --format='%(upstream)' "refs/heads/$branch" 2>/dev/null)"; then
    printf 'error: cannot read the upstream of %s\n' "$branch" >&2
    return 2
  fi
  if ! track="$(git -C "$root" for-each-ref --format='%(upstream:track)' "refs/heads/$branch" 2>/dev/null)"; then
    printf 'error: cannot read the upstream state of %s\n' "$branch" >&2
    return 2
  fi
  if [[ -z "$upstream" ]]; then
    printf 'error: branch %s has no upstream — it has never been pushed, so the commit to be published is not on GitHub\n' "$branch" >&2
    printf '       push it (or set an upstream) and re-run; a published version must be reviewable\n' >&2
    return 1
  fi
  # The remote-tracking ref must be PRESENT, or "level with it" is unanswerable:
  # an empty track against a ref that does not exist is not "in sync".
  if ! git -C "$root" rev-parse --verify --quiet "$upstream" >/dev/null; then
    printf 'error: branch %s names an upstream (%s) that is not in this checkout\n' "$branch" "$upstream" >&2
    printf '       run `git fetch` and re-run — the comparison this check makes needs the ref\n' >&2
    return 2
  fi
  # `%(upstream:track)` is empty when in sync, `[ahead N]` when the local branch
  # has commits the server has not, `[behind N]` when it does not have ours.
  # AHEAD is the refusal. BEHIND is deliberately NOT one: the commit to publish is
  # an ancestor of the server's branch, so it is reviewable, and refusing on it
  # would push the operator to `git pull` (a rebase can rewrite the very SHA being
  # certified) to satisfy a check about something that is already true.
  if [[ "$track" == *ahead* ]]; then
    {
      printf 'error: branch %s is not fully pushed (%s)\n' "$branch" "$track"
      printf 'the commit that would be published exists only on this machine, so the version\n'
      printf 'would not be traceable to anything a reviewer can open once it is up\n'
      printf 'push the branch and re-run\n'
    } >&2
    return 1
  fi
  return 0
}

# Check 5 — the registry token is SET.
#
# The value is never read, never printed, never interpolated into another command
# and never written to a file. cargo reads `CARGO_REGISTRY_TOKEN` from its own
# environment; this function only asks whether it is non-empty, so the token has
# exactly one destination and no log line. A missing token must fail the run
# BEFORE six crates are up, not half-way through the seventh.
check_registry_token_present() {
  if [[ -z "${CARGO_REGISTRY_TOKEN:-}" ]]; then
    {
      printf 'error: CARGO_REGISTRY_TOKEN is not set in this shell\n'
      printf 'this is expected: the token lives in the owner'\''s interactive session on purpose, and\n'
      printf 'there is no ~/.cargo/credentials.toml by design. Export it for this one ceremony:\n'
      printf '  export CARGO_REGISTRY_TOKEN=…   # your own crates.io API token\n'
      printf 'then re-run. Do NOT write it to a file, a git-tracked script, or CI secrets —\n'
      printf 'the whole point of the local ceremony is that it never leaves this session.\n'
      printf '(This check only tests presence. It never reads, prints or logs the value.)\n'
    } >&2
    return 1
  fi
  printf 'CARGO_REGISTRY_TOKEN is set (value never read or printed)\n'
  return 0
}

# Check 6 — none of the seven versions already exists on the registry.
#
# `cargo publish` fails on a duplicate anyway, but a duplicate found after three
# crates are up is a half-published family, and that is the state this whole file
# exists to avoid.
#
# Returns 0 (free), 1 (exists — refuse), 2 (cannot answer — refused, never passed).
check_registry_versions_absent() {
  local root="$1" version="$2"
  local index_roots
  index_roots="$(index_cache_roots)"
  if [[ -z "$index_roots" ]]; then
    printf 'error: no cargo sparse index cache under %s — run `cargo fetch` (or check with --skip-registry-check)\n' \
      "${CARGO_HOME:-$HOME/.cargo}" >&2
    return 2
  fi
  local unknown=0 exists=0 name rel file d rc=0
  for name in "${PUBLISH_ORDER[@]}"; do
    rel="$(index_rel_for "$name")"
    file=""
    for d in $index_roots; do
      if [[ -f "$d/$rel" ]]; then
        file="$d/$rel"
        break
      fi
    done
    if [[ -z "$file" ]]; then
      # ⚠ UNKNOWN, never "free". See the header: a name cargo has never fetched is
      # absent from the cache, and absence from a cache is not absence from the
      # registry. All seven engine names are MISSes on a cold CARGO_HOME today, so
      # treating this as a pass would make the check permanently green.
      printf 'unknown: %s — no sparse index cache entry, so this guard cannot answer\n' "$name" >&2
      unknown=$((unknown + 1))
      continue
    fi
    if version_present_in_index "$file" "$name" "$version"; then
      # On STDOUT as a machine-readable line, because the CALLER needs the answer
      # to pick a dry-run mode: a crate already on the registry is one cargo can
      # resolve locally, which is the difference between "six of seven are
      # unchecked" and "all seven are checked". The human-readable refusal stays
      # on stderr.
      printf 'registry: %s taken\n' "$name"
      exists=$((exists + 1))
    else
      printf 'registry: %s free\n' "$name"
      if [[ "$verbose" == true ]]; then
        printf '  %s is not on the registry at %s (the name exists at other versions)\n' "$name" "$version"
      fi
    fi
  done
  # ⚠ TAKEN WINS OVER UNKNOWN, AND THE ORDER IS DELIBERATE. A set with one taken
  # version and five unanswerable ones is a REFUSAL TO PUBLISH (1), not a
  # "could not check" (2): the taken version is a fact about the registry and it
  # stops the run on its own. Reporting 2 there would send the operator to refresh
  # a cache for a set that is already known to be unpublishable.
  if (( exists > 0 )); then
    return 1
  fi
  if (( unknown > 0 )); then
    {
      printf 'error: %d of %d crates could not be answered from the index cache\n' "$unknown" "${#PUBLISH_ORDER[@]}"
      printf 'refusing to certify a set this guard could not see; refresh the cache and re-run:\n'
      printf '  cargo update -w archimedes-codes-harness-core -w … (or `cargo fetch` after adding the dep)\n'
      printf 'or check the registry by hand:  curl -s https://index.crates.io/<2>/<2>/<name> | tail -1\n'
    } >&2
    return 2
  fi
  printf 'all %d crates are free at version %s (answered from the sparse index cache)\n' \
    "${#PUBLISH_ORDER[@]}" "$version"
  return 0
}

# Check 7 — `cargo publish --dry-run` for every crate, in publish order.
#
# The whole reason this file is a file. A dry-run packages, resolves, and COMPILES
# the crate exactly as a publish would, then aborts before uploading — so a
# missing file, a path dep that does not carry a version, or a compile error under
# the packaged file set surfaces here, at no cost and with no token, BEFORE a
# version number is burned. It is the only check in this script that sees what a
# CONSUMER would resolve, which is also the source of its ceiling below.
#
# `--allow-dirty` is NOT passed. It would make this pass on a tree that cannot be
# published, and check 3 already refuses that tree — so a dry-run that needed the
# flag would be the flag papering over the check.
# ⚠⚠ WHAT `cargo publish --dry-run` ACTUALLY CHECKS, MEASURED ON THIS REPO AT
# 0.12.12 WITH cargo 1.99.0. THIS IS THE MOST IMPORTANT THING IN THE FILE.
#
# `cargo publish -p <crate>` packages the crate and then resolves its dependencies
# FOR A CONSUMER RESOLVING FROM THE REGISTRY. A sibling path dependency is therefore
# looked up ON THE REGISTRY, not in the workspace:
#
#     cargo publish -p archimedes-codes-harness-core --dry-run   -> exit 0
#         (52 files, compiles, "warning: aborting upload due to dry run")
#     cargo publish -p archimedes-codes-harness-web --dry-run    -> exit 101
#         error: failed to prepare local package for uploading
#         Caused by: no matching package named `archimedes-codes-harness-core` found
#           location searched: crates.io index
#
# and the same for codemode, coding, mcp, worker and the umbrella — every one of
# them, with the name of the sibling it could not find. NOT a function of order:
# `cargo package -p <web>` after core is already packaged STILL fails to
# dry-run web, because the lookup is against the index either way.
#
# SO: a dry-run can only check a crate whose siblings are ALREADY on crates.io.
# Before the first publish, that is the ROOT of the dependency graph and nothing
# else — one crate of seven. The other six are not "broken", they are
# UNANSWERABLE, and a guard that reported them red would be a guard nobody can
# make green, which is the always-red failure `check-file-size.sh`'s header warns
# about.
#
# Re-measured after the CI step was removed, same repo, same version, same cargo,
# and the sibling that each one could not find is NOT always core:
#
#     core     -> exit 0     (the only answerable one; 52 files, compiles)
#     web      -> exit 101   no matching package named `…-core` found
#     codemode -> exit 101   no matching package named `…-core` found
#     coding   -> exit 101   no matching package named `…-core` found
#     mcp      -> exit 101   no matching package named `…-coding` found
#     worker   -> exit 101   no matching package named `…-codemode` found
#     umbrella -> exit 101   no matching package named `…-codemode` found
#
# Which is also why the ORDER matters and is not merely conventional: each crate
# fails on its own first unpublished dependency, so the sweep's output tells the
# operator which sibling is still missing — the registry's state read straight
# back out of cargo.
#
# The two modes, and which one is honest:
#
#   `sequential`  (default) — dry-run every crate the registry check ANSWERED as
#                 free, and attempt the rest. Before the first publish that is
#                 one crate dry-run (core) and six attempted, which is why a real
#                 first ceremony wants `--expect-unresolvable` so the six are
#                 reported UNANSWERABLE rather than failed. After a partial
#                 failure, some siblings are up and more crates become answerable.
#   `packed`      — dry-run every crate. Legal only once the siblings ARE on the
#                 registry and cargo resolves them locally. This is the mode that
#                 lets a half-published family be finished safely, and it is
#                 re-derived automatically from the registry check's answer rather
#                 than asked for.
#
# ⚠ WHAT NEITHER MODE COVERS, SAID PLAINLY: the six siblings' packaging is never
# proved before the first publish. The substitute is `cargo package --list` per
# crate, which proves the FILE SET without a registry lookup. It runs 7/7, exits 0
# for all seven today, and needs no token — but MEASURE ITS LIMIT TOO, because the
# comment that used to claim it catches the `include`/`exclude` class is WRONG:
# adding `exclude = ["src/**/*.rs"]` to the umbrella's `[package]` drops every
# source file from the listing and `cargo package --list` STILL EXITS 0 (it lists
# 6 files instead of 8, and cargo only refuses to UPLOAD when a package has no
# `src/lib.rs` — at publish time, not at list time). So the file-set check proves
# the file set is what it is, and catches nothing about whether that set is
# sufficient. Keep it as a description of the tree, not as a gate; the compile
# proof for the other six is the workspace's own `cargo test` and
# `cargo clippy --all-targets`.
#
# Set by `check_dry_runs` and read by `check_all`: how many crates the sweep
# actually dry-ran. A global rather than a return value because the function
# already returns a status, and a second channel is what keeps "how many ran" from
# being inferred from a log line.
dry_run_checked=0

check_dry_runs() {
  local root="$1" skipped="$2" version="$3" mode="$4" taken_list="$5"
  if [[ "$skipped" == true ]]; then
    printf 'skip the dry-run sweep (skipped by request)\n'
    return 0
  fi
  if ! command -v cargo >/dev/null 2>&1; then
    printf 'error: cargo is not on PATH — refusing to certify a set that was not compiled\n' >&2
    return 2
  fi

  local name failed=0 checked=0 skipped_n=0 i=0
  for name in "${PUBLISH_ORDER[@]}"; do
    i=$((i + 1))
    # Is this crate already on the registry? `taken_list` carries one
    # `registry: <name> taken|free` line per crate from check 6; a crate absent
    # from it (the registry check was skipped, or could not answer) is treated as
    # NOT taken, which is the conservative reading: it gets the dry-run it can
    # have rather than being excused from one.
    local state
    state="$(printf '%s\n' "$taken_list" | awk -v n="$name" '$2 == n { print $3 }' | head -n1)"
    # ⚠️ "THIS VERSION IS FREE" DOES NOT IMPLY "THIS CRATE CAN BE DRY-RUN", AND THE
    # FIRST DRAFT OF THIS SKIP TREATED THEM AS THE SAME QUESTION. Check 6 answers
    # "is 0.12.12 already on crates.io under this name?" — a question about the
    # REGISTRY'S OCCUPANCY. Whether `cargo publish --dry-run` succeeds is a
    # question about DEPENDENCY RESOLUTION, and the two come apart in exactly the
    # case this script exists for: on a first ceremony every name is free, so
    # `state == free` held for all SEVEN and the sweep skipped all seven.
    #
    # ⚠️ THE CORRECTION, RECORDED BECAUSE THE REVIEW THAT PROMPTED THIS GOT IT
    # WRONG IN A WAY THAT MATTERS. The review's stated consequence — "the
    # preflight cannot pass, the sweep returns 2" — is NOT what happens, and it was
    # measured rather than argued: on this tree, with the registry check skipped,
    # the OLD code ran the sweep and printed "1 dry-run(s) run, 6 skipped with a
    # reason", exit 0, "NOT READY YET". The vacuity floor never fired. The reason
    # is check 6's own shape: it prints `registry: <name> free` per crate but
    # returns non-zero unless ALL of them are free, and `check_all` abandons the
    # run at rc 1 or 2 before the sweep. So the skip branch is reachable only when
    # every crate is free — which is precisely the state where `core`, the graph
    # root, IS dry-runnable. The branch therefore never saved a ceremony; it only
    # ever withheld a check that would have passed.
    #
    # The dry-run is now ATTEMPTED and cargo answers, which is the only honest
    # source: a crate whose siblings are not on the registry fails with "no
    # matching package named <sibling> found", and `--expect-unresolvable` already
    # reports that as UNANSWERABLE rather than as a defect. Same output as before
    # on the first-ceremony path — verified, "1 run, 6 unanswerable, exit 0" both
    # ways — and one fewer inference standing between the operator and cargo.
    #
    # The skip is kept for the ONE case where it is a fact rather than an
    # inference: an explicit `--published-only`, which is a caller asking for the
    # crates the registry check answered as TAKEN.
    if [[ "$published_only" == true && "$state" == "taken" ]]; then
      printf 'dry-run %d/%d: SKIPPED — %s\n' "$i" "${#PUBLISH_ORDER[@]}" "$name"
      printf '             (--published-only: this call site asked for only the crates the\n'
      printf '              registry check ANSWERED as taken, and this one is not among them.)\n'
      skipped_n=$((skipped_n + 1))
      continue
    fi
    printf 'dry-run %d/%d: %s %s\n' "$i" "${#PUBLISH_ORDER[@]}" "$name" "$version"
    # From the repo root, with `-p`: the root manifest is the workspace, so a
    # `-p` selection is a member of it and a bare `cd crates/<name>` would build
    # outside the workspace's profiles (the root manifest owns
    # `[profile.release]`, and `panic = "unwind"` is an ADR consequence).
    #
    # NO `--allow-dirty`: check 3 already refused a dirty tree, so a dry-run
    # needing the flag would be the flag papering over the check.
    set +e
    local dry_output
    dry_output="$(cd "$root" && cargo publish -p "$name" --dry-run 2>&1)"
    local dry_rc=$?
    set -e
    printf '%s\n' "$dry_output"
    if (( dry_rc == 0 )); then
      checked=$((checked + 1))
    elif [[ "$expect_unresolvable" == true ]] &&
      printf '%s\n' "$dry_output" | grep -q 'no matching package named'; then
      # The registry-resolution failure, and nothing else. A crate whose siblings
      # are not on crates.io cannot be dry-run, and before the first upload that is
      # the state of the world rather than a defect. Printed as UNANSWERABLE with
      # the reason, never as a silent skip and never as a failure.
      printf 'UNANSWERABLE: %s — cargo resolves its sibling dependencies against the\n' "$name"
      printf '              registry, and they are not on crates.io yet. Expected until the\n'
      printf '              first publish lands; not a pass and not a defect either.\n'
      skipped_n=$((skipped_n + 1))
    else
      printf 'error: the dry-run for %s failed — a real publish of it would fail too\n' "$name" >&2
      failed=$((failed + 1))
    fi
  done

  # `cargo package --list` for EVERY crate, in both modes. It is the one check
  # that needs no registry and no compile: it proves the file set cargo would
  # ship, which is where the hard metadata errors live (a `readme` field pointing
  # at a file that is not in the package, an `include` that excludes something the
  # build needs). Cheap, and it is the only coverage the six siblings get before
  # the first publish.
  printf 'file-set check: cargo package --list for all %d crates\n' "${#PUBLISH_ORDER[@]}"
  local listed
  for name in "${PUBLISH_ORDER[@]}"; do
    # `set +e` around the call, then the status read explicitly: under the
    # script's own `set -e` a failing `cargo package --list` would abort the sweep
    # at the FIRST crate, and the operator would learn about one bad file set
    # instead of all seven. Measured — the first draft reported "6 check(s) failed"
    # from a loop that had only ever run one crate.
    set +e
    listed="$(cd "$root" && cargo package -p "$name" --list --allow-dirty 2>&1)"
    local list_rc=$?
    set -e
    if (( list_rc != 0 )); then
      printf 'error: cargo package --list failed for %s — the file set is not packagable\n' "$name" >&2
      printf '%s\n' "$listed" >&2
      failed=$((failed + 1))
    elif [[ "$verbose" == true ]]; then
      printf '  %s: %s file(s)\n' "$name" "$(printf '%s\n' "$listed" | grep -c .)"
    fi
  done

  if (( failed > 0 )); then
    printf 'error: %d check(s) failed; NOTHING may be published until they are green\n' "$failed" >&2
    return 1
  fi
  dry_run_checked="$checked"
  # ⚠ THE FLOOR. A sweep that answered NOTHING is a refusal (2), not a pass: the
  # `--expect-unresolvable` downgrade exists so six unanswerable crates do not
  # stop a ceremony, and the failure mode it could cause is a sweep that skipped
  # EVERYTHING and printed green. Measured, in two wrong forms, before this line
  # existed.
  if (( checked == 0 )); then
    printf 'error: the dry-run sweep answered NOTHING for any of the %d crates\n' "${#PUBLISH_ORDER[@]}" >&2
    printf '       refusing to certify a set that was not checked. Before the first publish the\n' >&2
    printf '       expected answer is ONE dry-run (the graph root, core) and six UNANSWERABLE —\n' >&2
    printf '       zero means something is wrong with the checkout, not with the registry.\n' >&2
    return 2
  fi
  printf 'dry-run/file-set sweep complete: %d dry-run(s) run, %d skipped with a reason, %d file set(s) listed\n' \
    "$checked" "$skipped_n" "${#PUBLISH_ORDER[@]}"
  if (( checked < ${#PUBLISH_ORDER[@]} )); then
    # STATED, NOT BURIED, AND COUNTED CORRECTLY: an earlier draft printed
    # "7 of 7 crates were dry-run" off the SKIP counter, which is the one number in
    # this function that must not be confused with the one that matters. A green
    # run here does NOT mean all seven compile as published crates; it means the
    # ones that CAN be answered were, and the rest become answerable only once
    # their siblings are on the registry — which is the state this very ceremony
    # creates, one crate at a time.
    printf 'note: %d of %d crates were DRY-RUN; %d were UNANSWERABLE because cargo cannot\n' \
      "$checked" "${#PUBLISH_ORDER[@]}" "$skipped_n"
    printf 'note: resolve them until their siblings are on crates.io. Each one becomes\n'
    printf 'note: dry-runnable once the sibling it names is published, so re-run this after\n'
    printf 'note: the first upload: the answerable count should rise.\n'
  fi
  return 0
}

# The engine version, read out of the first crate in publish order.
#
# Not the source of truth for AGREEMENT — check 2 owns that, via
# `check-versions.sh`, which enumerates members from the root manifest. This is
# only the number the registry and dry-run checks are asked ABOUT, and it is
# read from a manifest rather than parsed out of `check-versions.sh`'s stdout
# because a guard that branches on another command's output text is the
# grep-of-output shape this repo refuses: it branches on that script's EXIT CODE.
engine_version_from_manifests() {
  local root="$1" name first="$2" manifest v
  for name in "${PUBLISH_ORDER[@]}"; do
    manifest="$root/crates/$name/Cargo.toml"
    if [[ ! -f "$manifest" ]]; then
      printf 'error: no manifest at %s\n' "$manifest" >&2
      return 2
    fi
    v="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' "$manifest" | head -n1)"
    if [[ -z "$v" ]]; then
      printf 'error: %s declares no version\n' "$manifest" >&2
      return 2
    fi
    if [[ -z "$first" ]]; then
      first="$v"
    elif [[ "$v" != "$first" ]]; then
      printf 'error: %s is %s but %s is %s — check-versions.sh should have refused this first\n' \
        "$name" "$v" "$first" "$first" >&2
      return 1
    fi
  done
  printf '%s\n' "$first"
}

# `check_all` — everything, in order. Called by the operator, from the repo root,
# immediately before the first upload — and by the self-test's driver.
#
# ⚠ NO `die` INSIDE THIS FUNCTION, AND THAT IS NOT A STYLE CHOICE. `die` EXITS
# the process, and `check_all` is re-invoked from the self-test's driver, so a
# single refusal would end the driver — and the harness would read the driver's
# exit code as the CASE's result. Measured: with `die` in place, all eight
# negative cases came back exit 0 with EMPTY output, because the driver died on
# the first refusal and `expect_exit`'s `$( … ) || got=$?` saw a subshell that
# produced nothing. Every refusal inside `check_all` is therefore a `printf` to
# stderr plus a `return`, and only the top-level entry point exits.
check_all() {
  local root="$1"

  if [[ ! -f "$root/Cargo.toml" ]]; then
    printf 'error: no root manifest at %s/Cargo.toml\n' "$root" >&2
    return 2
  fi

  printf '── 1/7 the eight script harnesses ─────────────────────────────────\n'
  local rc=0
  check_harness_tests "$root" "$skip_harness_tests" || rc=$?
  if (( rc == 2 )); then
    printf 'error: the script harnesses could not be run at all\n' >&2
    return 2
  elif (( rc != 0 )); then
    printf 'error: the script harnesses are not green\n' >&2
    return 1
  fi

  printf '── 2/7 the seven engine crates agree on one version ───────────────\n'
  rc=0
  check_engine_version_agreement "$root" || rc=$?
  if (( rc == 2 )); then
    printf 'error: the version agreement could not be checked\n' >&2
    return 2
  elif (( rc != 0 )); then
    printf 'error: the engine crates do not agree on a version\n' >&2
    return 1
  fi

  printf '── 3/7 nothing packaged is uncommitted ────────────────────────────\n'
  if ! check_no_dirty_package_inputs "$root"; then
    printf 'error: the package inputs are dirty\n' >&2
    return 1
  fi

  printf '── 4/7 HEAD is attached and pushed ────────────────────────────────\n'
  if ! check_head_is_reviewable "$root"; then
    printf 'error: HEAD is not a reviewable, pushed commit\n' >&2
    return 1
  fi

  printf '── 5/7 the registry token is present ──────────────────────────────\n'
  if ! check_registry_token_present; then
    printf 'error: no registry token\n' >&2
    return 1
  fi

  local version
  if ! version="$(engine_version_from_manifests "$root" "")"; then
    printf 'error: could not read a single engine version from the seven manifests\n' >&2
    return 2
  fi
  printf 'engine version: %s (the app'\''s 0.21.x line is unrelated and is not compared)\n' "$version"

  printf '── 6/7 the version does not already exist on crates.io ────────────\n'
  local taken_list=""
  if [[ "$skip_registry_check" == true ]]; then
    printf 'skip the registry check (skipped by request — an offline rehearsal is not a publish readiness)\n'
  fi
  rc=0
  if [[ "$skip_registry_check" != true ]]; then
    taken_list="$(check_registry_versions_absent "$root" "$version")" || rc=$?
    printf '%s\n' "$taken_list"
    # 1 is "this version is taken — do not publish"; 2 is "the registry could not
    # be asked". They need different fixes, so they are not one verdict.
    if (( rc == 2 )); then
      printf 'error: the registry could not be asked whether this version exists\n' >&2
      return 2
    elif (( rc != 0 )); then
      printf 'error: a version in this set is already on crates.io\n' >&2
      return 1
    fi
  fi

  printf '── 7/7 the dry-run sweep, in publish order ─────────────────────────\n'
  # The mode follows from the registry's answer, and the derivation is the point:
  # a crate already on the registry is one cargo can resolve locally, so a set
  # where SOME siblings are published can have all seven dry-run. A set where none
  # are cannot, and claiming otherwise would be the permanently-red guard.
  local mode="$dry_run_mode"
  if [[ "$skip_registry_check" != true ]] && printf '%s\n' "$taken_list" | grep -q ' taken$'; then
    mode="packed"
    printf 'some siblings are already on crates.io — every crate can be dry-run (mode: packed)\n'
  else
    printf 'no sibling is on crates.io yet — only the crates cargo can resolve are dry-run (mode: sequential)\n'
  fi
  local sweep_rc=0
  check_dry_runs "$root" "$skip_dry_run" "$version" "$mode" "$taken_list" || sweep_rc=$?
  if (( sweep_rc == 2 )); then
    printf 'error: the dry-run sweep could not answer for any crate\n' >&2
    return 2
  elif (( sweep_rc != 0 )); then
    printf 'error: a check in the dry-run sweep failed\n' >&2
    return 1
  fi

  # The word READY is earned only when the sweep actually ran for every crate. A
  # run that skipped six of them is not "ready", it is "the answerable part is
  # green" — and a READY line that overstates is the same class of lie as a guard
  # that cannot fail.
  #
  # ⚠ AND IT STILL EXITS 0, WHICH IS DELIBERATE AND IS THE ONE THING AN OPERATOR
  # MUST UNDERSTAND ABOUT THIS SCRIPT. Six unanswerable crates are not a defect
  # and not a refusal: nothing failed, and exit 1 or 2 here would tell the operator
  # to go fix something that cannot be fixed until the first upload happens. So the
  # STATUS says "nothing stopped you" and the VERDICT LINE says "and not everything
  # was actually checked". Both halves are load-bearing; reading only the status is
  # how a first ceremony would be mistaken for a fully-verified one.
  #
  # ⚠ A SKIPPED SWEEP IS NOT THE SAME VERDICT AS AN UNANSWERABLE ONE, AND THE TWO
  # MUST NOT SHARE A WORD. `--skip-dry-run` (and the self-test's fixture cases,
  # which have no compiler) means check 7 never ran, so saying "the rest are
  # unanswerable" and "the file set of all 7 was checked" would be two false
  # statements about work that was not done. It is reported as NOT CHECKED and
  # still exits 0, because a named skip is not a failure — but it never borrows
  # the unanswerable wording, which describes a real ceiling the operator cannot
  # lift.
  if [[ "$skip_dry_run" == true ]]; then
    printf 'NOT CHECKED: %s — the dry-run sweep was SKIPPED BY REQUEST (--skip-dry-run)\n' "$version"
    printf 'checks 1-6 ran and passed; check 7 did not run at all, so NOTHING here is a\n'
    printf 'statement about whether these seven would package or compile as published crates.\n'
    printf 'this exit code 0 is "no check failed", NOT "the set is verified".\n'
    return 0
  fi
  if (( dry_run_checked < ${#PUBLISH_ORDER[@]} )); then
    printf 'NOT READY YET: %s — %d of %d crates were dry-run, the rest are unanswerable until their siblings are published\n' \
      "$version" "$dry_run_checked" "${#PUBLISH_ORDER[@]}"
    printf 'the file set of all %d was checked; the COMPILE of the rest is the workspace own cargo test and clippy\n' \
      "${#PUBLISH_ORDER[@]}"
    printf 'this exit code 0 means checks 1-6 passed and nothing failed — it does NOT mean all seven were verified.\n'
    printf 'before the FIRST upload this is the expected shape: core dry-runs, the other six cannot.\n'
    return 0
  fi
  printf 'READY: %s %s is publishable, all %d, in order\n' "$version" "${PUBLISH_ORDER[*]}" "${#PUBLISH_ORDER[@]}"
  return 0
}

# ─────────────────────────────────────────────────────────────────────────────
# THE SELF-TEST
# ─────────────────────────────────────────────────────────────────────────────
# The discipline this repo already applies to every guard: a guard that cannot
# fail is worse than no guard, because its green is trusted. So this proves the
# guard can go red — on each of the checks that has a red — and that the two
# questions it cannot answer are REFUSALS rather than passes.
#
# The shipped functions are re-invoked, never re-implemented: a second copy of
# the logic in a harness would prove nothing about the shipped one. The fixture
# index is a real sparse-cache blob (ETag line, NUL-separated JSON records) so
# the parser is exercised on cargo's actual format.
#
# The exit-code convention is inherited from `check-lock-yanked.sh` and is
# deliberate: 0/1/2 distinguish "passed", "failed", and "could not be answered".
# A harness that collapsed 2 into 1 could not tell a refusal to certify from a
# genuine refusal to publish, and those need different fixes.
self_test_root=""
self_test_failures=0

self_test_cleanup() {
  if [[ -n "$self_test_root" && -d "$self_test_root" ]]; then
    rm -rf -- "$self_test_root"
  fi
}

expect_exit() {
  local what="$1" want="$2"
  shift 2
  local got=0 output rc
  # ⚠ THE COMMAND RUNS IN THE BACKGROUND, NOT IN A COMMAND SUBSTITUTION, AND THE
  # MEASUREMENT IS WHAT MADE THIS NON-OBVIOUS. `output="$( "$@" 2>&1 )"` puts the
  # command in a subshell whose stdin is the harness's — and every fixture case
  # plants a GIT REPO, whose `git init`/`push`/`branch --set-upstream-to` read
  # stdin when a ref is ambiguous. A git command consuming the harness's stdin
  # eats the remaining `expect_exit` calls with it: measured, the first draft
  # reported exit 0 with EMPTY output for all eight negative cases, one after
  # another, which is not eight guard failures but one harness failure wearing
  # eight sets of clothes.
  #
  # `< /dev/null` closes that door, and the background form is what makes the
  # redirection apply to the command and not to a subshell that git may or may
  # not read from. `wait` then reports the command's own status.
  #
  # `|| got=$?` and NOT `if ! output=$(…)`: under `if !` the `!` inverts the
  # status, so `$?` inside the branch reads 0 and a correct refusal is reported
  # as a broken test. Copied from check-lock-yanked.sh for the same reason.
  "$@" </dev/null >"$self_test_root/.case-out" 2>&1 &
  wait $! || got=$?
  output="$(cat "$self_test_root/.case-out" 2>/dev/null || true)"
  rm -f "$self_test_root/.case-out"
  if [[ "$got" == "$want" ]]; then
    printf 'ok   %s (exit %s)\n' "$what" "$got"
  else
    printf 'FAIL %s\n' "$what"
    printf '       expected exit %s, got %s\n' "$want" "$got"
    printf '       output: %s\n' "${output:-<empty>}"
    self_test_failures=$((self_test_failures + 1))
  fi
}

# One sparse-index blob for `name`, one JSON record per `<version>:<yanked>`.
plant_index_record() {
  local root="$1" name="$2"
  shift 2
  local rel
  rel="$(index_rel_for "$name")"
  mkdir -p "$root/$(dirname "$rel")"
  # The two leading NULs are cargo's own framing (an empty field before the ETag
  # line); copying them keeps the fixture byte-shape-identical to a real blob.
  printf '\0\0etag: "fixture"\0' >"$root/$rel"
  local pair vers yank
  for pair in "$@"; do
    vers="${pair%%:*}"
    yank="${pair##*:}"
    printf '{"name":"%s","vers":"%s","deps":[],"cksum":"0000000000000000000000000000000000000000000000000000000000000000","features":{},"yanked":%s,"pubtime":"2020-01-01T00:00:00Z"}\0' \
      "$name" "$vers" "$yank" >>"$root/$rel"
  done
}

# A tiny git repo on a branch with an upstream, so check 4's two halves can be
# driven to all three states: attached-and-pushed, attached-and-ahead, detached.
# The fixture is ONE git repo with an upstream, built in a single function, and
# the split into three helpers is what broke it: `plant_git_repo` pushed the
# branch, `plant_workspace_fixture` planted the files, and the commit that was
# supposed to follow landed in a THIRD helper — so between the second and third
# call the tree was dirty and the branch had a commit the server did not. Both
# states are refusals, and the positive control hit the first.
#
# One function, one order, no intermediate state a case can trip over.
plant_git_fixture() {
  local root="$1" version="$2"
  # THE FIXTURE CARRIES THE SEVEN REAL NAMES, NOT TWO PLACEHOLDERS, AND THE
  # MEASUREMENT IS WHY: `engine_version_from_manifests` reads the manifests of
  # every name in `PUBLISH_ORDER`, so a fixture named `engine-a`/`engine-b` died
  # on "no manifest at crates/archimedes-codes-harness-core/Cargo.toml" — a
  # refusal with exit 2 that masqueraded as the case's expected verdict in the
  # cases that wanted 2, and as a wrong-reason failure in the one that wanted 0.
  #
  # The real names also make the index fixtures honest: the sparse-index layout
  # branches and the name matching are exercised on the strings the guard will
  # actually look up.
  local remote
  mkdir -p "$self_test_root/remotes"
  remote="$(mktemp -d "$self_test_root/remotes/$(basename "$root").XXXXXX")"
  rm -rf "$root"
  mkdir -p "$root"
  # An EXPLICIT branch: a repo whose default is not `main` leaves `main` unborn,
  # and `%(upstream)` then reads EMPTY — the same verdict as a branch never pushed.
  git init -q -b main "$root"
  git -C "$root" config user.email "fixture@example.invalid"
  git -C "$root" config user.name "fixture"
  # The workspace, planted BEFORE the first commit so the tree is committed and
  # clean from the moment it exists. The dependency graph mirrors the real one's
  # SHAPE (siblings referenced by version AND path) without being its contents:
  # every engine crate depends on core, the umbrella depends on all six.
  cat >"$root/Cargo.toml" <<'FIXTURE'
[workspace]
resolver = "2"
FIXTURE
  printf 'members = [
' >>"$root/Cargo.toml"
  printf '    "src-tauri",
' >>"$root/Cargo.toml"
  local name
  for name in "${PUBLISH_ORDER[@]}"; do
    printf '    "crates/%s",
' "$name" >>"$root/Cargo.toml"
  done
  printf ']
' >>"$root/Cargo.toml"
  printf '
default-members = [
' >>"$root/Cargo.toml"
  printf '    "src-tauri",
' >>"$root/Cargo.toml"
  for name in "${PUBLISH_ORDER[@]}"; do
    printf '    "crates/%s",
' "$name" >>"$root/Cargo.toml"
  done
  printf ']
' >>"$root/Cargo.toml"
  mkdir -p "$root/scripts" "$root/src-tauri"
  for name in "${PUBLISH_ORDER[@]}"; do
    mkdir -p "$root/crates/$name"
    {
      printf '[package]\n'
      printf 'name = "%s"\n' "$name"
      printf 'version = "%s"\n' "$version"
      printf 'edition = "2021"\n'
      printf 'license = "MIT"\n'
      # Every crate but the umbrella depends on core, by version AND path — the
      # shape the real manifests carry, and the shape `check-versions.sh`'s
      # comment is about (a path dep resolves by PATH, so a version disagreement
      # is invisible to the build).
      if [[ "$name" != "archimedes-codes-harness" && "$name" != "archimedes-codes-harness-core" ]]; then
        printf '\n[dependencies]\n'
        printf 'archimedes-codes-harness-core = { version = "%s", path = "../archimedes-codes-harness-core" }\n' "$version"
      fi
      if [[ "$name" == "archimedes-codes-harness" ]]; then
        printf '\n[dependencies]\n'
        local sib
        for sib in "${PUBLISH_ORDER[@]}"; do
          if [[ "$sib" != "archimedes-codes-harness" ]]; then
            printf '%s = { version = "%s", path = "../%s" }\n' "$sib" "$version" "$sib"
          fi
        done
      fi
    } >"$root/crates/$name/Cargo.toml"
  done
  # The three app version files `check-versions.sh` insists on reading. 9.9.9, so
  # the app's line is visibly a DIFFERENT line from the engine's — the two are
  # deliberately independent and a fixture that agreed would hide a regression
  # that couples them.
  cat >"$root/package.json" <<'FIXTURE'
{ "name": "fixture", "version": "9.9.9" }
FIXTURE
  cat >"$root/src-tauri/Cargo.toml" <<'FIXTURE'
[package]
name = "fixture-app"
version = "9.9.9"
edition = "2021"
FIXTURE
  cat >"$root/src-tauri/tauri.conf.json" <<'FIXTURE'
{ "version": "9.9.9" }
FIXTURE
  # The real `check-versions.sh`, copied rather than symlinked: a fixture pointing
  # back at the live script would pass for reasons the fixture does not control.
  cp "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/check-versions.sh" "$root/scripts/"
  # ONE commit, THEN the remote and the push. Order matters and both halves are
  # load-bearing: committing first means the push has something to send, and
  # pushing before setting the upstream is what makes `%(upstream)` readable.
  git -C "$root" add -A
  git -C "$root" commit -qm "the fixture"
  # `mktemp -d` rather than a fixed name: a bare `rm -rf` on a path a previous run
  # used leaves git's "dubious ownership" state behind and every command in the
  # fixture then fails, which surfaces as a fixture that is quietly not a repo.
  git init -q --bare "$remote/repo.git"
  remote="$remote/repo.git"
  git -C "$root" remote add origin "$remote"
  # ⚠ `main:refs/heads/main` AND NOT `HEAD:refs/heads/main`, AND THE REASON IS
  # THE AMBIGUITY `check_head_is_reviewable` now refuses to paper over: a plain
  # `git push` updates the SERVER's ref but not the LOCAL
  # `refs/remotes/origin/main`, so `%(upstream:track)` reads empty and the fixture
  # looks never-pushed. Pushing the branch BY NAME is what writes the local
  # remote-tracking ref too. The fetch after it makes that ref's existence
  # independent of which refspec form turns out to write it.
  git -C "$root" push -q origin "main:refs/heads/main" </dev/null 2>/dev/null
  # The config is written DIRECTLY rather than through
  # `branch --set-upstream-to`: that command prints "branch 'main' set up to
  # track 'origin/main'." on STDOUT even with `-q`, and a fixture's bookkeeping
  # lines interleaved into the harness's `ok`/`FAIL` list are how a reader loses
  # track of which case a line belongs to.
  git -C "$root" config "branch.main.remote" origin
  git -C "$root" config "branch.main.merge" "refs/heads/main"
  git -C "$root" fetch -q origin </dev/null 2>/dev/null
  # ASSERTED, not assumed. A fixture that silently is not in the state its case
  # needs is how a harness passes while proving nothing, and this is the state
  # every case's positive control depends on: on `main`, tracked, clean, with an
  # upstream whose ref exists.
  local branch track upstream
  branch="$(git -C "$root" rev-parse --abbrev-ref HEAD)"
  upstream="$(git -C "$root" for-each-ref --format='%(upstream)' "refs/heads/$branch")"
  track="$(git -C "$root" for-each-ref --format='%(upstream:track)' "refs/heads/$branch")"
  if [[ "$branch" != "main" || -n "$(git -C "$root" status --porcelain)" || -z "$upstream" || "$track" == *ahead* ]]; then
    printf 'FAIL the git fixture is not on main, clean, and level with an upstream that exists (branch=%s upstream=%s track=%s)\n' \
      "$branch" "$upstream" "$track" >&2
    self_test_failures=$((self_test_failures + 1))
  fi
}

# ── the cases ────────────────────────────────────────────────────────────────
#
# `--skip-harness-tests --skip-dry-run` are the ONLY two flags a case passes: the
# eight harnesses are proved by case (i), which proves the enumeration cannot
# silently be empty (and re-running eight suites inside nine cases would multiply
# the runtime for no new information), and a dry-run needs a compiler and a
# network that a fixture tree does not have. Every OTHER check runs for real
# against the fixture, so a case is a state change and not a stub.
run_self_test() {
  local script
  script="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/$(basename -- "${BASH_SOURCE[0]}")"

  self_test_root="$(mktemp -d)"
  trap self_test_cleanup EXIT

  # The driver, written ONCE and reused by every case. A FILE and not a function:
  # `expect_exit` invokes its case through `env`, which execs a PROGRAM, and a
  # function in this shell is invisible to it — measured, an early draft reported
  # `env: 'driver': No such file or directory` (127) for every case, which is a
  # harness failure wearing nine guard failures' clothes.
  #
  # ⚠ THE HEREDOC DELIMITER IS QUOTED, AND THAT IS NOT COSMETIC. `run_self_test`
  # runs inside the sourced script, so the shell writing this file already carries
  # its `set -euo pipefail`. An UNQUOTED delimiter expands the body, so every
  # `${…}` in it is evaluated HERE — including the ones meant as text for the
  # driver — and under `-u` an unbound one is a hard exit at the `cat` line
  # itself. Measured: "line 793: $1: unbound variable", reported as eight negative
  # cases returning exit 0 with empty output. The one value that must be
  # substituted (`$script`) travels through the environment instead.
  local driver="$self_test_root/driver.sh"
  cat >"$driver" <<'DRIVER'
#!/usr/bin/env bash
# The harness's driver. It sources the SHIPPED script and calls the SAME
# `check_all` the operator calls, so a case exercises the shipped logic and never
# a copy of it.
set +u
set -e
# shellcheck disable=SC1090
#
# ⚠ NO `--help` ON THE SOURCE, AND THAT TOOK FOUR MEASUREMENTS TO GET RIGHT.
# Sourcing runs the shipped file's top level IN THIS SHELL, and the top level ends
# in `check_all "$repo_root"` — so the source either certifies or it does not:
#   * `--help` does NOT prevent that. The usage block exits from inside the USAGE
#     FUNCTION, so a sourced `--help` unwinds the whole shell with exit 0 before
#     `check_all` is ever reached. Measured: a driver carrying `--help` printed
#     NOTHING and exited 0 for every negative case, which read as eight guards
#     that could not fail.
#   * an EMPTY argv is worse: `repo_root` defaults to `.`, so the source would
#     certify THE HARNESS'S OWN CWD — the real checkout, under the harness's
#     environment — before the case's call ran. Measured: "line 587: $1: unbound
#     variable".
# So the case's own arguments go to the source, and the `|| true` swallows their
# status so the driver's LAST command — the explicit `check_all` below — is what
# sets the exit code. One certification per case, and no silent exit-0 path.
source "${PUBLISH_SELF_TEST_SCRIPT}" "$@" || true
# `"$@"` and NOT `"$1" "${@:2}"`: the sourced script brings `set -u` with it, and
# the `$1`-style form expands `$1` even at zero arguments — a hard exit under
# `-u`, measured twice and reported both times as a guard failure when it was a
# driver bug three layers down.
check_all "$@"
DRIVER
  chmod +x "$driver"

  local n
  # A fixture index holding all seven names at versions nobody will publish: the
  # "answered and free" witness. Built from the REAL seven names, so the sparse
  # layout branches and the name matching are exercised on the actual names.
  local free_index="$self_test_root/free-index"
  for n in "${PUBLISH_ORDER[@]}"; do
    plant_index_record "$free_index" "$n" '0.1.0:false' '0.2.0:false'
  done
  # A near-miss name at the version the fixtures publish. A parse keyed on `vers`
  # alone would find this and refuse a set that is in fact free — the
  # wrong-direction bug, and why `version_present_in_index` keys on both fields.
  plant_index_record "$free_index" archimedes-codes-harness-cod '0.12.12:false'
  # Three-, two- and one-character names, for the other layout branches.
  plant_index_record "$free_index" abc '2.0.0:false'
  plant_index_record "$free_index" zz '3.0.0:false'
  # The old name, as the permanent orphan it is. crates.io supports neither
  # rename nor delete, so `fulcrum-harness` 0.12.12 is on the registry forever
  # and nothing in this repo consumes it — planted here so a guard that compared
  # names loosely would refuse a set that is in fact free.
  plant_index_record "$free_index" fulcrum-harness '0.12.12:false'

  # The "taken" witness: all seven at 0.12.12, which is what the fixtures say.
  local taken_index="$self_test_root/taken-index"
  for n in "${PUBLISH_ORDER[@]}"; do
    plant_index_record "$taken_index" "$n" '0.11.0:false' '0.12.12:false'
  done

  # (a) THE POSITIVE CONTROL. Everything green, the registry answered from a
  # fixture index that holds all seven at OTHER versions. This is the case that
  # makes the others meaningful: a guard that is red on a clean tree would pass
  # (b)-(f) for the wrong reason.
  local free="$self_test_root/free"
  plant_git_fixture "$free" 0.12.12
  expect_exit "a clean tree with a free version is certified" 0 \
    env PUBLISH_SELF_TEST_SCRIPT="$script" PUBLISH_FIXTURE_INDEX="$free_index" \
      CARGO_REGISTRY_TOKEN="fixture-not-a-real-token" \
      "$driver" "$free" --skip-harness-tests --skip-dry-run

  # (b) A version already on crates.io -> 1, and BEFORE anything is uploaded.
  local taken="$self_test_root/taken"
  plant_git_fixture "$taken" 0.12.12
  expect_exit "an already-published version is refused" 1 \
    env PUBLISH_SELF_TEST_SCRIPT="$script" PUBLISH_FIXTURE_INDEX="$taken_index" \
      CARGO_REGISTRY_TOKEN="fixture-not-a-real-token" \
      "$driver" "$taken" --skip-harness-tests --skip-dry-run

  # (c) ⚠ THE VACUITY FLOOR, AND THE CASE THAT DECIDES WHETHER THIS GUARD IS
  # REAL. A name cargo has never fetched is absent from the index cache, and
  # absence from a cache is NOT absence from the registry. A cold CARGO_HOME is
  # the normal state on a fresh runner and ALL SEVEN engine names are cold today,
  # so a guard reading a miss as "free" would be permanently green — the exact
  # shape `check-lock-yanked.sh`'s header, `check-rquickjs-allocator.sh`'s `-p`
  # form and `check-file-size.sh`'s empty walk each refuse.
  #
  # An empty CARGO_HOME makes `index_cache_roots` find nothing, and the check must
  # REFUSE (2) rather than certify.
  expect_exit "an unanswerable registry question is a refusal, never a pass" 2 \
    env PUBLISH_SELF_TEST_SCRIPT="$script" PUBLISH_FIXTURE_INDEX= \
      CARGO_HOME="$self_test_root/empty-cargo-home" \
      CARGO_REGISTRY_TOKEN="fixture-not-a-real-token" \
      "$driver" "$taken" --skip-harness-tests --skip-dry-run

  # (d) Uncommitted changes to something that is PACKAGED -> 1. A dry-run builds
  # the working tree, so this is the state where the bytes on crates.io would
  # exist in no commit.
  local dirty="$self_test_root/dirty"
  plant_git_fixture "$dirty" 0.12.12
  printf '\n# a local edit nobody committed\n' >>"$dirty/crates/archimedes-codes-harness-core/Cargo.toml"
  expect_exit "uncommitted packaged files are refused" 1 \
    env PUBLISH_SELF_TEST_SCRIPT="$script" PUBLISH_FIXTURE_INDEX="$free_index" \
      CARGO_REGISTRY_TOKEN="fixture-not-a-real-token" \
      "$driver" "$dirty" --skip-harness-tests --skip-dry-run

  # (e) An ATTACHED branch that is AHEAD of its upstream -> 1. The commit to be
  # published exists only here, so the version that goes up would not be traceable
  # to any ref GitHub has — and crates.io cannot take it back.
  local ahead="$self_test_root/ahead"
  plant_git_fixture "$ahead" 0.12.12
  printf 'y\n' >>"$ahead/file.txt"
  git -C "$ahead" add -A
  git -C "$ahead" commit -qm "unpushed"
  expect_exit "a commit that exists only locally is refused" 1 \
    env PUBLISH_SELF_TEST_SCRIPT="$script" PUBLISH_FIXTURE_INDEX="$free_index" \
      CARGO_REGISTRY_TOKEN="fixture-not-a-real-token" \
      "$driver" "$ahead" --skip-harness-tests --skip-dry-run

  # (f) A DETACHED HEAD -> 1. No branch, nothing to push, no review to open.
  local detached="$self_test_root/detached"
  plant_git_fixture "$detached" 0.12.12
  git -C "$detached" checkout -q --detach HEAD
  expect_exit "a detached HEAD is refused" 1 \
    env PUBLISH_SELF_TEST_SCRIPT="$script" PUBLISH_FIXTURE_INDEX="$free_index" \
      CARGO_REGISTRY_TOKEN="fixture-not-a-real-token" \
      "$driver" "$detached" --skip-harness-tests --skip-dry-run

  # (g) Two engine crates that disagree -> 1, and the refusal comes from
  # `check-versions.sh`, NOT from a copy of its logic in this file. The delegation
  # is what is under test: if this script grew its own version reader, this case
  # would still pass while the two implementations drifted apart.
  local drift="$self_test_root/drift"
  plant_git_fixture "$drift" 0.12.12
  # Written through a temp file rather than `sed -i`: GNU sed takes `-i EXPR
  # FILE`, BSD sed takes `-i SUFFIX` and reads the program from the NEXT
  # argument, so `sed -i 's/…/' FILE` on macOS consumes the expression as the
  # backup suffix and then rejects the filename as its program. Same reason and
  # the same form as `check-lock-yanked.sh`, which hit this first — and this is
  # the `--self-test` path, so the whole harness stops on a Mac rather than one
  # case failing.
  sed 's/^version = "0.12.12"$/version = "0.12.13"/' \
    "$drift/crates/archimedes-codes-harness-web/Cargo.toml" >"$drift/crates/archimedes-codes-harness-web/Cargo.toml.tmp" &&
    mv "$drift/crates/archimedes-codes-harness-web/Cargo.toml.tmp" \
      "$drift/crates/archimedes-codes-harness-web/Cargo.toml"
  git -C "$drift" add -A
  git -C "$drift" commit -qm "drift"
  expect_exit "engine version drift is refused by the delegated check" 1 \
    env PUBLISH_SELF_TEST_SCRIPT="$script" PUBLISH_FIXTURE_INDEX="$free_index" \
      CARGO_REGISTRY_TOKEN="fixture-not-a-real-token" \
      "$driver" "$drift" --skip-harness-tests --skip-dry-run

  # (h) The registry token ABSENT -> 1. Asked for BEFORE the first upload, which
  # is the difference between a refused run and a family half on the registry.
  # `env -u` rather than `VAR=`: an empty string and an unset variable are both
  # falsy here, but only `-u` proves the check reads presence and not a value.
  expect_exit "a missing registry token is refused before any upload" 1 \
    env -u CARGO_REGISTRY_TOKEN PUBLISH_SELF_TEST_SCRIPT="$script" \
      PUBLISH_FIXTURE_INDEX="$free_index" \
      "$driver" "$free" --skip-harness-tests --skip-dry-run

  # (i) A tree with NO `scripts/` directory -> 2. The harness enumeration globs
  # `scripts/*.test.sh`, and an empty glob read as "nothing failed" is the
  # permanently-green shape again. Same refusal class as (c).
  #
  # ⚠️ THE FIXTURE KEEPS `scripts/check-versions.sh` AND REMOVES ONLY THE TEST
  # HARNESSES, AND IT DOES NOT PASS `--skip-harness-tests`. Both halves matter,
  # and the first draft got both wrong: it deleted the whole `scripts/` directory
  # AND passed `--skip-harness-tests`, so check 1 never ran at all and the
  # expected exit 2 came from somewhere else entirely — a case that stayed green
  # with the empty-glob guard deleted, which is coverage that is not coverage.
  # Keeping `check-versions.sh` is what makes the guard the ONLY thing that can
  # answer: check 2 delegates to that file and must still succeed, so the refusal
  # can only come from check 1 finding no `*.test.sh` to run.
  local noharness="$self_test_root/no-harness"
  plant_git_fixture "$noharness" 0.12.12
  rm -f "$noharness"/scripts/*.test.sh
  expect_exit "a tree with no script harnesses is refused, not passed" 2 \
    env PUBLISH_SELF_TEST_SCRIPT="$script" PUBLISH_FIXTURE_INDEX="$free_index" \
      CARGO_REGISTRY_TOKEN="fixture-not-a-real-token" \
      "$driver" "$noharness" --skip-dry-run

  # ⚠ THE VACUITY FLOOR OF THE DRY-RUN SWEEP IS PINNED BY THE CASE ABOVE, NOT BY A
  # CASE HERE, AND THE REASON IS THAT NO FIXTURE CAN REACH IT HONESTLY. The floor
  # is "a sweep that answered NOTHING is a refusal (2)", and reaching it needs a
  # tree where every dry-run fails with cargo's REGISTRY-RESOLUTION error while at
  # least one crate is genuinely fine. A fixture cannot build that: a tree with no
  # cargo project fails every check for a DIFFERENT reason (a manifest with no
  # targets), so the case would pass on the wrong branch and prove nothing — which
  # is worse than no case, because it looks like coverage.
  #
  # What DOES pin it, and is recorded here rather than left implicit:
  #   * case (a) is the positive control and runs the sweep's bookkeeping end to
  #     end (it skips the sweep by flag, so it exercises the surrounding checks);
  #   * the floor itself is exercised on the REAL tree, where the measurement that
  #     produced it lives: `cargo publish --dry-run` for the graph root exits 0 and
  #     the six siblings exit 101 with "no matching package named <sibling> found"
  #     (measured at 0.12.12, cargo 1.99.0). A run that reports "0 dry-run(s) run"
  #     on that tree is the vacuous shape, and the script refuses it.
  #
  # (j) The publish order, printed, is the seven names in the stated order. A
  # publish loop READS this, so a reordered or truncated list would publish the
  # umbrella before its siblings — an unrecoverable state, and the one thing the
  # order exists to prevent.
  local order want_order
  order="$(bash "$script" --print-order)"
  want_order="$(printf '%s\n' \
    archimedes-codes-harness-core \
    archimedes-codes-harness-web \
    archimedes-codes-harness-codemode \
    archimedes-codes-harness-coding \
    archimedes-codes-harness-mcp \
    archimedes-codes-harness-worker \
    archimedes-codes-harness)"
  if [[ "$order" == "$want_order" ]]; then
    printf 'ok   --print-order emits the seven names in publish order\n'
  else
    printf 'FAIL --print-order does not emit the seven names in publish order\n'
    printf '       got:  %s\n' "$(printf '%s' "$order" | tr '\n' ' ')"
    printf '       want: %s\n' "$(printf '%s' "$want_order" | tr '\n' ' ')"
    self_test_failures=$((self_test_failures + 1))
  fi

  # (k) The order ENDS with the umbrella. Separate from (j) because it is the
  # invariant a reordering breaks first, and the one with a reason attached: a
  # consumer resolving `archimedes-codes-harness` needs its six siblings already
  # on the registry at that version.
  if [[ "$(printf '%s\n' "$order" | tail -n1)" == "archimedes-codes-harness" ]]; then
    printf 'ok   the umbrella is published LAST\n'
  else
    printf 'FAIL the umbrella is not last in the publish order\n'
    self_test_failures=$((self_test_failures + 1))
  fi

  # (l) ⚠ THE PARSE'S OWN TEETH, against a planted blob. The parse must answer
  # DIFFERENTLY for the taken name and the near-miss name at the SAME version
  # string. A parser keyed on `vers` alone would say "taken" for both and case (a)
  # would have failed; this pins the discrimination directly instead of relying on
  # (a) to notice it.
  local taken_blob
  taken_blob="$taken_index/$(index_rel_for archimedes-codes-harness-core)"
  if version_present_in_index "$taken_blob" archimedes-codes-harness-core 0.12.12 &&
    ! version_present_in_index "$taken_blob" archimedes-codes-harness-cod 0.12.12; then
    printf 'ok   the index parse keys on name AND version, not on the version alone\n'
  else
    printf 'FAIL the index parse does not discriminate on the name\n'
    self_test_failures=$((self_test_failures + 1))
  fi

  if (( self_test_failures > 0 )); then
    printf '\n%d self-test case(s) FAILED — this guard cannot be trusted to go red\n' \
      "$self_test_failures" >&2
    return 1
  fi
  printf '\nall self-test cases passed\n'
  return 0
}

# The entry point, at the BOTTOM so every function is defined before it is
# called (see the note where the top-level dispatch used to be).
if [[ "$self_test" == true ]]; then
  run_self_test
  exit $?
fi

check_all "$repo_root"