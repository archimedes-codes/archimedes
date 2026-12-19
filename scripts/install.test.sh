#!/usr/bin/env bash
#
# Tests for scripts/install.sh — the one-command installer.
#
# WHY THIS FILE EXISTS AND NOT ONLY `install.sh --self-test`:
#
# The premise mode inside install.sh drives the REAL script under stubbed
# platforms, which is the right shape and the right place for the platform
# matrix — the cases need the script's own detection code, so a copy would test
# the copy. What it CANNOT assert about itself is the two things this file adds,
# and both are properties of the harness rather than of the script:
#
#   1. A stubbed `--dry-run` must make ZERO network requests. install.sh's own
#      cases stub `curl` as a silent recorder, so a dry-run that grew a real
#      download would still pass there — the recorder answers 0 and the case only
#      checks the exit code and a substring. This file stubs `curl` as a FAILURE
#      and asserts the script never reaches it, which is the only way "dry-run
#      touches nothing" is a tested claim rather than a documented one.
#      (MEASURED, and it is a real property not a hypothetical: an unpinned
#      `--dry-run` DOES make one request — the `/releases/latest` redirect lookup
#      — and exits 1 when it is refused. A pinned ARCHIMEDES_VERSION makes none.)
#
#   2. The premise mode must actually RUN. A `--self-test` that exited 0 having
#      matched no case is the permanently-green instrument this repo keeps
#      recording, so case 4 counts the `ok` lines and refuses a zero.
#
# NO NETWORK, NO SUDO, NO REAL INSTALL. Every command that could mutate the
# machine is replaced by a recorder on PATH; the script under test never sees
# `/usr/bin` at all, so a regression cannot install a package from a test run.
#
# Plain bash, same convention as check-versions.test.sh, release-notes.test.sh
# and compose-updater-manifest.test.sh, and the same CI bar: this runs in the
# `scripts` job of ci.yml.
set -euo pipefail

test_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
install_script="$test_dir/install.sh"

if [[ ! -f "$install_script" ]]; then
  echo "FATAL: $install_script does not exist — implement it before running these tests." >&2
  exit 1
fi

failures=0
tmp_root="$(mktemp -d)"
trap 'rm -rf "$tmp_root"' EXIT

pass() { printf 'ok   %s\n' "$1"; }
fail() { printf 'FAIL %s\n' "$1"; failures=$((failures + 1)); }

# ---------------------------------------------------------------------------
# The harness: run install.sh under a stubbed platform, capture stdout+stderr
# and the exit code, and hand back the log of every mutating command it tried.
#
#   run_case <arch> <os> <managers-present> <env-assignments...> -- <args...>
#
# The manager list is WHITELIST, not blacklist, and that is load-bearing: a stub
# dir that merely omitted `dnf` would inherit the HOST's `apt-get` from
# /usr/bin, and a case meant to exercise the AppImage fallback would silently
# exercise the rpm branch instead. Nothing from the host is on PATH.
# ---------------------------------------------------------------------------
case_n=0
run_case() {
  local arch="$1" os="$2" present="$3"
  shift 3
  local envs=()
  while [[ "${1:-}" != "--" ]]; do envs+=("$1"); shift; done
  shift # the --
  local args=("$@")

  case_n=$((case_n + 1))
  local cbin="$tmp_root/case-$case_n"
  local log="$tmp_root/case-$case_n.log"
  : >"$log"
  rm -rf "$cbin"; mkdir -p "$cbin"

  cat >"$cbin/uname" <<EOF
#!/usr/bin/env bash
case "\$1" in -m) echo "$arch" ;; -s) echo "$os" ;; esac
EOF
  local m
  for m in dnf apt-get rpm rpmkeys dnf5; do
    case " $present " in *" $m "*) printf '#!/usr/bin/env bash\nexit 0\n' >"$cbin/$m" ;; esac
  done

  # `curl` FAILS rather than records. This is the difference between this file
  # and install.sh's own premise mode, and the reason both exist: a recorder
  # answers 0, so a dry-run that started downloading would pass a case that only
  # checks exit codes. A refusal makes the attempt visible in the log AND in the
  # output.
  cat >"$cbin/curl" <<EOF
#!/usr/bin/env bash
printf 'CURL %s\n' "\$*" >>"$log"
printf 'curl: (7) refused by the test harness — install.sh --dry-run must not use the network\n' >&2
exit 7
EOF
  # The same for every command that mutates. `sudo` and `hdiutil` are the two
  # that would matter on a real machine; the rest keep a stray call from
  # silently succeeding against the host.
  for t in sudo hdiutil ditto dnf5 apt-get-dummy install rpmkeys-import; do
    cat >"$cbin/$t" <<EOF
