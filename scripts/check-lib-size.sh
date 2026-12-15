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
# A separate script rather than a per-file override in the ratchet,
# because the ratchet is 1,500+ lines of census, ledgers and vacuity floors with a
# fixture harness whose LAST case — after every other one — asserts both
# ledgers are left byte-for-byte unchanged by a run: it re-`cksum`s each baseline
# and compares the digest against the one captured at the top of the file, then
# asks `git status --porcelain` / `git diff --quiet` that both tracked paths are
# clean. Cite that witness by what it asserts, not by a line number: this branch
# grew the harness by 14 lines above it (1,726 -> 1,740), which already slid the
# citation past the asserts and into the comment block above them. A per-file
# override is a new CONCEPT in that script and would drag that harness along with
# it; this one has no ledger to preserve and no walk to defend.
#
# THIS SCRIPT'S OWN SIZE, MEASURED 2026-12-12 on review round 4's tree, the commit
# the figures below are read AT being the one this stamp lands in. It used to describe
# itself as "a ~80-line script", which was false by a factor of five and had been
# false since the day the guard grew its refusal paths — a guard that misreports its
# own size is the exact claim this branch exists to remove, so the figure is stamped
# with the command that produced it and the date it was read:
#
#     grep -vcE '^[[:space:]]*(#|$)' scripts/check-lib-size.sh    -> 175 non-blank, non-comment
#     wc -l scripts/check-lib-size.sh                             -> 488 lines total
#
# The FIRST is the load-bearing figure and the one to re-run: it counts the lines
# that do something. It is STABLE under edits to this very paragraph, because every
# line added here is a comment line and the instrument drops comment lines — which
# is why the load-bearing figure is the one that can be stamped at all. `wc -l` is
# printed next to it only so a reader can see the file's whole footprint, and it is
# self-referential by construction: it moves when this stamp moves.
#
# A self-referential figure can NEVER be commit-addressable, because the commit that
# records the figure changes the file it measures. That paradox is not a defect of
# this stamp to be engineered away — no comment-inclusive count has a terminal
# state, since every comment edit here moves it — so `wc -l` is stamped as a DATED
# OBSERVATION and nothing stronger. It was 450 at round 2 and 478 at `abd6dc59`;
# both were true of the file the stamp landed in, because the stamping edit was
# chosen to land on its own figure. Then the next comment edit moved it again, and
# the figure above had to be re-stamped to land on itself once more. There is no
# fixed point of the process; there is only a fixed point of the one edit that set
# it, and it decays on first use. Adding a single comment line here moves `wc -l` by
# one while `grep -vcE '^[[:space:]]*(#|$)'` does not move at all.
#
# The load-bearing figure needs none of that: 175 is exact here and stays exact under
# every comment-only edit, which is precisely why it is the only sound one to stamp.
#
# NEITHER figure is the ratchet's own `code_lines` regex, which drops `//`, `*` and
# `/*` and so does not recognise a shell comment at all — that is why
# `check-lib-size.sh` guards `lib.rs` and not itself.
#
# THE TWO GATES, AND WHICH ONE BINDS `lib.rs` — do not confuse them:
#
#   - `HARD_GATE=800` — the `HARD_GATE` constant in `check-file-size.sh`'s THE
#     NUMBERS block, read by `class_gate`'s production arm — fires ONLY for a file
#     with no baseline entry (`verdict_class`'s no-ledger-row arm, the
#     `[[ -z "$baseline_count" ]]` test). `lib.rs` HAS an entry, so that gate does
#     not apply to it. The script's DEFAULT is that gate, kept for the case where
#     the ledger has no row — see FALLBACK below.
#   - The BASELINE rule (`verdict_class`'s baseline arm, the
#     `((measured_count > baseline_count))` comparison) refuses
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
#   795   code lines in `src-tauri/src/lib.rs`, and 795 in that path's row of
#         `scripts/file-size-baseline.txt` — the row this script's `$2 == subject`
#         lookup below resolves by path, by reading its `$1` column, never by row
#         number — both measured 2026-12-12 on `feature/macos-cfg-blindspot` at
#         `0ec2f485`:
#             grep -vcE '^[[:space:]]*(//|\*|/\*|$)' src-tauri/src/lib.rs
#             awk -F'\t' '$2 == "src-tauri/src/lib.rs"' scripts/file-size-baseline.txt
#         Same instrument as the ratchet's `code_lines` (below), so the two cannot
#         drift into meaning different things.
#
#         THERE IS NO SUCH ROW TODAY, on either `main` or this branch: the lookup
#         above resolves to nothing, which is exactly why the 800 FALLBACK below is
#         what binds `lib.rs`. 795 is stamped history for 2026-12-12, not a current
#         ledger value, and it is NOT rewritten to match that absence. The citation
#         used to give the row number as well, anchoring it to line 18 of the
#         ledger, and the 2026-12-15 reseed that put the engine crates under the
#         ratchet repointed line 18 at a `crates/` file; the row-number form is gone
#         for that reason, since a row number is the one part of this citation the
#         ledger can move without the guard changing.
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
# function so the two can never disagree about what a code line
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
# read as a flag.
#
# THE STATUS IS CAPTURED, AND THAT IS THE FIX FOR FAIL-OPEN PATH (1). The
# instrument line below is character-for-character the ratchet's; the wrapper
# around it is what used to swallow the difference. `grep -vc` has three outcomes
# and only two of them are measurements:
#
#   exit 0  at least one line matched — a measurement
#   exit 1  the file was READ and nothing matched — a measurement of ZERO
#   exit 2+ the file was NOT READ at all — not a measurement, and never a number
#
# `${n:-0}` collapsed the third onto the second, so an UNREADABLE subject printed
# "0 code lines" and exited 0 — green for a file nobody measured, and 0 is the one
# figure that satisfies every budget. That is the same hole
# `check-file-size.sh`'s `code_lines` documents and closes by returning the status
# and printing NO number; this wrapper now does the same, and the caller refuses.
#
# The verdict is still never taken from grep's status as a COUNT — a non-zero
# status here is only ever read as "did this file get read at all", and a failed
# search is not an empty one. A comment-only fixture stays exit 1 -> a real
# measurement of 0 -> green, exactly as before; only the unreadable case moves.
code_lines() {
  local file="$1" n status=0
  n="$(grep -vcE '^[[:space:]]*(//|\*|/\*|$)' -- "$file")" || status=$?
  if ((status > 1)); then
    # Print no number: a caller that gets a non-zero status back must not be able
    # to read a half-truth out of stdout, and grep itself prints the OS error.
    return "$status"
  fi
  printf '%s\n' "${n:-0}"
}

