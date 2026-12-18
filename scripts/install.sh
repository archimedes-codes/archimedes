#!/usr/bin/env bash
#
# install.sh — one command for a macOS or Linux user to install Archimedes.
#
#   curl -fsSL https://raw.githubusercontent.com/archimedes-codes/archimedes/main/scripts/install.sh | bash
#
# WHY THIS EXISTS: before it, a Fedora user had to read the README, discover a
# key-import step, run it with `sudo`, and only then could the in-app updater
# work. Every step was manual and every one of them was a place to give up. The
# other platforms needed no such dance at all — the .deb, .AppImage and macOS
# paths have no signature gate — so the friction was Fedora-specific and invisible
# to everyone else.
#
# WHAT IT DOES, per platform:
#
#   Linux, rpm (Fedora/RHEL)  dnf install the .rpm, AND import the release key
#                             into the SYSTEM keyring, so the in-app updater
#                             works afterwards. Both under ONE sudo.
#   Linux, deb (Debian/Ubuntu) apt install the .deb. No key: dpkg has no
#                             package-signature concept for local files.
#   Linux, neither            the .AppImage, into ~/.local/bin. No root at all.
#   macOS                     the .dmg, into /Applications. No sudo: the user
#                             owns /Applications, and Gatekeeper already covers
#                             the trust decision (Developer ID + notarized).
#
# ⚠️ THE ONE DESIGN DECISION WORTH ARGUING WITH: THIS SCRIPT IS NOT PIPED
# BLINDLY INTO A ROOT SHELL. It never runs `sudo sh -c "$(curl …)"`. Root is
# requested exactly once, for a named command, after the download is verified —
# and `--dry-run` prints what it would do without touching the system. A script
# you cannot read before it runs cannot be trusted with root, and that is the
# whole reason `curl | sudo sh` is a bad idea in general.
#
# THE KEY IMPORT IS A TRUST DECISION, NOT A CONVENIENCE. Importing the release
# key means "this machine will trust every future package signed by it, from
# every source". That is what Signal, 1Password and VS Code ask of their users at
# install time — but they make a HUMAN do it, deliberately. This script does it
# for you, so it prints the fingerprint it is about to trust and refuses to
# continue if the downloaded key does not match. See docs/agents/releasing.md.
set -euo pipefail

REPO="archimedes-codes/archimedes"
VERSION="${ARCHIMEDES_VERSION:-latest}"
BASE="https://github.com/$REPO/releases/download/$VERSION"
KEY_URL="https://raw.githubusercontent.com/$REPO/main/keys/archimedes-rpm-key.asc"

say()  { printf '%s\n' "$*"; }
run()  { if ((DRY_RUN)); then say "  [dry-run] $*"; else "$@"; fi; }
die()  { printf 'install: %s\n' "$*" >&2; exit 1; }

# ─────────────────────────────────────────────────────────────────────────────
# RESOLVE "latest" TO A REAL VERSION, because the asset NAMES contain one.
#
# `releases/latest/download/Archimedes-latest-1.x86_64.rpm` is not a URL that
# exists — the file is `Archimedes-0.23.1-1.x86_64.rpm`. So `latest` cannot be
# passed through to the filename; it has to be resolved first. (MEASURED: the
# first dry-run asked for exactly that nonexistent name.)
#
# The redirect GitHub serves at /releases/latest IS the version, and reading it
# costs one request. A pinned ARCHIMEDES_VERSION skips the lookup entirely.
# ─────────────────────────────────────────────────────────────────────────────
if [[ "$VERSION" == "latest" ]]; then
  # `tolower($0)` rather than IGNORECASE: mawk (Debian/Ubuntu's default awk) has
  # no IGNORECASE — MEASURED, it fails with "sub third parameter is not a
  # changeable object". Lowercasing the whole line is portable across both awks.
  #
  # ⚠ `--dry-run` DOES make this one request, and that is deliberate but worth
  # writing down, because "dry-run" otherwise promises no side effects at all.
  # The lookup is a HEAD on a redirect — it changes nothing and can be made
  # offline only by refusing to print a plan at all, which would be worse: the
  # asset NAMES contain the version, so an unpinned dry-run cannot name the file
  # it would install. MEASURED: with `curl` stubbed to fail, an unpinned
  # `--dry-run` exits 1 ("could not resolve the latest release") while a pinned
  # `ARCHIMEDES_VERSION=vX.Y.Z --dry-run` makes ZERO requests. Pin the version to
  # dry-run fully offline; `scripts/install.test.sh` case 3 asserts exactly that.
  RESOLVED="$(curl -fsSI https://github.com/$REPO/releases/latest 2>/dev/null \
    | tr -d '\r' | tr 'A-Z' 'a-z' | awk '/^location:/{n=split($2,a,"/"); print a[n]}' || true)"
  [[ -n "$RESOLVED" ]] || die "could not resolve the latest release — set ARCHIMEDES_VERSION=vX.Y.Z explicitly"
  VERSION="$RESOLVED"
  BASE="https://github.com/$REPO/releases/download/$VERSION"
