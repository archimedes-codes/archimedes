#!/usr/bin/env bash
# Tests for scripts/check-lib-size.sh.
#
# WHAT THIS GUARD IS FOR, IN ONE SENTENCE: `lib.rs` has ONE LINE OF HEADROOM
# under the only number that binds it, nothing local will tell you when it is
# spent, and this harness is the proof the guard that does tell you has teeth.
#
# The two gates that police `src-tauri/src/lib.rs` are NOT the same gate, and
# confusing them is the failure this file exists to make impossible:
#
#   - `HARD_GATE=800` (`check-file-size.sh:252`) fires only for a file with NO
#     baseline entry. `lib.rs` HAS an entry, so that gate does not apply to it.
#   - The BASELINE rule (`check-file-size.sh:886-890`) refuses
#     `measured_count > baseline_count`, and AGENTS.md states it as "a baselined
#     file may not grow by even ONE code line". THIS is the binding constraint.
#
# So the default `N` in the guard is the ledger's recorded figure, and case 1
# pins exactly `N`, case 2 pins `N + 1`. If Task 1's ledger move did not land,
# these two cases disagree with each other and that is the guard working, not a
# harness bug — see `read_recorded` below.
#
# THE NINE CASES, and what each one rules out:
#
#   1. a fixture at exactly N                       -> green. An `<=` written as
#      a `<` would refuse the state the tree is in TODAY and this case is the only
#      thing that notices.
#   2. a fixture at N + 1                           -> RED, both numbers printed,
#      the file named, the sanctioned way out named. One line of headroom is the
#      whole budget; this is the case that spends it. ⚠ THE EXIT CODE IS THE
#      ASSERTION — the output greps are ADDITIONAL, never the verdict. AGENTS.md:
#      "grepping for the wrong word turns a real exit 1 into a green you invented."
#   3. the extra line is a COMMENT                  -> green. Proves the
#      instrument strips comments, so the guard measures code and not typing.
#      Mirrors `check-file-size.test.sh`'s "a gained comment line is green".
#   4. the extra line is inside `#[cfg(test)] mod tests` -> RED. THE ANTI-DODGE
#      CASE, and the one a naive implementation gets wrong in BOTH directions: an
#      instrument that cut at `#[cfg(test)]` would pass it green, and so would one
#      that counted only lines before the first blank. The guard must count the
#      test module, because otherwise the ratchet is satisfiable by MOVING code
#      rather than by writing less of it.
#   5. the file is MISSING                          -> RED. A guard that walks
#      nothing and reports green is the blind-walk failure
#      `check-file-size.sh:1080` exists to prevent, and this script must not
#      repeat it. `grep -vc` on an absent file exits 2 with no count, so an
#      unguarded `${n:-0}` would print "0 code lines" and go green forever.
#   6. the REAL tree at the default N               -> green. Every case above
#      runs a fixture; if the guard's hard-coded subject path were wrong, or its
#      fallback figure stale, or its ledger parse broken, this is the case that
#      catches it — and it is the case that runs in CI on every push.
#
# Cases 7-9 are the three FAIL-OPEN paths, reproduced by review before they were
# fixed. They are a different KIND of defect from 1-6: those ask whether the
# guard computes the right verdict on a file it can see, these ask whether it
# REFUSES when it cannot see at all — or cannot read the budget it is holding.
# Each one printed a confident green while having measured nothing:
#
#   7. the subject is UNREADABLE                    -> RED. `grep -vc` exits 2 and
#      prints no count, and `${n:-0}` turned that into "0 code lines", inside
#      every budget. Case 5 closes the ABSENT file; this closes the present-but-
#      unreadable one, which `-f` says nothing about.
#   8. the LEDGER is unreadable                     -> RED, and 8b/8c are the
#      controls that keep it honest: unreadable means REFUSE, while absent or
#      row-less still means the documented fallback. The reproduced hole was a
#      ledger recording N silently falling through to 800 — the guard widening
#      its own budget because it could not read its own budget.
#   9. a leading-ZERO limit                         -> RED. `08` satisfies
#      `^[0-9]+$`, then `((code > limit))` rejects it as invalid octal; the
#      error lands inside an `if` CONDITION, where `set -e` does not fire, so the
#      comparison vanishes and the guard goes green. 9d is the control: a plain
#      `0` is a valid integer and must still be COMPARED.
#
# Plain bash, not vitest: these are shell scripts, and green is the same bar
# `bash scripts/check-lib-size.test.sh` has to clear in CI.
set -euo pipefail