# THE BUDGET'S NUMBER SHAPE. A bare run of digits is NOT a usable integer: `08`
# satisfies `^[0-9]+$` and then fails as invalid octal in `((code > limit))`.
# That failure lands inside an `if` CONDITION, where `set -e` does not fire, so
# the comparison silently vanishes and the guard goes green — fail-open path (3).
# The fix is to reject the shape at the door rather than to compare defensively
# downstream: a leading zero means somebody meant decimal and typed something
# this parser cannot honour, and guessing (treating `08` as 8) would be a second
# silent reinterpretation. So: digits only, and a leading zero only when the
# number IS zero. This accepts every figure the ledgers actually record, and
# refuses the one spelling the arithmetic cannot be trusted on.
#
# Held in a variable and not inlined for the same reason `check-file-size.sh`
# holds `BASELINE_LINE_RE` there: a literal is easier to drift out of sync with
# the three call sites that use it.
PLAIN_INT_RE='^(0|[1-9][0-9]*)$'

# THE SAME RULE, IN PROSE, HELD IN A VARIABLE FOR THE SAME REASON. It is spoken at
# THREE sites — the two `--code-lines` flag arms and the malformed-ledger-row
# refusal below — and it was previously typed out three lines at a time in each.
# The three copies were byte-identical when hoisted (checked against `a1909828`),
# so this is NOT a fix for drift that has happened; it is the application of the
# rule the comment above `PLAIN_INT_RE` already states, to the PROSE that explains
# the regex rather than to the regex itself. Three copies of one sentence are three
# sentences waiting to disagree, and the disagreement would be silent: nothing
# compares them.
#
# THE QUOTES BELOW ARE THE WHOLE TRAP, AND THE FIRST VERSION OF THIS HOIST GOT IT
# WRONG. The three sites used to be a *double-quoted* `echo` carrying `` \`08\` ``,
# and inside double quotes the shell eats the backslash before each backtick — the
# operator read `` `08` ``. A single-quoted variable keeps a backslash as a
# backslash, so copying those escapes in verbatim printed `` \`08\` `` instead, on
# all three paths. The text is therefore written here with its backticks PLAIN and
# no escapes at all, which is what single quotes were always going to mean.
#
# It is printed with `printf '%s\n'`, not `%b`: the string holds no escape
# sequence, so there is nothing for `%b` to expand, and a format that claims to
# resolve escapes would be a claim about text that has none. (The first version of
# this hoist justified `%b` on the grounds that `%s` "would hand the backslash to
# the operator while `%b` resolves it". That is false: `%b` expands `\n`, `\t`,
# `\\`, `\0` and `\e` and does not expand `` \` `` — the two formats emitted
# byte-identical output for this string. The real defect the hoist introduced was
# the quote change above, and the false rationale hid it by describing a
# difference that does not exist.) `%s\n` is still preferred over a bare `echo`
# for the reason `code_lines` above gives for it: `echo` interprets leading `-`
# and backslash escapes in its argument on some shells, and the sentence here
# begins with spaces and contains a backtick.
#
# `scripts/check-lib-size.test.sh` cases 9a and 9c now assert this sentence's
# RENDERING, which is the instrument whose absence let the regression through: that
# suite asserted exit codes only, so it was green across all three refusal paths
# while every one of them misprinted what it was telling the operator.
PLAIN_INT_WHY='       (no leading zeros: `08` is rejected rather than guessed at, because
        (( code > limit )) reads it as invalid octal and the comparison would
        fail open — a guard that cannot parse its own budget must not go green)'

