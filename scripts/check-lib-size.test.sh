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
# THE SIX CASES, and what each one rules out:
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

if ((failures > 0)); then
  echo "FAIL: $failures assertion(s) failed" >&2
  exit 1
fi
echo "ok   all cases passed"