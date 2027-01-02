#!/usr/bin/env bash
#
# Run only the platform-specific and OS-sensitive Rust tests on paid Windows
# and macOS CI runners, while Ubuntu (`ci.yml`) continues to run the full
# workspace test suite + frontend tests.
#
# Usage:
#   bash scripts/run-platform-tests.sh windows
#   bash scripts/run-platform-tests.sh macos
#   bash scripts/run-platform-tests.sh --list windows|macos
#   bash scripts/run-platform-tests.sh --self-test
#
# Design invariants:
#   1. Zero silent vacuity: before running a package's `--lib` filters, every
#      individual filter is checked against `cargo test --lib -- --list`. If a
#      module is renamed and any filter matches 0 tests, this script exits 1
#      naming the dead filter rather than passing with `0 passed; filtered out`.
#   2. Non-zero pass verification: every `cargo test` invocation must exit 0
#      AND report at least one `passed` test in its `test result:` summary.
#   3. Minimum compile/link surface: only the packages and integration `--test`
#      targets that exercise platform-specific or OS-sensitive behavior are
#      compiled and linked here. Full workspace type-checking and linting on
#      every platform is still enforced by `cargo clippy --all-targets`.
#   4. Windows CRLF safety: all `cargo test` stdout parsing strips `\r` so
#      MSVC / Git Bash line endings never break filter or summary checks.

set -euo pipefail

CARGO_BIN="${CARGO_BIN:-cargo}"

# ── Platform test selection tables ────────────────────────────────────────────
# Each entry in `*_LIB_SPECS` has the form:
#   "<package>|<filter1> <filter2> ..."
# Each entry in `*_INTEGRATION_SPECS` has the form:
#   "<package>|<test_target1> <test_target2> ..."
#
# Selection criteria:
#   - Every test gated with `#[cfg(windows)]` / `#[cfg(target_os = "macos")]`
#     or `#[cfg(not(target_os = "linux"))]` / `cfg!(windows)` / `cfg!(target_os = "macos")`.
#   - Core OS-primitive modules (process trees, filesystem boundaries, path
#     canonicalization, credential keyring, LAN interface discovery, shell exec,
#     git worktree, and macOS CI redirect/census premise tests).

WINDOWS_LIB_SPECS=(
  "archimedes-codes-harness-core|provider_auth::gcloud:: provider_auth::store::"
  "archimedes-codes-harness-coding|boundary:: childproc:: fs_backend:: skills:: agents:: hostenv:: tools::exec::tests::bash:: tools::exec::tests::fs_tools:: tools::exec::tests::read_windows:: tools::exec::tests::receipts:: tools::exec::tests::skills::"
  "archimedes-codes-harness-worker|harness::r#loop::tools:: harness::r#loop::tests::policy_gate::"
  "archimedes|open:: lever::remote::lan_addrs:: lever::vault_keyring:: commands::autostart_launch:: commands::tray:: commands::update:: commands::worktree:: commands::workflow_files:: commands::files::tests:: commands::skill_remotes::tests:: commands::settings::tests:: attention::sound:: agent::session::tests::chat_isolation:: agent::web::render::"
)

WINDOWS_INTEGRATION_SPECS=(
  "archimedes-codes-harness-worker|execution_cwd execution_cwd_dispatch"
  "archimedes|childproc_census fs_backend skills skill_tools_boundary webview_key_focus"
)

MACOS_LIB_SPECS=(
  "archimedes-codes-harness-core|provider_auth::gcloud:: provider_auth::store::"
  "archimedes-codes-harness-coding|boundary:: childproc:: fs_backend:: key_helper_runner:: interactive::sudo_exec:: hostenv::"
  "archimedes-codes-harness-worker|harness::r#loop::tests::policy_gate::"
  "archimedes|test_support:: open:: lever::vault_keyring:: commands::window_state:: commands::autostart_launch:: commands::tray:: commands::update:: commands::settings::tests:: attention::sound:: agent::web::render::"
)

MACOS_INTEGRATION_SPECS=(
  "archimedes-codes-harness-worker|execution_cwd execution_cwd_dispatch"
  "archimedes|childproc_census fs_backend provider_headers"
)

usage() {
  cat >&2 <<'EOF'
Usage:
  run-platform-tests.sh windows
  run-platform-tests.sh macos
  run-platform-tests.sh --list windows|macos
  run-platform-tests.sh --self-test
EOF
}

# Print the configured specs for a platform (used for auditing and tests).
print_specs() {
  local platform="$1"
  load_platform_specs "$platform"

  local spec pkg items
  for spec in "${PLATFORM_LIB_SPECS[@]}"; do
    pkg="${spec%%|*}"
    items="${spec#*|}"
    printf 'lib\t%s\t%s\n' "$pkg" "$items"
  done
  for spec in "${PLATFORM_INT_SPECS[@]}"; do
    pkg="${spec%%|*}"
    items="${spec#*|}"
    printf 'integration\t%s\t%s\n' "$pkg" "$items"
  done
}