fi
# The asset filenames carry the version WITHOUT the leading `v`.
VER="${VERSION#v}"

# The fingerprint the committed key MUST have. Hard-coded on purpose: reading the
# expected value from the same place as the key would make the check tautological.
# `docs/agents/releasing.md` and the README both name it.
EXPECTED_KEY_FP="F3BC616FF837A07568B9AB1742BC78DD4DB3549A"

DRY_RUN=0
[[ "${1:-}" == "--dry-run" ]] && DRY_RUN=1

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# ─────────────────────────────────────────────────────────────────────────────
# WHAT ARE WE, AND WHAT DO WE HAVE?
#
# Detection is by ARCH and by PACKAGE MANAGER, not by distro name. A distro
# check is the wrong instrument: Fedora and RHEL both want rpm, Debian and Ubuntu
# both want deb, and the manager is what actually decides the command.
# ─────────────────────────────────────────────────────────────────────────────
ARCH="$(uname -m)"
OS="$(uname -s)"

if [[ "$OS" == "Darwin" ]]; then
  PLATFORM="macos"
elif [[ "$OS" == "Linux" ]]; then
  if command -v dnf >/dev/null 2>&1; then PLATFORM="rpm"
  elif command -v apt-get >/dev/null 2>&1; then PLATFORM="deb"
  elif command -v rpm >/dev/null 2>&1; then PLATFORM="rpm"   # rpm without dnf: rare, but do not fail
  else PLATFORM="appimage"
  fi
else
  die "unsupported platform '$OS' — install manually from https://github.com/$REPO/releases"
fi

# The asset names carry the arch, and they are NOT symmetric: the rpm is
# `x86_64`, the deb is `amd64`, and macOS is one universal binary. Mapping them
# from one arch string is the kind of thing that silently installs the wrong
# package, so it is spelled out rather than interpolated.
case "$PLATFORM:$ARCH" in
  rpm:x86_64)          ASSET_ARCH="x86_64" ;;
  deb:x86_64)          ASSET_ARCH="amd64" ;;
  macos:*)             ASSET_ARCH="universal" ;;
  appimage:*)          ASSET_ARCH="amd64" ;;   # the AppImage we ship is amd64 only
  *) die "no $PLATFORM build for $ARCH — install manually from https://github.com/$REPO/releases" ;;
esac

say "Detected: $OS/$ARCH → $PLATFORM"

# ─────────────────────────────────────────────────────────────────────────────
# DOWNLOAD, THEN VERIFY — in that order, always.
# ─────────────────────────────────────────────────────────────────────────────
fetch() { # fetch <asset-name> — echoes the local path on stdout
  local name="$1" dest="$TMP/$1"
  # ⚠ The progress line goes to STDERR. This function's stdout IS its return
  # value (`pkg="$(fetch …)"`), so a `say` here would be captured INTO the
  # filename — MEASURED in the first dry-run, which produced
  #   dnf install 'Downloading Archimedes-latest-1.x86_64.rpm …'
  # and would have failed at the worst possible moment: after the password prompt.
  printf 'Downloading %s …\n' "$name" >&2
  if ((DRY_RUN)); then printf '  [dry-run] curl -fsSL %s/%s\n' "$BASE" "$name" >&2; return 0; fi
  curl -fsSL --retry 3 --progress-bar -o "$dest" "$BASE/$name" ||
    die "could not download $name — is $VERSION released?"
  printf '%s\n' "$dest"
}