#!/usr/bin/env bash
printf 'MUTATED %s\n' "\$*" >>"$log"
exit 0
EOF
  done

  for t in bash mktemp find gpg awk tr sed cat dirname basename rm mkdir printf \
           install chmod rmdir env; do
    local p
    p="$(command -v "$t" 2>/dev/null || true)"
    [[ -n "$p" ]] && ln -sf "$p" "$cbin/$t"
  done

  chmod +x "$cbin"/* 2>/dev/null || true

  local out got=0
  out="$(env -u ARCHIMEDES_VERSION "${envs[@]}" \
    PATH="$cbin" STUB_LOG="$log" \
    bash "$install_script" "${args[@]}" 2>&1)" || got=$?

  printf '%s\n' "$out" >"$tmp_root/case-$case_n.out"
  RUN_CASE_EXIT="$got"
  RUN_CASE_OUT="$out"
  RUN_CASE_LOG="$log"
}

expect_exit() { # <label> <want>
  if [[ "$RUN_CASE_EXIT" == "$2" ]]; then pass "$1 (exit $2)"
  else fail "$1 (wanted exit $2, got $RUN_CASE_EXIT)
$RUN_CASE_OUT"; fi
}
expect_has() { # <label> <needle>
  if [[ "$RUN_CASE_OUT" == *"$2"* ]]; then pass "$1"
  else fail "$1 (output lacked: $2)
$RUN_CASE_OUT"; fi
}
expect_no_network() { # <label>
  if grep -q '^CURL ' "$RUN_CASE_LOG" 2>/dev/null; then
    fail "$1
$(grep '^CURL ' "$RUN_CASE_LOG" | head -3)"
  else pass "$1"; fi
}
expect_no_mutation() { # <label>
  if grep -q '^MUTATED ' "$RUN_CASE_LOG" 2>/dev/null; then
    fail "$1
$(grep '^MUTATED ' "$RUN_CASE_LOG" | head -3)"
  else pass "$1"; fi
}

# A version that is definitely released, so no case depends on the network.
V=v0.23.1

printf 'install.sh tests (stubbed platforms, no network, no sudo)\n\n'

# --- 1. THE REGRESSION: --dry-run on macOS must plan, not die. ---------------
# This is the bug this whole change exists to fix. The shipped gate sat on
# `hdiutil attach` alone, leaving the `find` + `die "no .app found inside the
# dmg"` live against an empty directory, so the flag that exists to let a human
# read the plan exited 1 on the one platform it cannot show a plan for.
run_case arm64 Darwin "" "ARCHIMEDES_VERSION=$V" -- --dry-run
expect_exit "macOS --dry-run plans and exits 0" 0
expect_has "macOS --dry-run names the dmg asset" "Archimedes_${V#v}_universal.dmg"
expect_has "macOS --dry-run shows the ditto it would run" "[dry-run] ditto"
expect_no_mutation "macOS --dry-run mutates nothing"
expect_no_network "macOS --dry-run makes no network request"

# --- 2. Every platform still plans, and none of them sudo. -------------------
run_case x86_64 Linux "dnf" "ARCHIMEDES_VERSION=$V" -- --dry-run
expect_exit "rpm host --dry-run exits 0" 0
expect_has "rpm host --dry-run names the rpm asset" "Archimedes-${V#v}-1.x86_64.rpm"
expect_has "rpm host --dry-run announces the key import" "sudo"
expect_has "rpm host --dry-run announces the fingerprint check" "F3BC616FF837A07568B9AB1742BC78DD4DB3549A"
expect_no_network "rpm host --dry-run makes no network request"

run_case x86_64 Linux "apt-get" "ARCHIMEDES_VERSION=$V" -- --dry-run
expect_exit "deb host --dry-run exits 0" 0
expect_has "deb host --dry-run names the deb asset" "Archimedes_${V#v}_amd64.deb"
expect_has "deb host --dry-run imports no key" "No signing key is needed"
expect_no_network "deb host --dry-run makes no network request"

# The AppImage fallback needs a host with NO package manager at all. Whitelisted
# empty on purpose: on a real Fedora runner the presence of `dnf` would take this
# down the rpm branch and the case would pass for the wrong reason.
run_case x86_64 Linux "" "ARCHIMEDES_VERSION=$V" -- --dry-run
expect_exit "a host with no package manager falls back to the AppImage" 0
expect_has "the fallback installs into ~/.local/bin" ".local/bin"
expect_has "the fallback needs no root" "no root needed"
expect_no_network "the AppImage fallback makes no network request"

# --- 3. The asset/arch mapping refuses rather than guesses. ------------------
# Only x86_64 Linux builds exist. `macos:*` is a wildcard because the dmg IS
# universal, which is exactly why an aarch64 Linux host must be refused loudly
# instead of quietly getting an x86_64 package.
run_case aarch64 Linux "dnf" "ARCHIMEDES_VERSION=$V" -- --dry-run
expect_exit "an aarch64 Linux host is refused, not mis-arched" 1
expect_has "the refusal names the arch" "no rpm build for aarch64"

run_case x86_64 FreeBSD "" "ARCHIMEDES_VERSION=$V" -- --dry-run
expect_exit "an unsupported OS is refused" 1
expect_has "the refusal names the platform" "unsupported platform"

# --- 4. The premise mode runs. ----------------------------------------------
# A `--self-test` that matched zero cases exits 0 just as happily as one that
# passed them, so the case count is asserted from outside the script.
st_out="$("$install_script" --self-test 2>&1)" && st_rc=0 || st_rc=$?
st_ok="$(printf '%s\n' "$st_out" | grep -c '^ok  ' || true)"
if [[ "$st_rc" == 0 && "$st_ok" -ge 8 ]]; then
  pass "install.sh --self-test passes $st_ok cases"
else
  fail "install.sh --self-test (exit $st_rc, $st_ok ok-line(s); wanted exit 0 and >=8)
$st_out"
fi

# --- 5. An unpinned dry-run needs the network, and says so. ------------------
# Not a bug — the asset names carry the version, so there is nothing to print
# without resolving it — but it must be DOCUMENTED rather than surprising, and
# the refusal message has to name the escape hatch.
run_case x86_64 Linux "dnf" -- --dry-run
expect_exit "an unpinned --dry-run fails when the network is refused" 1
expect_has "the message names the ARCHIMEDES_VERSION escape hatch" "ARCHIMEDES_VERSION"

printf '\n'
if (( failures )); then
  printf '%s test(s) FAILED\n' "$failures" >&2
  exit 1
fi
printf 'all install.sh tests passed\n'