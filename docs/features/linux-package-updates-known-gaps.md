---
status: live
last-verified: 2026-12-17
verified-by: >-
  Written on the branch that landed the fix, 2026-12-17. Everything below was
  MEASURED on a Fedora 45 Workstation host (rpm 6.1.0) rather than reasoned, and
  the instruments are named in place: the journal lines for the failed updater
  transaction, `rpm -qp --qf '%{SIGPGP:pgpsig}'` for the shipped package's empty
  OpenPGP field, `rpm --showrc` for `%_pkgverify_level all`, `rpm --eval
  '%{_keyring}'` / `'%{_keyringpath}'` for the keyring backend, and
  `rpm -U --test` for the refusal itself. Two claims are NOT measured here and
  are labelled as such in the body: whether a SIGNED-but-untrusted rpm produces
  `NOKEY` rather than `no signature` (this host ships no `rpmsign`, so no signed
  test package could be produced — `rpm --addsign` fails with
  `/usr/bin/rpmsign: No such file or directory` on three key types), and whether
  the in-app updater succeeds end to end once the key is imported (needs a
  published signed release). The public key's fingerprint is `gpg
  --show-keys` output, not a transcription.
---

# Linux package updates — known gaps

What the in-app updater can and cannot do on a `.deb` / `.rpm` install, and the
residuals that survived the signing fix. Read this before concluding that a
platform's update path is covered.

## The rpm needed TWO signatures, and only one was wired up

`tauri-plugin-updater` 2.14.0 installs a Linux package by writing the downloaded
bytes to a temp file and spawning `pkexec rpm -U <tmp>/package.rpm` (`.deb`:
`pkexec dpkg -i`). It checks `status.success()` and discards the child's stderr.

Fedora 45 set `%_pkgverify_level` from `digest` to `all` (the *Enforcing
signature checking by default* change), so that command refuses a package whose
header carries no OpenPGP signature. v0.23.0's rpm was unsigned — measured:
`rpm -qp --qf '%{SIGPGP:pgpsig}'` on the published asset prints nothing, and
`rpm -qi archimedes` on the installed package prints `Signature : (none)` — while
the minisign `.sig` beside it was present and verified. The result was a release
that looked complete and installed nowhere on rpm:

```
Dec 17 07:57:05 pkexec[760621]: daniel: Executing command … [COMMAND=/usr/bin/rpm -U /tmp/tauri_rpm_updateyPeYKT/package.rpm]
Dec 17 07:57:05 audit[…] msg='op=update sw="archimedes-0:0.23.0-1.x86_64" … key_enforce=1 gpg_res=0 res=failed'
$ rpm -U --test Archimedes-0.23.0-1.x86_64.rpm
package archimedes-0:0.23.0-1.x86_64 does not verify: no signature
```

**dnf and GNOME Software skip the check for a local file**, which is why the gap
was invisible until an update: the same package installed at 0.22.0 through
`dnf5daemon-server` (`SOFTWARE_UPDATE … op=install … key_enforce=0`).

Both halves are now addressed — `TAURI_SIGNING_RPM_KEY` signs the package at
build time, and `compose-updater-manifest.sh --require-rpm-payload` refuses a
release whose rpm is still unsigned. The ceremony is
`docs/agents/releasing.md`'s "The rpm's OpenPGP signature" section.

## Residuals that are NOT fixed

- **An installed rpm whose key was never imported still cannot self-update.**
  Signing fixes packages built from now on; it does nothing for the 0.22.0 → 0.23.0
  transition on a host that never ran `rpmkeys --import`. Such a host must install
  the next version with `dnf install ./…rpm` once, then update in place. The
  CONCLUSION is sound but its premise shares the unmeasured claim below: what was
  measured here is the UNSIGNED refusal (`no signature`), not the untrusted-key
  refusal, so "cannot self-update" is inferred from rpm's documented verification
  policy rather than observed on a signed-but-untrusted package.
- **`NOKEY` versus `no signature` is UNMEASURED on this host.** rpm 6's manual
  names `NOKEY` ("the public key is not available") as a distinct per-verifiable
  result, and the audit line's `gpg_res=0` is consistent with it, but no signed
  test package could be produced here (`rpm-sign` is not installed and
  `rpm --addsign` needs `/usr/bin/rpmsign`). The fix's advice does not depend on
  which string appears — both mean "import the key" — but do not quote the
  `NOKEY` spelling as verified until someone with `rpm-sign` runs
  `rpm -Kv` on a signed package.
- **The `.deb` path has never been exercised end to end from this tree.** It uses
  the same new code (`src-tauri/src/commands/update_install.rs`) with `dpkg -i`,
  and the unit tests pin the code shape, but no Debian host was available to run
  a real update on.
- **Two plugin behaviours the new path does not reproduce, both deliberate.**
  (1) The plugin's `install_deb` / `install_rpm` sniff the payload with
  `infer::archive::is_deb` / `is_rpm` and refuse a non-package with
  `invalid-update-format` BEFORE spawning anything; the new path writes the bytes
  it was given and lets the manager complain, so a corrupt payload now surfaces as
  `install-failed:<manager>:…` instead. The bytes are already signature-verified by
  `Update::download`, so this is a code change on a path that cannot be reached by
  a bad payload — only by a corrupted one that still verifies, which is not a state
  the minisign check permits. (2) The plugin tries `temp_dir()`, then
  `dirs::cache_dir`, then the app's own directory before giving up with
  `temp-dir-not-found`; the new path uses `tempfile`'s default alone, so an
  unwritable `/tmp` reports `io:…` where it used to fall through. Neither was
  restored: (1) would reintroduce a second format check the signature already
  covers, and (2) is a fallback for a condition the error already names.
- **The plugin's middle privilege rung is deliberately absent.** `tauri-plugin-updater`
  tries `zenity` / `kdialog` for a password dialog and pipes it to `sudo -S` on
  stdin; that rung collects the user's password in the app process. The repo's
  ladder is `pkexec` then the manager directly, so a headless user with no
  polkit agent and no terminal gets the manager's error rather than a dialog they
  cannot answer. That is a deliberate trade, recorded here so nobody "restores
  parity" with the plugin by accident.
- **rpm metadata is capped by the bundler, not by the format.** At the pinned CLI
  (2.12.2) `tauri-bundler`'s rpm module reaches `Name`, `Version`, `Release`,
  `Epoch`, `Summary` (`shortDescription`), `Description` (`longDescription`),
  `URL` (`homepage`), `License`, the dependency lists and the file map — and
  `RpmConfig` is `additionalProperties: false`, so anything else is a hard config
  error. **`Vendor` / `Packager` and an rpm-level icon tag are NOT reachable**;
  the icon and the `.desktop` entry come from `bundle.icon` + `category` into
  `/usr/share/icons/hicolor/...` and `/usr/share/applications/`, which is why the
  app already shows a logo in the app grid. Adding the unreachable tags means a
  bundler fork or an upstream PR.