test_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
check_script="$test_dir/check-lib-size.sh"
repo_root="$(cd "$test_dir/.." && pwd)"

# Fail loudly rather than letting every case die with 126: a missing script under
# test is a different bug from a wrong exit code, and it is the first thing a TDD
# run needs to be told. THIS is the RED of this task.
if [[ ! -f "$check_script" ]]; then
  echo "FATAL: $check_script does not exist — implement it before running these tests." >&2
  exit 1
fi

failures=0

tmp_root="$(mktemp -d)"
trap 'rm -rf "$tmp_root"' EXIT

# Runs the script under test, capturing exit status and merged output. The
# `|| status=$?` is what keeps `set -e` from aborting the driver on the exits
# this test is asserting.
run_check() {
  status=0
  output="$("$check_script" "$@" 2>&1)" || status=$?
}

assert_eq() {
  local what="$1" expected="$2" actual="$3"
  if [[ "$expected" == "$actual" ]]; then
    echo "ok   $what"
  else
    echo "FAIL $what"
    echo "       expected: $expected"
    echo "       actual:   $actual"
    echo "       output:   $output"
    failures=$((failures + 1))
  fi
}

assert_contains() {
  local what="$1" needle="$2" haystack="$3"
  if [[ "$haystack" == *"$needle"* ]]; then
    echo "ok   $what"
  else
    echo "FAIL $what"
    echo "       expected to contain: $needle"
    echo "       actual output:       $haystack"
    failures=$((failures + 1))
  fi
}

# The mirror image of `assert_contains`, and it must be LINE-ANCHORED rather than
# "the whole output does not start with ok:": when a refusal and a stray green
# both land in `$output`, the merged stderr frequently comes FIRST, and a
# prefix test on the whole string passes on a run that printed a green line
# underneath it. That is the invented-green failure AGENTS.md warns about,
# committed in the harness instead of the guard, so it gets its own anchored form.
assert_no_ok_line() {
  local what="$1" haystack="$2" line
  while IFS= read -r line; do
    if [[ "$line" == ok:* ]]; then
      echo "FAIL $what"
      echo "       must not print a green line; found: $line"
      echo "       full output: $haystack"
      failures=$((failures + 1))
      return
    fi
  done <<<"$haystack"
  echo "ok   $what"
}

# ---------------------------------------------------------------------------
# N, read the SAME way the guard reads it.
#
# Deliberately NOT hard-coded here: if the guard falls back to its stamped figure
# while the ledger says something else, cases 1 and 2 would pin the wrong number
# and pass for the wrong reason. This mirrors the guard's precedence exactly —
# ledger row if the fixture has one, otherwise the same fallback the guard uses
# when it runs from a root with no ledger.
recorded() {
  local ledger="$1"
  if [[ -f "$ledger" ]]; then
    local n
    n="$(awk -F'\t' '$2 == "src-tauri/src/lib.rs" { print $1; exit }' "$ledger")"
    if [[ -n "${n:-}" ]]; then
      printf '%s\n' "$n"
      return
    fi
  fi
  # The guard's own fallback, re-stated here. If you change one, change the other:
  # a harness that pins a number the guard does not use tests nothing.
  printf '%s\n' "${LIB_SIZE_FALLBACK:-800}"
}

