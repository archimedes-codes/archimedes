#!/usr/bin/env bash
# Fixture harness for scripts/run-platform-tests.sh.
# Verifies both the script's own invariants and that every configured
# integration test target exists on disk in its package.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SCRIPT="$ROOT/scripts/run-platform-tests.sh"

# 1. Built-in premise proof (dead filter, zero-passed, test failure, CRLF, invalid OS).
bash "$SCRIPT" --self-test

# 2. Every configured integration test target must exist as a file on disk.
pkg_dir() {
  case "$1" in
    archimedes) echo "$ROOT/src-tauri" ;;
    *) echo "$ROOT/crates/$1" ;;
  esac
}

for platform in windows macos; do
  specs="$(bash "$SCRIPT" --list "$platform")"
  if [[ -z "$specs" ]]; then
    echo "FAIL: --list $platform returned empty output" >&2
    exit 1
  fi

  while IFS=$'\t' read -r kind pkg items; do
    dir="$(pkg_dir "$pkg")"
    if [[ ! -f "$dir/Cargo.toml" ]]; then
      echo "FAIL: package '$pkg' for $platform not found at $dir/Cargo.toml" >&2
      exit 1
    fi
    if [[ "$kind" == "integration" ]]; then
      for target in $items; do
        if [[ ! -f "$dir/tests/$target.rs" ]]; then
          echo "FAIL: integration test '$target' for $platform ($pkg) missing at $dir/tests/$target.rs" >&2
          exit 1
        fi
      done
    fi
  done <<< "$specs"
done

# 3. macOS must keep `test_support::` so the CI data-dir redirect and temp-dir
#    census premise tests always execute on macOS runners.
if ! bash "$SCRIPT" --list macos | grep -Fq 'test_support::'; then
  echo "FAIL: macos lib specs must include test_support:: for CI guard premise tests" >&2
  exit 1
fi

# 4. Windows must keep `childproc_census` (its only process-leak guard).
if ! bash "$SCRIPT" --list windows | grep -Fq 'childproc_census'; then
  echo "FAIL: windows integration specs must include childproc_census" >&2
  exit 1
fi

echo "run-platform-tests.test.sh: all checks passed"