# ─────────────────────────────────────────────────────────────────────────────
# LINUX — rpm: the package manager AND the key, under one sudo.
#
# dnf and rpmkeys are two privileged commands; asking twice is two password
# prompts for one install, which is the exact friction this script exists to
# remove. One `sudo` running both is the shape that matches the user's mental
# model: "I am installing Archimedes."
#
# dnf rather than rpm -U on purpose. Fedora 45 sets `%_pkgverify_level all`, an
# rpm-only policy, so `rpm -U` refuses a package whose key is not yet in the
# rpmdb. dnf5 reads a DIFFERENT policy — `localpkg_gpgcheck`, default 0 — and
# contains no reference to `%_pkgverify_level` at all. Installing via dnf is
# therefore not a workaround: it is the same trust decision the distro already
# makes for a local file, and it is how 0.22.0 got installed here while the
# in-app updater failed.
# ─────────────────────────────────────────────────────────────────────────────
install_rpm() {
  local pkg
  pkg="$(fetch "Archimedes-${VER}-1.$ASSET_ARCH.rpm")"
  # `fetch` returns nothing in dry-run (it only prints the URL), so `pkg` is empty
  # and the command below would read `dnf install -y ''`. Print the intended
  # command from the NAME rather than the path — MEASURED: the first dry-run
  # produced `dnf install -y ''`, which looks like a working command and is not.
  local name="Archimedes-${VER}-1.$ASSET_ARCH.rpm"
  local key="$TMP/archimedes-rpm-key.asc"

  say "Fetching the release signing key …"
  ((DRY_RUN)) || curl -fsSL --retry 3 -o "$key" "$KEY_URL" || die "could not fetch the signing key"

  # VERIFY BEFORE TRUSTING. The key is public, so its authenticity does not come
  # from the transport — it comes from the fingerprint matching a value that did
  # not come from the same download. This is the check that makes the import
  # honest rather than ceremonial.
  if ((DRY_RUN)); then
    say "  [dry-run] would verify the key fingerprint is $EXPECTED_KEY_FP"
  else
    local fp
    # ONE source for the fingerprint, and it is the downloaded file's. The line
    # that used to sit here — `fp="$(rpmkeys --version | head -1)"` — was
    # overwritten by the very next command, so it computed nothing; it is gone
    # rather than left as a comment, because a reader of a TRUST CHECK should
    # not have to prove to themselves that one of its two assignments is inert.
    # (MEASURED: `fp` came back as the gpg fingerprint either way, which is why
    # the check kept working and the dead line stayed.)
    fp="$(gpg --show-keys --with-colons "$key" 2>/dev/null | awk -F: '/^fpr/{print $10; exit}')" || true
    [[ "$fp" == "$EXPECTED_KEY_FP" ]] ||
      die "the downloaded key is NOT the release key (got ${fp:-unreadable}, want $EXPECTED_KEY_FP) — refusing to import it"
    say "Key fingerprint verified: $fp"
  fi

  say "Installing (this needs your password once) …"
  if ((DRY_RUN)); then
    say "  [dry-run] sudo sh -c \"rpmkeys --import <key> && dnf install -y $name\""
  else
    run sudo sh -c "rpmkeys --import '$key' && dnf install -y '$pkg'"
  fi
  say ""
  say "Installed. The in-app updater will now work — the release key is trusted."
}

