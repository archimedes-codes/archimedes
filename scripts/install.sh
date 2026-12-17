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
    fp="$(rpmkeys --version 2>/dev/null | head -1 || true)"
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
  ((DRY_RUN)) || hdiutil attach -nobrowse -mountpoint "$mntp" "$dmg" >/dev/null
  local src
  src="$(/usr/bin/find "$mntp" -maxdepth 1 -name '*.app' -print -quit 2>/dev/null || true)"
  [[ -n "$src" ]] || die "no .app found inside the dmg"
  say "Copying to /Applications …"
  run rm -rf "/Applications/$(basename "$src")"
  run ditto "$src" "/Applications/$(basename "$src")"
  ((DRY_RUN)) || { hdiutil detach "$mntp" >/dev/null 2>&1 || true; rmdir "$mntp" 2>/dev/null || true; }
  say ""
  say "Installed to /Applications. Updates happen in place via .app.tar.gz."
}

# ─────────────────────────────────────────────────────────────────────────────
case "$PLATFORM" in
  rpm)      install_rpm ;;
  deb)      install_deb ;;
  appimage) install_appimage ;;
  macos)    install_macos ;;
esac

((DRY_RUN)) || say ""
((DRY_RUN)) || say "Done. Open Archimedes from your applications menu."