# A fixture repo: `src-tauri/src/lib.rs` plus a ledger recording N for it.
# `N` is a parameter and not a constant so cases 1, 2, 3 and 4 all agree on the
# budget without any of them re-deriving it.
#
# Sets `root` as a SIDE EFFECT rather than printing the path: a builder that ends
# in `printf '%s\n' "$root"` read through `$(...)` also swallows every `mkdir`
# error the substitution could produce, which is how a fixture silently lands in
# the wrong directory. Cases 1-4 each rebuild their own root anyway.
fixture() {
  local name="$1" n="$2"
  root="$tmp_root/$name"
  mkdir -p "$root/src-tauri/src" "$root/scripts"
  printf '# Size ratchet baseline.\n%s\tsrc-tauri/src/lib.rs\n' "$n" >"$root/scripts/file-size-baseline.txt"
}

emit_code() {
  local n="$1" i
  for ((i = 1; i <= n; i++)); do
    printf 'fn f%s() {}\n' "$i"
  done
}

# ---------------------------------------------------------------------------
# Cases 1 and 2: the ratchet itself, at N and at N + 1.

N="$(recorded "$repo_root/scripts/file-size-baseline.txt")"
echo "# default N = $N (ledger row, or the guard's fallback if the ledger has none)"

fixture at-n "$N"
emit_code "$N" >"$root/src-tauri/src/lib.rs"
run_check "$root"
assert_eq "case 1: a fixture at exactly N exits 0" "0" "$status"

fixture at-n-plus-1 "$N"
emit_code "$((N + 1))" >"$root/src-tauri/src/lib.rs"
run_check "$root"
assert_eq "case 2: a fixture at N + 1 exits 1" "1" "$status"
# The greps BELOW are decoration. The `assert_eq` above is the verdict; if the
# guard ever goes green here, this case is red whether or not the words are right.
assert_contains "case 2: names the file" "src-tauri/src/lib.rs" "$output"
assert_contains "case 2: prints the measured count" "$((N + 1))" "$output"
assert_contains "case 2: prints N" "$N" "$output"
assert_contains "case 2: names the sanctioned way out" "--code-lines" "$output"

# ---------------------------------------------------------------------------
# Case 3: the extra line is a comment, so the count does not move.

fixture comment "$N"
{
  emit_code "$N"
  printf '// a comment is not code\n'
} >"$root/src-tauri/src/lib.rs"
run_check "$root"
assert_eq "case 3: N code lines + one comment line exits 0 (the instrument strips comments)" "0" "$status"

# ---------------------------------------------------------------------------
# Case 4: THE ANTI-DODGE. N code lines, plus one MORE inside an inline test
# module. A guard that cut at `#[cfg(test)]` counts N and goes green; this one
# must count N + 1 and refuse.
#
# The assertion is on the exit code AND on the printed count, because a guard
# that ignored the test module would still exit 1 for a fixture that grew for an
# unrelated reason — the number is what says it saw the test line.

fixture cfg-test "$N"
{
  emit_code "$N"
  printf '#[cfg(test)]\nmod tests {\n    fn it_works() { assert_eq!(f1(), f1()); }\n}\n'
} >"$root/src-tauri/src/lib.rs"
run_check "$root"
assert_eq "case 4: a line gained inside #[cfg(test)] mod tests exits 1 (the anti-dodge case)" "1" "$status"
assert_contains "case 4: the count includes the test module's line ($((N + 1)) = $N + 4)" "$((N + 4))" "$output"

# ---------------------------------------------------------------------------
# Case 5: the subject is missing. RED, not green.
#
# The file is BUILT and then deleted rather than simply never written: an absent
# file proves the guard refuses, but a fixture that only ever built it proves the
# guard reads the file it is pointed at first. Both halves, in one case.

fixture missing "$N"
emit_code "$N" >"$root/src-tauri/src/lib.rs"
run_check "$root"
assert_eq "case 5a: the same fixture exits 0 before the file is deleted (it is reading this file)" "0" "$status"
rm "$root/src-tauri/src/lib.rs"
run_check "$root"
assert_eq "case 5: a missing lib.rs exits 1, not 0 (no blind walk)" "1" "$status"
assert_contains "case 5: says the file is missing" "src-tauri/src/lib.rs" "$output"

