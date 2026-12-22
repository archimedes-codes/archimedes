#!/usr/bin/env bash
# Pin every Actions job to its intended Depot runner and preserve logical OS
# names used by required checks and artifacts. This validates configuration
# only; acquisition of Depot runners is verified by a live workflow run.
set -euo pipefail

repo_root="${ARCHIMEDES_REPO_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"
ci="$repo_root/.github/workflows/ci.yml"
release="$repo_root/.github/workflows/release.yml"

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

check_workflow() {
  local workflow="$1" line value runs_on_count=0
  while IFS= read -r line; do
    [[ "$line" =~ ^[[:space:]]*# ]] && continue
    [[ "$line" =~ ^[[:space:]]*runs-on: ]] || continue
    runs_on_count=$((runs_on_count + 1))
    value="${line#*runs-on:}"
    value="${value%%#*}"
    value="${value#"${value%%[![:space:]]*}"}"
    value="${value%"${value##*[![:space:]]}"}"
    case "$value" in
      '${{ matrix.runner }}'|depot-ubuntu-24.04|depot-ubuntu-24.04-8|depot-windows-2025-8|depot-macos-26) ;;
      *) fail "$workflow: non-Depot or unexpected runner: $value" ;;
    esac
  done < "$workflow"
  (( runs_on_count > 0 )) || fail "$workflow: no runs-on declarations found"
  echo "ok   $workflow: every runs-on declaration uses an approved Depot label"
}

check_matrix() {
  local workflow="$1"
  local os runner count=0
  while IFS=$'\t' read -r os runner; do
    [[ -z "$os" ]] && continue
    count=$((count + 1))
    case "$os" in
      ubuntu-latest) [[ "$runner" == depot-ubuntu-24.04-8 ]] || fail "$workflow: wrong Linux runner" ;;
      windows-latest) [[ "$runner" == depot-windows-2025-8 ]] || fail "$workflow: wrong Windows runner" ;;
      blacksmith-6vcpu-macos-26) [[ "$runner" == depot-macos-26 ]] || fail "$workflow: wrong macOS runner" ;;
      *) fail "$workflow: logical OS name changed: $os" ;;
    esac
  done < <(awk '
    /^[[:space:]]+- os: / {
      if (os != "") print os "\t" runner
      sub(/^[[:space:]]+- os: /, "")
      os=$0; runner=""; next
    }
    /^[[:space:]]+runner: / && os != "" {
      sub(/^[[:space:]]+runner: /, "")
      runner=$0
    }
    END { if (os != "") print os "\t" runner }
  ' "$workflow")
  [[ "$count" == 3 ]] || fail "$workflow: expected three logical OS rows, found $count"
  echo "ok   $workflow: all three logical OS rows map to their Depot runners"
}

check_workflow "$ci"
check_workflow "$release"
check_matrix "$ci"
check_matrix "$release"

for workflow in "$ci" "$release"; do
  [[ $(grep -Fxc '    runs-on: ${{ matrix.runner }}' "$workflow") == 1 ]] || \
    fail "$workflow: matrix job must use matrix.runner, not one static runner"
done
echo "ok   matrix jobs cannot silently collapse to one static runner"

grep -Fq '    name: Lint, test, and build (${{ matrix.os }})' "$ci" || \
  fail "ci.yml: required lint-test-build job name changed"
grep -Fq '          name: vitest-results-${{ matrix.os }}' "$ci" || \
  fail "ci.yml: required vitest artifact name changed"
grep -Fq 'sfx="(${d}{ matrix.os }})"' "$ci" || \
  fail "ci.yml: required-check name guard changed"
if grep -Fq "github.event_name == 'pull_request' && fromJSON" "$ci"; then
  fail "ci.yml: pull requests must not use a Linux-only matrix"
fi
echo "ok   ci.yml: logical OS names and all-platform PR matrix are preserved"

grep -Fq '    name: Build (${{ matrix.os }})' "$release" || \
  fail "release.yml: required build job name changed"
grep -Fq 'args: "--target universal-apple-darwin"' "$release" || \
  fail "release.yml: universal macOS target changed"
echo "ok   release.yml: build names and universal macOS target are preserved"