# Populates global arrays PLATFORM_LIB_SPECS and PLATFORM_INT_SPECS.
# Avoids `local -n` namerefs so this runs on macOS's stock Bash 3.2.
load_platform_specs() {
  local platform="$1"
  case "$platform" in
    windows)
      PLATFORM_LIB_SPECS=("${WINDOWS_LIB_SPECS[@]}")
      PLATFORM_INT_SPECS=("${WINDOWS_INTEGRATION_SPECS[@]}")
      ;;
    macos)
      PLATFORM_LIB_SPECS=("${MACOS_LIB_SPECS[@]}")
      PLATFORM_INT_SPECS=("${MACOS_INTEGRATION_SPECS[@]}")
      ;;
    *)
      echo "ERROR: unsupported platform '$platform' (expected 'windows' or 'macos')" >&2
      usage
      return 2
      ;;
  esac
}

# Sum the `N passed` counts across all `test result:` lines in a log file.
# Returns 1 if no `test result:` line was found or if total passed == 0.
verify_nonzero_passed() {
  local label="$1"
  local log_file="$2"
  local total_passed=0
  local result_lines=0
  local line count

  while IFS= read -r line; do
    if [[ "$line" =~ test\ result:\ ok\.\ ([0-9]+)\ passed\; ]]; then
      count="${BASH_REMATCH[1]}"
      total_passed=$((total_passed + count))
      result_lines=$((result_lines + 1))
    fi
  done < <(tr -d '\r' < "$log_file")

  if [[ "$result_lines" -eq 0 ]]; then
    echo "ERROR: $label produced no 'test result: ok.' summary line" >&2
    return 1
  fi
  if [[ "$total_passed" -eq 0 ]]; then
    echo "ERROR: $label ran 0 passing tests (silent vacuity guard)" >&2
    return 1
  fi
  echo "OK: $label — $total_passed passed"
}

run_lib_group() {
  local pkg="$1"
  local filters_str="$2"
  local -a filters=()
  read -r -a filters <<< "$filters_str"

  local list_file clean_list_file run_file
  list_file="$(mktemp)"
  clean_list_file="$(mktemp)"
  run_file="$(mktemp)"
  # shellcheck disable=SC2064
  trap "rm -f '$list_file' '$clean_list_file' '$run_file'" RETURN

  echo "==> Listing lib tests for $pkg"
  "$CARGO_BIN" test -p "$pkg" --lib -- --list > "$list_file" || return 1

  tr -d '\r' < "$list_file" | grep ': test$' > "$clean_list_file" || true

  local f dead=0
  for f in "${filters[@]}"; do
    if ! grep -Fq "$f" "$clean_list_file"; then
      echo "ERROR: filter '$f' matched 0 tests in package '$pkg' (--lib)" >&2
      dead=1
    fi
  done
  if [[ "$dead" -ne 0 ]]; then
    return 1
  fi

  echo "==> Running scoped lib tests for $pkg (${#filters[@]} filters)"
  "$CARGO_BIN" test -p "$pkg" --lib -- "${filters[@]}" | tee "$run_file" || return 1
  verify_nonzero_passed "$pkg (--lib)" "$run_file" || return 1
}

run_integration_group() {
  local pkg="$1"
  local targets_str="$2"
  local -a targets=()
  read -r -a targets <<< "$targets_str"

  local -a cargo_args=(-p "$pkg")
  local t
  for t in "${targets[@]}"; do
    cargo_args+=(--test "$t")
  done

  local run_file
  run_file="$(mktemp)"
  # shellcheck disable=SC2064
  trap "rm -f '$run_file'" RETURN

  echo "==> Running integration tests for $pkg: ${targets[*]}"
  "$CARGO_BIN" test "${cargo_args[@]}" | tee "$run_file" || return 1
  verify_nonzero_passed "$pkg (integration: ${targets[*]})" "$run_file" || return 1
}

run_platform() {
  local platform="$1"
  load_platform_specs "$platform"

  # On Git Bash / MSYS2 on Windows, `/usr/bin` (GNU coreutils, including GNU
  # `timeout.exe`) is prepended ahead of `C:\Windows\System32`. Ensure System32
  # comes first so `cmd.exe` tests resolve Windows' native `timeout.exe`.
  if [[ "$platform" == "windows" ]] && [[ -d "/c/Windows/System32" ]]; then
    export PATH="/c/Windows/System32:$PATH"
  fi

  # `cargo test --lib` and `--test <name>` do not build `[[bin]]` test fixtures
  # in other or feature-gated targets, so build the test doubles up front.
  echo "==> Building test fixture binaries (fake_mcp_stdio, fake_worker, fake_worker_core)"
  "$CARGO_BIN" build -p archimedes --features test-doubles --bin fake_mcp_stdio --bin fake_worker || return 1
  "$CARGO_BIN" build -p archimedes-codes-harness-worker --features test-doubles --bin fake_worker_core || return 1

  local spec pkg items
  for spec in "${PLATFORM_LIB_SPECS[@]}"; do
    pkg="${spec%%|*}"
    items="${spec#*|}"
    run_lib_group "$pkg" "$items" || return 1
  done

  for spec in "${PLATFORM_INT_SPECS[@]}"; do
    pkg="${spec%%|*}"
    items="${spec#*|}"
    run_integration_group "$pkg" "$items" || return 1
  done

  echo "==> All $platform platform tests passed."
}