# ---------------------------------------------------------------------------
# Case 6: the REAL tree at the default N. Every case above runs a fixture, so
# this is the only one that can catch a wrong subject path, a stale fallback or a
# broken ledger parse — and it is the case that runs in CI.
#
# It reads the tree's OWN ledger, so on a tree where `lib.rs` sits at N this is
# green by construction; what it proves is that the guard resolves the real repo
# root, finds the hard-coded subject in it, and refuses nothing that exists.
#
# The root is passed EXPLICITLY rather than left to the `.` default so this case
# does not depend on the caller's cwd — "the default N" is the thing under test
# here (no `--code-lines`), not "the default root". CI runs the guard with no
# arguments from the repo root, which is the default-root path.

run_check "$repo_root"
assert_eq "case 6: the real tree exits 0 at the default N" "0" "$status"

# ---------------------------------------------------------------------------
# Cases 7-9: the THREE FAIL-OPEN PATHS — each of them was reproduced printing
# green while having measured nothing, or while measuring against a budget the
# guard had failed to read. They are grouped here rather than interleaved above
# because they are a different KIND of defect: cases 1-6 ask "does the guard
# compute the right verdict on a file it can see", cases 7-9 ask "does the guard
# REFUSE when it cannot see at all". All three verdicts below are EXIT CODES;
# the greps are decoration, per AGENTS.md.
#
# TECHNIQUE, and why it is not vacuous under root: case 7 chmods a fixture to
# 000, and root ignores the read bits — a `chmod 000` fixture would silently
# measure fine as root and the case would pass for the wrong reason. So the
# driver detects root (`id -u`) and, as root, substitutes a DIRECTORY at the
# subject path: root cannot read that either (`grep -v … dir` fails EISDIR), and
# `-f` is false for it, so it still exercises "the subject is not readable".
# For a non-root driver the plain `chmod 000` is the FAITHFUL case — `-f` stays
# true, so it is the guard's new readability refusal and not the pre-existing
# missing-file guard that has to do the work. The mode is restored in an EXIT
# trap so a failing run still tears its fixture tree down.
#
# Case 7 asserts on the count STRING too, which is what makes it specific to
# THIS hole and not to case 5's: an implementation that simply widened the
# `-f` test to a readability test would pass the exit-code half of case 7 on the
# strength of the missing-file message, and that message must not contain the
# measured count. Only a guard that refuses the UNREADABLE file can satisfy all
# three halves.

unreadable_ok=1
if [[ "$(id -u)" == "0" ]]; then
  # Root: chmod is inert, so make the subject a directory instead.
  unreadable_ok=0
fi

fixture unreadable "$N"
emit_code "$N" >"$root/src-tauri/src/lib.rs"
run_check "$root"
assert_eq "case 7a: the same fixture exits 0 before the subject is made unreadable" "0" "$status"

unreadable_mode=""
if ((unreadable_ok)); then
  chmod 000 "$root/src-tauri/src/lib.rs"
  unreadable_mode="000"
  # Restore in a trap, not just at the end: a case that fails midway must still
  # leave a tearable tree, and `rm -rf` on a 000 file under a restricted umask is
  # the kind of teardown that turns one failure into three.
  trap 'chmod 644 "$root/src-tauri/src/lib.rs" 2>/dev/null || true; rm -rf "$tmp_root"' EXIT
else
  rm "$root/src-tauri/src/lib.rs"
  mkdir "$root/src-tauri/src/lib.rs"
  unreadable_mode="directory"
fi

# `--code-lines` is passed EXPLICITLY here and not left to the ledger, so this
# case's verdict cannot depend on case 8 having changed how the ledger is read.
run_check "$root" --code-lines "$N"
assert_eq "case 7: an UNREADABLE lib.rs ($unreadable_mode) exits 1, not 0" "1" "$status"
# The count half: a guard that read nothing must print NO count. "0 code lines"
# is a measurement claim about a file nobody measured, and it is inside every
# budget ever set, which is the whole reason this case exists.
#
# THE NEEDLE IS "0 code lines," — WITH THE TRAILING COMMA, WHICH IS WHY IT IS NOT
# JUST "0 code lines". The green line's shape is `is N code lines, within M (…)`,
# so the comma separates the claim from the budget; a refusal is allowed to
# MENTION the phrase in prose (this one explains that an unreadable file is "not
# a subject of '0 code lines'"), and a bare substring test matched that sentence
# and failed the case on the strength of the guard correctly refusing. Matching
# the CLAIM's shape rather than a word in it is the same discipline as asserting
# on the exit code: the greps are decoration, and decoration that fires on a
# correct refusal is worse than none, because it trains you to ignore it.
if [[ "$output" == *"0 code lines,"* ]]; then
  echo "FAIL case 7: an unreadable subject must not report a count of 0 (that is a measurement of a file it never read)"
  echo "       output: $output"
  failures=$((failures + 1))