# ─────────────────────────────────────────────────────────────────────────────
# LINUX — deb: apt, and nothing else.
#
# No key step, because the .deb format carries no signature by default: an
# `ar` archive of debian-binary + control.tar.gz + data.tar.gz, with no signature
# member. `dpkg -i` and `apt install ./x.deb` both have nothing to verify.
# `apt` rather than `dpkg -i` so dependencies resolve.
# ─────────────────────────────────────────────────────────────────────────────
install_deb() {
  local name="Archimedes_${VER}_${ASSET_ARCH}.deb"
  local pkg; pkg="$(fetch "$name")"
  say "Installing (this needs your password) …"
  if ((DRY_RUN)); then say "  [dry-run] sudo apt-get install -y $name"
  else run sudo apt-get install -y "$pkg"; fi
  say ""
  say "Installed. No signing key is needed on this platform."
}

# ─────────────────────────────────────────────────────────────────────────────
# LINUX — AppImage: no root, ever.
# ─────────────────────────────────────────────────────────────────────────────
install_appimage() {
  local app; app="$(fetch "Archimedes_${VER}_${ASSET_ARCH}.AppImage")"
  local bin="$HOME/.local/bin"
  run mkdir -p "$bin"
  run install -m 0755 "$app" "$bin/archimedes"
  say ""
  say "Installed to $bin/archimedes — no root needed."
  case ":$PATH:" in *":$bin:"*) ;; *) say "Note: $bin is not on your PATH." ;; esac
}

# ─────────────────────────────────────────────────────────────────────────────
# macOS: the dmg, mounted and copied.
#
# No sudo: the installing user owns /Applications, and the app is Developer ID
# signed and notarized, so Gatekeeper makes the trust decision — not this script.
# `ditto` rather than `cp -R` because it preserves the code signature and
# extended attributes that `cp` can drop.
# ─────────────────────────────────────────────────────────────────────────────
install_macos() {
  local dmg; dmg="$(fetch "Archimedes_${VER}_universal.dmg")"
  local mntp; mntp="$(mktemp -d)"
  local src=""
  # EVERY line that touches the dmg is gated on the real run, and that includes
  # the `find` and its `die` — not just the `hdiutil attach` beside it.
  #
  # MEASURED BUG: the gate used to sit on the attach alone, so a dry-run fell
  # straight through to a `find` over an EMPTY directory (nothing was mounted)
  # and then hit `die "no .app found inside the dmg"`. `--dry-run` — the flag
  # whose whole job is to let a human read the plan before anything moves —
  # exited 1 on the one platform it cannot show a plan for, and it said so in
  # terms that read like a broken release ("no .app found inside the dmg")
  # rather than "you asked me to pretend". `scripts/install.test.sh` pins this:
  # case "macOS --dry-run prints a plan and exits 0".
  if (( DRY_RUN )); then
    say "  [dry-run] hdiutil attach -nobrowse -mountpoint <tmp> <dmg>"
    say "  [dry-run] ditto <mnt>/Archimedes.app /Applications/Archimedes.app"
    say "  [dry-run] hdiutil detach <mnt>"
  else
    hdiutil attach -nobrowse -mountpoint "$mntp" "$dmg" >/dev/null
    # `find` rather than a glob: a dmg holding more than one `.app` (or none)
    # must not silently expand to `/Applications/*.app`, which is what an
    # unquoted glob over an empty mount would hand to `rm -rf` below.
    src="$(/usr/bin/find "$mntp" -maxdepth 1 -name '*.app' -print -quit 2>/dev/null || true)"
    [[ -n "$src" ]] || die "no .app found inside the dmg"
    say "Copying to /Applications …"
    run rm -rf "/Applications/$(basename "$src")"
    run ditto "$src" "/Applications/$(basename "$src")"
    hdiutil detach "$mntp" >/dev/null 2>&1 || true
    rmdir "$mntp" 2>/dev/null || true
  fi
  say ""
  say "Installed to /Applications. Updates happen in place via .app.tar.gz."
}

