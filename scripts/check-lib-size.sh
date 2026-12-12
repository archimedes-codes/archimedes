#!/usr/bin/env bash
#
# THE LOCAL GUARD FOR `src-tauri/src/lib.rs`'s CODE-LINE COUNT.
#
#     usage: check-lib-size.sh [repo-root] [--code-lines N]
#
# WHY THIS EXISTS, AND WHY IT IS NOT ANOTHER LINE IN `check-file-size.sh`:
#
# `lib.rs` has one line of headroom under the only number that binds it, and
# nothing local says so. `make check` (Makefile:423-429) runs `cargo fmt`,
# `cargo clippy`, `cargo test`, `pnpm build` and `pnpm test` — zero `scripts/*` —
# and the ratchet's own fixture harness (`check-file-size.test.sh`) is 1,726 lines
# that only CI runs. So an agent editing `lib.rs` gets no local signal at all that
# it has spent the budget. This script is that signal: one file, one number, run
# it before you push.
#
# A separate ~80-line script rather than a per-file override in the ratchet,
# because the ratchet is 1,500+ lines of census, ledgers and vacuity floors with a
# fixture harness whose case at `check-file-size.test.sh:1700-1716` asserts both
# ledgers are left byte-for-byte unchanged by a run. A per-file override is a new
# CONCEPT in that script and would drag that harness along with it; this one has
# no ledger to preserve and no walk to defend.
#
# THE TWO GATES, AND WHICH ONE BINDS `lib.rs` — do not confuse them:
#
#   - `HARD_GATE=800` (`check-file-size.sh:252`) fires ONLY for a file with no
#     baseline entry (`check-file-size.sh:876-883`). `lib.rs` HAS an entry, so
#     that gate does not apply to it. The script's DEFAULT is that gate, kept for
#     the case where the ledger has no row — see FALLBACK below.
#   - The BASELINE rule (`check-file-size.sh:886-890`) refuses
#     `measured_count > baseline_count`, and AGENTS.md states it as "a baselined
#     file may not grow by even ONE code line". THIS is the binding constraint,
#     and it is what `--code-lines N` asserts.
#
# SO THE DEFAULT IS THE LEDGER'S RECORDED FIGURE, READ AT RUN TIME. Reading it
# beats hard-coding it in two ways: the guard and the ratchet can never disagree,
# and a `--update` moves both together. The hard-coded number below is a FALLBACK
# for a root that has no ledger, not the normal path.
#
# THE NUMBERS:
#
#   795   code lines in `src-tauri/src/lib.rs`, and 795 recorded at
#         `scripts/file-size-baseline.txt:18`, both measured 2026-12-12 on
#         `feature/macos-cfg-blindspot` at `0ec2f485`:
#             grep -vcE '^[[:space:]]*(//|\*|/\*|$)' src-tauri/src/lib.rs
#             awk -F'\t' '$2 == "src-tauri/src/lib.rs"' scripts/file-size-baseline.txt
#         Same instrument as the ratchet's `code_lines` (below), so the two cannot
#         drift into meaning different things.
#
#   FALLBACK 800. Deliberately the HARD GATE and NOT 795: it is the last-resort
#     figure for a root with no ledger to read, and stamping the ledger's current
#     row there would mean the fallback silently REFUSES the file the ratchet
#     still accepts the moment anyone runs `--update`. A fallback should refuse
#     growth past the band's ceiling, not freeze a snapshot. Stamp this number
#     with its date and the command above, the way `docs/agents/census.md` does.
#
# THE SUBJECT IS HARD-CODED, ON PURPOSE. `src-tauri/src/lib.rs` is the file the
# source-text lints read and the file every platform-adjacent change lands in; it
# is a specific file with a specific budget, not a class. A generalised form would
# need `check-file-size.sh`'s ledger, its exemption table and its vacuity floors,
# and would buy nothing here — the ratchet already generalises across every
# baselined file, and this script's job is to make ONE of them cheap to check.
set -euo pipefail

# THE INSTRUMENT — copied VERBATIM from `check-file-size.sh`'s `code_lines`
# (`check-file-size.sh:382`) so the two can never disagree about what a code line
# is. Drops blank lines, whole-line `//`, block-comment continuation lines starting
# `*`, and lines starting `/*`.
#
# Inline `#[cfg(test)] mod tests` code **IS** COUNTED. That is not an oversight to
# be tidied up, it is the whole point: the ratchet records `lib.rs` at a figure
# that includes its test module, and a guard that cut at `#[cfg(test)]` would be
# satisfiable by MOVING code into the test module rather than writing less of it.
# `check-lib-size.test.sh` case 4 is the fixture that pins this — it gains one
# line inside `mod tests` and must go red.
#
# `-- "$f"` is the end-of-options separator: a filename beginning `-` must not be
# read as a flag. `${n:-0}` is safe here ONLY because the missing-file case has
# already returned by then — see that guard below; an unguarded zero on an absent
# file is the blind-walk green this script exists to prevent.
code_lines() {
  local file="$1" n
  n="$(grep -vcE '^[[:space:]]*(//|\*|/\*|$)' -- "$file")"
  printf '%s\n' "${n:-0}"
}