else
  echo "ok   case 7: an unreadable subject prints no '0 code lines' measurement claim"
fi
assert_no_ok_line "case 7: an unreadable subject prints no green line" "$output"
assert_contains "case 7: names the file" "src-tauri/src/lib.rs" "$output"

# ---------------------------------------------------------------------------
# Case 8: the LEDGER is unreadable or absent, and the guard must not widen its
# own budget to cover the gap.
#
# 8a is the reproduced hole: a ledger that exists but cannot be read made
# `recorded_lines` return empty, which is indistinguishable from "no row", so a
# ledger recording N fell through to the fallback and the guard announced a
# BUDGET LARGER THAN THE ONE IT COULD NOT READ — 8 became 800, and a file at
# N + 1 went green. The budget must never be silently widened by a read failure.
#
# 8b is the control that keeps 8a honest, and it is the reason this case is not
# just "refuse whenever the ledger is weird": a ledger that is present,
# readable, and simply has no row for the subject is the case the FALLBACK is
# for, and it must stay green. Without 8b, "refuse every ledger problem" would
# pass 8a and destroy the documented no-row path.
#
# Neither sub-case asserts on the ledger's message, because the two refusals
# (unreadable, absent) are deliberately allowed to differ; the exit code and the
# absence of a green line are the contract.

fixture ledger-unreadable "$N"
emit_code "$((N + 1))" >"$root/src-tauri/src/lib.rs"
run_check "$root"
assert_eq "case 8a-control: the same fixture at N + 1 is RED while its ledger is readable" "1" "$status"
chmod 000 "$root/scripts/file-size-baseline.txt"
run_check "$root"
assert_eq "case 8a: an UNREADABLE ledger exits 1, not 0 (it must not fall back to 800)" "1" "$status"
assert_no_ok_line "case 8a: an unreadable ledger prints no green line" "$output"
assert_contains "case 8a: names the ledger it could not read" "file-size-baseline.txt" "$output"
chmod 644 "$root/scripts/file-size-baseline.txt"

fixture ledger-no-row "$N"
emit_code "$((N + 1))" >"$root/src-tauri/src/lib.rs"
printf '# Size ratchet baseline.\n%s\tsome-other/file.rs\n' "$N" >"$root/scripts/file-size-baseline.txt"
run_check "$root"
assert_eq "case 8b: a ledger with NO row for the subject still uses the fallback and exits 0" "0" "$status"

# The same contract for a ledger that is simply ABSENT — and this is the one
# sub-case whose MESSAGE is load-bearing: "no ledger row" was the sentence the
# unreadable case printed too, which is what made the widening invisible.
fixture ledger-absent "$N"
emit_code "$((N + 1))" >"$root/src-tauri/src/lib.rs"
rm "$root/scripts/file-size-baseline.txt"
run_check "$root"
assert_eq "case 8c: an ABSENT ledger uses the fallback and exits 0 at N + 1 <= 800" "0" "$status"
assert_contains "case 8c: an absent ledger says no ledger FILE (not 'no ledger row')" "no ledger file" "$output"