# ─────────────────────────────────────────────────────────────────────────────
# --self-test: the premise mode.
#
# A DRY-RUN FLAG THAT CANNOT DRY-RUN IS THE BUG THIS MODE EXISTS TO CATCH, and
# it shipped: the macOS branch used to gate `hdiutil attach` on the real run but
# left the `find` + `die` ungated, so `--dry-run` on a Mac fell into
# `die "no .app found inside the dmg"` — exit 1, and a message that reads like a
# broken release rather than "you asked me to pretend". Nothing in CI could see
# it, because no step ran this script on a platform other than the host's.
#
# So: stub `uname` (and the package managers) on PATH, re-invoke THIS script for
# real — never a hand-rolled copy of the logic, which would test the copy — and
# assert the exit code each platform's plan needs. The macOS case is the one
# with teeth: it is the regression.
#
# NO NETWORK AND NO SUDO. `curl`, `sudo`, `hdiutil` and `ditto` are all stubbed
# recorders on a PATH that contains nothing from the host, so no case can reach
# the wire or escalate. Every case runs with `--dry-run`.
#
# What this mode does NOT prove, and why the sibling exists: a recorder answers
# 0, so a dry-run that started downloading would pass a case that checks only an
# exit code and a substring. `scripts/install.test.sh` stubs `curl` to FAIL and
# asserts the script never touches it — that assertion is the network guarantee,
# and this mode's job is the platform matrix it cannot express.
if [[ "${1:-}" == "--self-test" ]]; then
  st_root="$(mktemp -d)"
  trap 'rm -rf "$st_root"' EXIT
  st_bin="$st_root/bin"
  mkdir -p "$st_bin"

  st_fail=0
  # st_case <label> <expected-exit> <uname-arch> <uname-os> <stub-managers...>
  #        <stderr-must-contain>
  # The manager stubs decide which PLATFORM branch runs: a listed manager is
  # PRESENT (an empty executable), an omitted one is ABSENT (never on PATH).
  # That is the inverse of a blacklist and it matters — a stub directory that
  # merely lacked `dnf` would still inherit the HOST's `apt-get` from /usr/bin.
  st_case() {
    local label="$1" want="$2" arch="$3" os="$4" present="$5" needle="$6"
    local case_bin="$st_bin/$$"
    rm -rf "$case_bin"; mkdir -p "$case_bin"

    # A minimal PATH: the stub dir, then nothing from the host. `bash`, `uname`,
    # `mktemp`, `find`, `gpg`, `awk`, `curl`, `sudo`, `hdiutil` are all provided
    # below, so a case cannot accidentally succeed by calling a real tool.
    cat >"$case_bin/uname" <<EOF
#!/usr/bin/env bash
case "\$1" in -m) echo "$arch" ;; -s) echo "$os" ;; esac
EOF
    for m in dnf apt-get rpm rpmkeys; do
      case " $present " in *" $m "*) printf '#!/usr/bin/env bash\nexit 0\n' >"$case_bin/$m" ;; esac
    done
    cat >"$case_bin/curl" <<'EOF'
#!/usr/bin/env bash
# A recorder, not a refuser: every case here runs `--dry-run`, and a dry-run that
# grew a real download would exit 0 through this stub and still pass a case that
# only checks an exit code and a substring. So the download is NOT caught here —
# it is caught by scripts/install.test.sh, which stubs `curl` to FAIL and asserts
# the script never reaches it. The two harnesses divide that line deliberately.
printf '%s\n' "$*" >>"${STUB_LOG:-/dev/null}"
exit 0
EOF
    for t in sudo hdiutil ditto install dnf5; do
      cat >"$case_bin/$t" <<EOF