# Premise proof: verify the runner fails on dead filters, zero-pass runs,
# failing tests, and unknown platforms using a stub cargo binary.
self_test() {
  local tmp
  tmp="$(mktemp -d)"
  # shellcheck disable=SC2064
  trap "rm -rf '$tmp'" RETURN

  local stub="$tmp/fake-cargo"
  cat > "$stub" <<'STUBEOF'
#!/usr/bin/env bash
set -euo pipefail
mode="${FAKE_CARGO_MODE:-ok}"
# Fixture binary pre-build step (`cargo build ...`)
if [[ "${1:-}" == "build" ]]; then
  exit 0
fi
# Detect --list invocations
for arg in "$@"; do
  if [[ "$arg" == "--list" ]]; then
    if [[ "$mode" == "dead-filter" ]]; then
      printf 'some::other_test: test\r\n'
      exit 0
    fi
    # Emit one test per known filter so happy-path and zero-pass modes pass listing.
    for filter in \
      provider_auth::gcloud:: provider_auth::store:: \
      boundary:: childproc:: fs_backend:: skills:: agents:: hostenv:: \
      key_helper_runner:: interactive::sudo_exec:: \
      tools::exec::tests::bash:: tools::exec::tests::fs_tools:: \
      tools::exec::tests::read_windows:: tools::exec::tests::receipts:: \
      tools::exec::tests::skills:: \
      harness::r#loop::tools:: harness::r#loop::tests::policy_gate:: \
      test_support:: open:: lever::remote::lan_addrs:: lever::vault_keyring:: \
      commands::window_state:: commands::autostart_launch:: \
      commands::tray:: commands::update:: commands::worktree:: \
      commands::workflow_files:: commands::files::tests:: \
      commands::skill_remotes::tests:: commands::settings::tests:: \
      attention::sound:: agent::session::tests::chat_isolation:: \
      agent::web::render::; do
      printf '%smatched_test: test\r\n' "$filter"
    done
    exit 0
  fi
done

case "$mode" in
  ok)
    printf 'test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\r\n'
    exit 0
    ;;
  zero-passed)
    printf 'test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 10 filtered out; finished in 0.00s\r\n'
    exit 0
    ;;
  fail)
    printf 'test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\r\n'
    exit 101
    ;;
  *)
    echo "unexpected FAKE_CARGO_MODE=$mode" >&2
    exit 99
    ;;
esac
STUBEOF
  chmod +x "$stub"

  # 1. Happy path (both platforms, with CRLF output)
  CARGO_BIN="$stub" FAKE_CARGO_MODE=ok bash "$0" windows >/dev/null
  CARGO_BIN="$stub" FAKE_CARGO_MODE=ok bash "$0" macos >/dev/null

  # 2. Dead filter must fail loudly
  if CARGO_BIN="$stub" FAKE_CARGO_MODE=dead-filter bash "$0" windows >/dev/null 2>&1; then
    echo "SELF-TEST FAILED: dead-filter mode unexpectedly exited 0" >&2
    return 1
  fi

  # 3. Zero-passed summary must fail loudly
  if CARGO_BIN="$stub" FAKE_CARGO_MODE=zero-passed bash "$0" macos >/dev/null 2>&1; then
    echo "SELF-TEST FAILED: zero-passed mode unexpectedly exited 0" >&2
    return 1
  fi

  # 4. Failing test must propagate non-zero exit
  if CARGO_BIN="$stub" FAKE_CARGO_MODE=fail bash "$0" windows >/dev/null 2>&1; then
    echo "SELF-TEST FAILED: fail mode unexpectedly exited 0" >&2
    return 1
  fi

  # 5. Unknown platform must fail with exit 2
  local rc=0
  (bash "$0" linux >/dev/null 2>&1) || rc=$?
  if [[ "$rc" -ne 2 ]]; then
    echo "SELF-TEST FAILED: unknown platform exited $rc (expected 2)" >&2
    return 1
  fi

  echo "run-platform-tests.sh --self-test: all 5 cases passed"
}

main() {
  if [[ $# -eq 0 ]]; then
    usage
    exit 2
  fi

  case "$1" in
    --self-test)
      self_test
      ;;
    --list)
      if [[ $# -ne 2 ]]; then
        usage
        exit 2
      fi
      print_specs "$2"
      ;;
    -h|--help)
      usage
      ;;
    *)
      if [[ $# -ne 1 ]]; then
        usage
        exit 2
      fi
      run_platform "$1"
      ;;
  esac
}

main "$@"