# ---------------------------------------------------------------------------
# Case 9: a leading-zero limit fails the arithmetic open. `08` satisfies
# `^[0-9]+$`, then `((code > limit))` reads it as invalid octal, the comparison
# errors, and `set -e` does NOT fire inside an `if` condition — so the guard
# printed green with a budget it had just failed to parse.
#
# THE TWO EXIT CODES BELOW ARE DELIBERATELY DIFFERENT, AND THE DIFFERENCE IS THE
# POINT. A malformed `--code-lines` argument is MISUSE and exits 2 — the same code
# as an unknown flag or a missing number — and it is rejected BEFORE anything is
# measured, so there is no verdict to be wrong about. A malformed LEDGER ROW exits
# 1: the subject was readable and measurable, but the budget this script was handed
# is not one it can compare against. Both must be RED; neither may be green; they
# are different kinds of red, and pinning the right one is what stops a later
# "just make it exit 1" from turning a usage error into a measurement claim.

fixture leading-zero "$N"
emit_code "$((N + 1))" >"$root/src-tauri/src/lib.rs"
run_check "$root" --code-lines "0${N}"
assert_eq "case 9a: --code-lines 0$N (leading zero) exits 2 (misuse), not 0 (fail-open green)" "2" "$status"
assert_no_ok_line "case 9a: --code-lines 0$N prints no green line" "$output"
# THE ONLY ASSERTION IN THIS SUITE ON PROSE, AND IT IS THE ONE THAT SHOULD HAVE
# EXISTED FROM THE START. Every other case here asserts an exit code, and exit
# codes are exactly what let review round 2 ship a user-facing regression green:
# the leading-zero sentence was hoisted from three `echo` calls into a
# single-quoted variable, the backslash before each backtick stopped being stripped
# by the double quotes it used to sit in, and all three refusal paths started
# printing `` \`08\` `` where the operator used to read `` `08` ``. Nothing reddened,
# because nothing looked at the bytes. The needle is the sentence AS THE OPERATOR
# READS IT — backticks, no backslashes — and it is spelled out rather than built
# from escapes so that a future hoist cannot quietly re-introduce the same
# backslash. It pins the rendering, not the wording; reword the sentence and this
# line is meant to fail.
assert_contains "case 9a: the refusal renders \`08\` as backticks, not escaped as backslash-backtick" "(no leading zeros: \`08\` is rejected" "$output"
run_check "$root" "--code-lines=0${N}"
assert_eq "case 9b: --code-lines=0$N (equals form) exits 2 (misuse), not 0" "2" "$status"
assert_no_ok_line "case 9b: --code-lines=0$N prints no green line" "$output"

fixture leading-zero-row "$N"
emit_code "$((N + 1))" >"$root/src-tauri/src/lib.rs"
printf '# Size ratchet baseline.\n0%s\tsrc-tauri/src/lib.rs\n' "$N" >"$root/scripts/file-size-baseline.txt"
run_check "$root"
assert_eq "case 9c: a ledger ROW of 0$N exits 1, not 0" "1" "$status"
assert_no_ok_line "case 9c: a malformed ledger row prints no green line" "$output"
assert_contains "case 9c: names the subject whose row could not be used" "src-tauri/src/lib.rs" "$output"
# The third of the three refusal sites, pinned separately from 9a's: the same
# sentence is spoken at the two flag arms and at the malformed-ledger-row refusal,
# and it is the LEDGER site that is furthest from the flag parsing above it, so it
# is the one a future hoist touches first.
assert_contains "case 9c: the ledger refusal renders \`08\` as backticks too" "(no leading zeros: \`08\` is rejected" "$output"

# A plain `0` is NOT a leading-zero case — it is a valid integer — and it must
# keep being measured rather than refused, so the fix above cannot become
# "reject any limit that starts with 0". It is also the cheapest proof that the
# comparison still RUNS: 0 is below every fixture's count, so only a working
# comparison reddens this.
fixture zero-limit "$N"
emit_code 1 >"$root/src-tauri/src/lib.rs"
run_check "$root" --code-lines 0
assert_eq "case 9d: --code-lines 0 is a valid integer and still REFUSES (1 > 0)" "1" "$status"
assert_no_ok_line "case 9d: --code-lines 0 still compares rather than skipping the comparison" "$output"

if ((failures > 0)); then
  echo "FAIL: $failures assertion(s) failed" >&2
  exit 1
fi
echo "ok   all cases passed"