#!/usr/bin/env bash
# Keep paid Windows runs on the same event and reviewer policy as macOS.
set -euo pipefail
cd "$(dirname "$0")/../.github/workflows"
grep -Fxq '        os: [ubuntu-latest]' ci.yml
grep -Fxq '    runs-on: depot-windows-2025-4' windows-ci.yml
grep -Fxq '    name: Lint, test, and build (windows-latest)' windows-ci.yml
grep -Fq "'/run-windows'" windows-ci.yml
policy() {
  sed -n '/^on:/,/^jobs:/p; /^    if: >-/,/^      }}/p' "$1"
}
diff -u <(policy macos-ci.yml | sed 's|/run-macos|/run-windows|g') <(policy windows-ci.yml)
echo "Windows uses the macOS paid-run policy"