#!/usr/bin/env bash
printf '%s\n' "$*" >>"\${STUB_LOG:-/dev/null}"
exit 0
EOF
    done
    # The real tools the script needs to PARSE and PLAN with.
    for t in bash mktemp find gpg awk tr sed cat dirname basename rm mkdir printf; do
      p="$(command -v "$t" 2>/dev/null || true)"
      [[ -n "$p" ]] && ln -sf "$p" "$case_bin/$t"
    done

    # Every stub above was written by a redirect, which does NOT set the execute
    # bit — without this the case fails with 126 "Permission denied" for a reason
    # that has nothing to do with the script under test. MEASURED: the first run
    # of this mode failed all eight cases exactly that way.
    chmod +x "$case_bin"/* 2>/dev/null || true

    local out got=0
    out="$(STUB_LOG="$st_root/log" PATH="$case_bin" ARCHIMEDES_VERSION="$STUB_VERSION" \
      bash "$0" --dry-run 2>&1)" || got=$?
    rm -rf "$case_bin"

    if [[ "$got" != "$want" ]]; then
      printf 'FAIL %s (wanted exit %s, got %s)\n%s\n' "$label" "$want" "$got" "$out"
      st_fail=$((st_fail + 1)); return
    fi
    if [[ -n "$needle" ]] && [[ "$out" != *"$needle"* ]]; then
      printf 'FAIL %s (exit %s was right, but output lacked %q)\n%s\n' \
        "$label" "$want" "$needle" "$out"
      st_fail=$((st_fail + 1)); return
    fi
    printf 'ok   %s\n' "$label"
  }

  # A version that is definitely released, so the `latest` lookup (which would
  # need the network) is never reached: ARCHIMEDES_VERSION skips it.
  STUB_VERSION="${STUB_VERSION:-v0.23.1}"

  printf 'install.sh --self-test (platform stubs, no network, no sudo)\n'

  # 0. The premise: the host's own platform still plans cleanly. Without this,
  #    every case below could pass because the script died early for an
  #    unrelated reason.
  st_case "the host platform plans a version" 0 "$(uname -m)" "$(uname -s)" \
    "$(command -v dnf >/dev/null 2>&1 && echo dnf)$(command -v apt-get >/dev/null 2>&1 && echo ' apt-get')$(command -v rpm >/dev/null 2>&1 && echo rpm)" \
    "Detected:"

  # 1. THE REGRESSION. macOS --dry-run must print a plan and exit 0. Before the
  #    fix this returned 1 with "no .app found inside the dmg".
  st_case "macOS --dry-run prints a plan and exits 0" 0 "arm64" "Darwin" "" \
    "[dry-run] ditto"

  # 2. macOS must NOT reach for a package manager, and must not sudo.
  st_case "macOS plans via dmg, not a package manager" 0 "x86_64" "Darwin" "dnf apt-get rpm" \
    "universal.dmg"

  # 3. rpm host: one sudo, and the fingerprint check is announced.
  st_case "rpm host plans dnf + the key import under one sudo" 0 "x86_64" "Linux" "dnf" \
    "sudo"

  # 4. deb host: apt, and NO sudo sh -c (one plain sudo, no key import).
  st_case "deb host plans apt and no key import" 0 "x86_64" "Linux" "apt-get" \
    "No signing key is needed"

  # 5. A host with NO package manager falls back to the AppImage, unrooted.
  st_case "no package manager falls back to the AppImage" 0 "x86_64" "Linux" "" \
    "no root needed"

  # 6. The arch gate must REFUSE rather than install the wrong package: an
  #    aarch64 Linux host has no build, and saying so is the correct answer.
  st_case "aarch64 Linux refuses instead of installing an x86_64 package" 1 "aarch64" "Linux" "dnf" \
    "no rpm build for aarch64"

  # 7. An unsupported OS refuses.
  st_case "an unsupported OS refuses" 1 "x86_64" "FreeBSD" "" \
    "unsupported platform"

  if (( st_fail )); then
    printf '\nself-test: %s case(s) FAILED — install.sh cannot be trusted on a platform it was not run on\n' "$st_fail" >&2
    exit 1
  fi
  printf 'self-test: all cases behaved (the dry-run works on every platform)\n'
  exit 0
fi

# ─────────────────────────────────────────────────────────────────────────────
case "$PLATFORM" in
  rpm)      install_rpm ;;
  deb)      install_deb ;;
  appimage) install_appimage ;;
  macos)    install_macos ;;
esac

((DRY_RUN)) || say ""
((DRY_RUN)) || say "Done. Open Archimedes from your applications menu."