#!/usr/bin/env bash
# Keep Windows and macOS CI workflows aligned on triggers, Blacksmith runners,
# and platform-scoped Rust testing (no redundant frontend/fmt work that Ubuntu
# already gates).
set -euo pipefail
cd "$(dirname "$0")/../.github/workflows"

grep -Fxq '        os: [ubuntu-latest]' ci.yml
grep -Fxq '    runs-on: blacksmith-4vcpu-ubuntu-2404' ci.yml
grep -Fxq '    runs-on: blacksmith-4vcpu-windows-2025' windows-ci.yml
grep -Fxq '    runs-on: blacksmith-6vcpu-macos-26' macos-ci.yml
grep -Fxq '    name: Lint, test, and build (windows-latest)' windows-ci.yml
grep -Fxq '    name: Lint, test, and build (macos-latest)' macos-ci.yml

# No Depot or GitHub-hosted runners left in CI or release workflows.
if grep -v '^[[:space:]]*#' ci.yml windows-ci.yml macos-ci.yml release.yml | grep -Eq 'runs-on:.*(depot-|ubuntu-latest)'; then
  echo "FAIL: workflows must use Blacksmith runners" >&2
  exit 1
fi

# Both platform workflows must use the platform-scoped test runner rather than
# running the full workspace suite or redundant frontend/fmt checks.
grep -Fq 'bash scripts/run-platform-tests.sh windows' windows-ci.yml
grep -Fq 'bash scripts/run-platform-tests.sh macos' macos-ci.yml
for wf in windows-ci.yml macos-ci.yml; do
  if grep -v '^[[:space:]]*#' "$wf" | grep -Eq 'pnpm |setup-node|cargo fmt'; then
    echo "FAIL: $wf must not run redundant frontend or cargo fmt steps" >&2
    exit 1
  fi
done

policy() {
  sed -n '/^on:/,/^jobs:/p' "$1"
}
diff -u <(policy macos-ci.yml) <(policy windows-ci.yml)
echo "Windows and macOS Blacksmith CI policies and scoping checks passed"