# The ratchet's default: this file's row in `scripts/file-size-baseline.txt`.
#
# THE DISTINCTION THE OLD VERSION COULD NOT MAKE, AND WHY IT MATTERS (path (2)):
# `recorded_lines` used to return empty for BOTH "there is no ledger" and "there
# is a ledger but I could not read it", and the caller fell through to the
# fallback in both — which announced a budget LARGER THAN THE ONE IT HAD JUST
# FAILED TO READ, while saying "no ledger row" in both sentences. A guard that
# quietly widens its own budget because it cannot read its own budget is worse
# than one with no budget, because the widening is invisible.
#
# So the two cases now leave DIFFERENT marks, in the only channel this script
# has to signal a parse failure:
#
#   `RECORDED`  set to the row, or to the empty string when the ledger is present,
#               readable and simply has no row for the subject.
#   `LEDGER_STATE`  `row` | `none` (readable, no row) | `absent` (no ledger file)
#               | `unreadable` (present but not readable / not a plain file).
#
# FOUR states, and every one of them is set by a `[[ … ]]` test — which is the whole
# reason this function needs no error arm around its `awk` (see below).
#
# `absent` is still the documented fallback's home; `none` too. `unreadable` is a
# REFUSAL, and the caller checks it. `check-file-size.sh`'s `read_baseline`
# refuses a malformed baseline rather than skipping the lines it cannot parse;
# this is that rule at the granularity this script has — one row, one ledger.
recorded_lines() {
  local ledger="$1" n
  LEDGER_STATE="absent"
  RECORDED=""
  # The three refusals-or-passes, in the order they have to be tested: a directory
  # or a dangling symlink answers `-f` false but is still a ledger somebody put
  # there, so it must not be reported as an absent one.
  if [[ -d "$ledger" ]]; then
    LEDGER_STATE="unreadable"
    return 0
  fi
  if [[ ! -f "$ledger" ]]; then
    return 0 # LEDGER_STATE stays `absent`
  fi
  if [[ ! -r "$ledger" ]]; then
    LEDGER_STATE="unreadable"
    return 0
  fi
  # THE `[[ ! -r ]]` TEST ABOVE **IS** THE WHOLE REFUSAL, and this line deliberately
  # carries no `|| { LEDGER_STATE="unreadable"; }` arm: there was one, and it could
  # not fire. This script's job is ONE count against ONE row, so the only ledger
  # failure worth catching is "I cannot read this file", and that is a readability
  # question answered by a `stat`-backed `-r` test before `awk` is ever spawned.
  # Anything `awk` itself does to an already-open, already-readable file is not a
  # state this guard has a name for: a row it cannot match is `none` (the
  # documented fallback), and a row it matches but cannot parse is caught by the
  # caller's `PLAIN_INT_RE` test, which refuses it rather than guessing. So there
  # is no state left for an `awk` error arm to set, and an arm that sets one is a
  # claim about a path that does not exist — the same class as the header's own
  # "~80-line script" until it was measured.
  n="$(awk -F'\t' -v subject="$subject" '$2 == subject { print $1; exit }' "$ledger" 2>/dev/null)"
  if [[ -n "$n" ]]; then
    RECORDED="$n"
    LEDGER_STATE="row"
  else
    LEDGER_STATE="none"
  fi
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
                   script's header when no ledger row is recorded for it. N must
                   be a plain integer with no leading zeros: `08` is rejected,
                   not guessed at.

Exits 0 when the file is within budget, 1 when it is over, and 1 when the file
is missing, unreadable, or when the ledger exists but cannot be read — a guard
that walks nothing, reads nothing, or cannot read its own budget must not read as
green. Exit 2 is misuse: unknown or malformed arguments, or no such repo-root.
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
      if [[ ! "$2" =~ $PLAIN_INT_RE ]]; then
        echo "error: --code-lines expects a plain non-negative integer, got: $2" >&2
        printf '%s\n' "$PLAIN_INT_WHY" >&2
        exit 2
      fi
      limit="$2"
      shift 2
      ;;
    --code-lines=*)
      limit="${1#--code-lines=}"
      if [[ ! "$limit" =~ $PLAIN_INT_RE ]]; then
        echo "error: --code-lines expects a plain non-negative integer, got: $limit" >&2
        printf '%s\n' "$PLAIN_INT_WHY" >&2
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
# That is exactly the blind walk `run_guard`'s `FLOOR_FILES` refusal refuses for
# the whole census, and this script must not repeat it in miniature.
if [[ ! -f "$path" ]]; then
  echo "RED: $subject is MISSING under $root — refusing rather than reporting green." >&2
  echo "     A guard that walks nothing measures nothing, and a missing count would" >&2
  echo "     read as '0 code lines', inside every budget. Check the repo-root you" >&2
  echo "     passed, and that the subject has not been renamed or moved." >&2
  exit 1
