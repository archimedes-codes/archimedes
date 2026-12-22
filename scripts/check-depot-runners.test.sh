#!/usr/bin/env bash
# Teeth for check-depot-runners.sh: mutate only temporary workflow fixtures and
# require each prohibited configuration to be refused. Never edits the real tree.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
check="$repo_root/scripts/check-depot-runners.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/.github/workflows"

reset_fixtures() {
  cp "$repo_root/.github/workflows/ci.yml" "$tmp/.github/workflows/ci.yml"
  cp "$repo_root/.github/workflows/release.yml" "$tmp/.github/workflows/release.yml"
}

# awk string operations are portable across GNU/BSD toolchains; unlike
# `sed -i`, this also avoids GNU-only address ranges and BSD's different -i
# argument semantics on macOS.
replace_first() {
  local file="$1" old="$2" new="$3"
  awk -v old="$old" -v new="$new" '
    !done {
      pos = index($0, old)
      if (pos > 0) {
        $0 = substr($0, 1, pos - 1) new substr($0, pos + length(old))
        done = 1
      }
    }
    { print }
  ' "$file" >"$file.tmp"
  mv "$file.tmp" "$file"
}

delete_next_lines() {
  local file="$1" pattern="$2" count="$3"
  awk -v pattern="$pattern" -v count="$count" '
    index($0, pattern) { remaining = count }
    remaining > 0 { remaining--; next }
    { print }
  ' "$file" >"$file.tmp"
  mv "$file.tmp" "$file"
}

run_refused() {
  local name="$1"
  if ARCHIMEDES_REPO_ROOT="$tmp" bash "$check" >"$tmp/out" 2>&1; then
    echo "FAIL $name: invalid workflow configuration passed" >&2
    exit 1
  fi
  echo "ok   $name"
}

reset_fixtures
replace_first "$tmp/.github/workflows/ci.yml" 'runs-on: ${{ matrix.runner }}' 'runs-on: ${{ matrix.os }}'
run_refused "a matrix OS label cannot silently select the runner"

reset_fixtures
replace_first "$tmp/.github/workflows/ci.yml" 'runner: depot-macos-26' 'runner: depot-blacksmith-6vcpu-macos-26'
run_refused "a non-Depot matrix runner is refused by the label mapping"

reset_fixtures
delete_next_lines "$tmp/.github/workflows/ci.yml" '- os: windows-latest' 2
run_refused "the Windows matrix leg cannot be dropped"

reset_fixtures
replace_first "$tmp/.github/workflows/release.yml" 'runs-on: depot-ubuntu-24.04' 'runs-on: ubuntu-latest'
run_refused "a non-Depot release job is refused"

reset_fixtures
replace_first "$tmp/.github/workflows/ci.yml" '- os: depot-macos-26' '- os: blacksmith-6vcpu-macos-26'
run_refused "the logical macOS OS name cannot change the required-check context"

reset_fixtures
replace_first "$tmp/.github/workflows/ci.yml" 'runs-on: ${{ matrix.runner }}' 'runs-on: depot-ubuntu-24.04-8'
run_refused "a matrix job cannot use one static runner for every OS"

reset_fixtures
ARCHIMEDES_REPO_ROOT="$tmp" bash "$check"
echo "ok   unchanged workflows pass"
