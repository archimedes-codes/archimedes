#!/usr/bin/env bash
# Keep paid Windows and macOS runs aligned on event/reviewer policy and
# enforce that both stay scoped to Rust clippy + platform tests (no redundant
# frontend/fmt work that Ubuntu already gates).
set -euo pipefail
cd "$(dirname "$0")/../.github/workflows"

grep -Fxq '        os: [ubuntu-latest]' ci.yml
grep -Fxq '    runs-on: blacksmith-4vcpu-windows-2025' windows-ci.yml
grep -Fxq '    name: Lint, test, and build (windows-latest)' windows-ci.yml
grep -Fxq '    name: Lint, test, and build (macos-latest)' macos-ci.yml
grep -Fq "'/run-windows'" windows-ci.yml
grep -Fq "'/run-macos'" macos-ci.yml

# Both paid workflows must use the platform-scoped test runner rather than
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
  sed -n '/^on:/,/^jobs:/p; /^    if: >-/,/^      }}/p' "$1"
}
diff -u <(policy macos-ci.yml | sed 's|/run-macos|/run-windows|g') <(policy windows-ci.yml)
echo "Windows and macOS paid-run policies and scoping checks passed"