# The ratchet's default: this file's row in `scripts/file-size-baseline.txt`, or
# empty when there is no ledger or no row for it.
recorded_lines() {
  local ledger="$1" n
  [[ -f "$ledger" ]] || return 0
  n="$(awk -F'\t' '$2 == "src-tauri/src/lib.rs" { print $1; exit }' "$ledger")"
  printf '%s\n' "${n:-}"
}

usage() {
  cat <<'EOF'
usage: check-lib-size.sh [repo-root] [--code-lines N]

Guards the code-line count of src-tauri/src/lib.rs — the one file with a
one-line budget that no local gate polices.

  repo-root    defaults to `.`; resolved to an absolute path.
  --code-lines N   assert the file is at most N code lines. This is the RATCHET
                   form and the one that matches the baseline rule. Default: the
                   figure recorded for lib.rs in scripts/file-size-baseline.txt,
                   read at run time, falling back to the stamped number in this
                   script's header when no ledger is present.

Exits 0 when the file is within budget, 1 when it is over, and 1 when the file
is missing (a guard that walks nothing must not read as green).
EOF
}

# ---------------------------------------------------------------------------
# Arguments.

root="."
limit=""

while (($# > 0)); do
  case "$1" in
    --code-lines)
      if (($# < 2)); then
        echo "error: --code-lines needs a number" >&2
        exit 2
      fi
      if [[ ! "$2" =~ ^[0-9]+$ ]]; then
        echo "error: --code-lines expects a non-negative integer, got: $2" >&2
        exit 2
      fi
      limit="$2"
      shift 2
      ;;
    --code-lines=*)
      limit="${1#--code-lines=}"
      if [[ ! "$limit" =~ ^[0-9]+$ ]]; then
        echo "error: --code-lines expects a non-negative integer, got: $limit" >&2
        exit 2
      fi
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    -*)
      echo "error: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
    *)
      if [[ "$root" != "." ]]; then
        echo "error: more than one repo-root given: $root and $1" >&2
        exit 2
      fi
      root="$1"
      shift
      ;;
  esac
done

# The `resolved=` is the point: `root="$(cd …)"` would leave `root` EMPTY when the
# `cd` fails — command substitution assigns before the `if` reads it — and the
# error below would print "no such repo-root: " with nothing after the colon.
if ! resolved="$(cd "$root" 2>/dev/null && pwd)"; then
  echo "error: no such repo-root: $root" >&2
  exit 2
fi
root="$resolved"

# THE SUBJECT. Hard-coded; see the header for why this is one file and not a class.
subject="src-tauri/src/lib.rs"
path="$root/$subject"
ledger="$root/scripts/file-size-baseline.txt"

# A MISSING FILE IS A REFUSAL, NOT A GREEN.
#
# `grep -vc` on an absent file exits 2 and prints no count, so `${n:-0}` would
# yield 0 — and 0 is within every budget, so a guard pointed at a typo'd root, a
# deleted file or a renamed subject would report "0 code lines, green" forever.
# That is exactly the blind walk `check-file-size.sh:1080` refuses for the whole
# census, and this script must not repeat it in miniature.
if [[ ! -f "$path" ]]; then
  echo "RED: $subject is MISSING under $root — refusing rather than reporting green." >&2
  echo "     A guard that walks nothing measures nothing, and a missing count would" >&2
  echo "     read as '0 code lines', inside every budget. Check the repo-root you" >&2
  echo "     passed, and that the subject has not been renamed or moved." >&2
  exit 1
fi

# ---------------------------------------------------------------------------
# The budget.
#
# `--code-lines N` is an explicit override; otherwise the ledger's recorded row is
# the default, because that is the number the ratchet actually enforces and the
# two can then never disagree. The fallback only fires when there is no ledger to
# read.
source_of_limit="ledger"
if [[ -n "$limit" ]]; then
  source_of_limit="the --code-lines flag"
else
  limit="$(recorded_lines "$ledger")"
  if [[ -z "$limit" ]]; then
    limit=800 # FALLBACK — see the header for why this is the HARD GATE and not 795.
    source_of_limit="the fallback stamped in this script's header (no ledger row for $subject under $root)"
  fi
fi

code="$(code_lines "$path")"

if ((code > limit)); then
  echo "RED: $subject: $code code lines > $limit allowed ($source_of_limit)." >&2
  echo "     Either shrink it, or move the addition behind a seam in a sibling file" >&2
  echo "     — the default move is to extract, not to add (AGENTS.md, Keep files small)." >&2
  echo "     If the rise is intentional, re-record it with" >&2
  echo "         bash scripts/check-file-size.sh --update" >&2
  echo "     and justify it in the PR body, then re-run this guard with" >&2
  echo "         bash scripts/check-lib-size.sh --code-lines $code" >&2
  echo "     Re-measure it yourself:" >&2
  echo "         grep -vcE '^[[:space:]]*(//|\\*|/\\*|\$)' $subject" >&2
  exit 1
fi

echo "ok: $subject is $code code lines, within $limit ($source_of_limit)."