fi

# THE SUBJECT MUST ALSO BE READABLE. `-f` says the path exists; it says nothing
# about whether the process can open it, and an UNREADABLE subject is fail-open
# path (1): `grep -vc` exits 2 with no count, `${n:-0}` turned that into
# "0 code lines", and 0 clears every budget — so a `chmod 000` subject, or a file
# owned by another uid on a shared checkout, printed a confident green for a file
# it never measured. Refusing here is belt-and-braces over `code_lines`' own
# status check below: this refusal names the file and the cause, and the status
# check makes sure that no path through this script can ever print a count it did
# not measure.
if [[ ! -r "$path" ]]; then
  echo "RED: $subject exists under $root but is NOT READABLE — refusing rather than reporting green." >&2
  echo "     An unreadable subject is not a subject of '0 code lines'; it is a subject that" >&2
  echo "     was never measured, and 0 clears every budget. Check the file's mode and owner" >&2
  echo "     (ls -l $path), and restore read permission before trusting any count." >&2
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
  recorded_lines "$ledger"
  limit="$RECORDED"

  # AN UNREADABLE LEDGER IS A REFUSAL, NOT A WIDER BUDGET (fail-open path (2)).
  #
  # The old code let this case fall through to the fallback, so a ledger
  # recording 795 became 800 the moment `awk` could not open it — a guard that
  # widened its own budget because it could not read its own budget, and said
  # "no ledger row" while doing it. A budget this script cannot read is a budget
  # it does not have, and the honest answer is a refusal.
  #
  # `absent` and `none` keep the documented fallback. That is deliberate and not
  # an oversight: a root with no ledger, or a ledger with no row for this subject,
  # has no recorded figure to disagree with, so the stamped figure governs — and
  # the message now says WHICH of the two it was, which is the part that used to
  # lie.
  case "$LEDGER_STATE" in
    unreadable)
      echo "RED: the ledger $ledger exists but could NOT BE READ — refusing rather than guessing a budget." >&2
      echo "     Falling back to the stamped figure here would WIDEN the budget (795 recorded" >&2
      echo "     for $subject would become the 800 fallback) precisely when the recorded number" >&2
      echo "     was unreadable, and a guard that cannot read its own budget must not go green." >&2
      echo "     Check the file's mode and owner, and restore read permission." >&2
      exit 1
      ;;
    absent)
      limit=800 # FALLBACK — see the header for why this is the HARD GATE and not 795.
      source_of_limit="the fallback stamped in this script's header (no ledger file at $ledger)"
      ;;
    none)
      # The same FALLBACK figure as the `absent` arm above — see the header for why
      # it is the HARD GATE and not 795 — reached for a different reason, and the
      # message must say which, or the two states become indistinguishable in the
      # output again (which is how the unreadable case used to hide).
      limit=800
      source_of_limit="the fallback stamped in this script's header (no ledger row for $subject in $ledger)"
      ;;
    row) ;;
    # NO `*)` ARM. `recorded_lines` assigns `LEDGER_STATE` on EVERY path it can
    # take — `absent` at entry, then one of `unreadable` / `row` / `none` — so no
    # value can reach this `case` that the four arms above do not already name, and
    # the arm that used to be here was unreachable AND untestable: no fixture can
    # produce a fifth state, so it could never be reddened and could never be kept
    # honest. A refusal that cannot be made to fire is decoration wearing the
    # costume of a guard. The four arms ARE the exhaustive set, and the function's
    # own comment above says so.
  esac

  # A recorded row that this script cannot put through its own comparison is not
  # a budget. The ledger is the ratchet's book and this script does not get to
  # reinterpret its numbers, so a malformed row is named and refused rather than
  # guessed at (fail-open path (3), ledger spelling).
  if [[ ! "$limit" =~ $PLAIN_INT_RE ]]; then
    echo "RED: the ledger row for $subject in $ledger is not a plain integer: '$limit'." >&2
    printf '%s\n' "$PLAIN_INT_WHY" >&2
    echo "     Re-record the row with \`bash scripts/check-file-size.sh --update\`." >&2
    exit 1
  fi
fi

# NO pre-initialisation of `code`: the assignment below is the only writer, and
# `|| code_status=$?` assigns it on every path too — a `code=""` line above could
# only be read by the `[[ -z "$code" ]]` test as "the instrument measured nothing",
# which is a claim about a run that has not happened yet. Decoration that states a
# falsehood about its own control flow.
code_status=0
code="$(code_lines "$path")" || code_status=$?
if ((code_status > 0)) || [[ -z "$code" ]]; then
  # `code_lines` prints no number when it could not read the file, so nothing
  # above this line may have produced a count. The `-r` test above should have
  # caught every ordinary unreadable case first; this is the backstop that makes
  # "prints a count it did not measure" unreachable rather than merely unlikely.
  # The `|| code_status=$?` is what lets this branch run at all: a bare
  # `code="$(…)"` would trip `set -e` first and leave the caller with status 2
  # and no sentence explaining it.
  echo "RED: $subject could NOT BE MEASURED — refusing rather than reporting green." >&2
  echo "     The instrument returned no count, so there is no figure to compare against" >&2
  echo "     $limit, and an unread file is not a file of zero code lines." >&2
  exit 1
fi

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