# `scripts/fixtures/`

Committed binary fixtures for the shell harnesses. Each entry exists because the
check's input is a **tool's opinion of a real file**, and a text file would only
prove the text file.

## `unsigned-rpm-fixture.rpm`

**7 KB. Unsigned on purpose. Do not sign it.**

`scripts/compose-updater-manifest.test.sh` case 19 pins the composer's
`--require-rpm-payload` gate, which refuses a release whose rpm carries no
OpenPGP signature — the failure that made every in-app rpm update fail on Fedora
45+ (`%_pkgverify_level all` → `rpm -U` → `does not verify: no signature`).

The gate's input is `rpm -qp --qf '%{SIGPGP:pgpsig}'`, so the fixture must be a
real package whose header field is EMPTY. rpm 6 prints the literal `(none)` for
that field on this host; the case accepts both `""` and `(none)` and refuses
anything else, which is the same two-value test the gate itself makes.

Reproduce it (Fedora 45, `rpm` 6.1):

```sh
tmp=$(mktemp -d) && mkdir -p "$tmp"/{BUILD,RPMS,SOURCES,SPECS}
cat > "$tmp/SPECS/fixture.spec" <<'EOF'
Name: archimedes-rpm-fixture-unsigned
Version: 0.0.0
Release: 1
Summary: Test fixture: an rpm with NO OpenPGP signature
License: MIT
BuildArch: x86_64

%description
Committed test fixture. Do not sign it.

%install
mkdir -p %{buildroot}%{_datadir}/archimedes-rpm-fixture-unsigned
echo fixture > %{buildroot}%{_datadir}/archimedes-rpm-fixture-unsigned/payload.txt

%files
%{_datadir}/archimedes-rpm-fixture-unsigned/payload.txt
EOF
rpmbuild --define "_topdir $tmp" --noprep -bb "$tmp/SPECS/fixture.spec"
cp "$tmp"/RPMS/x86_64/archimedes-rpm-fixture-unsigned-0.0.0-1.x86_64.rpm \
   scripts/fixtures/unsigned-rpm-fixture.rpm
rm -rf "$tmp"
```

Verify before committing:

```sh
rpm -qp --qf 'SIGPGP=[%{SIGPGP:pgpsig}]\n' scripts/fixtures/unsigned-rpm-fixture.rpm
```

Must print `SIGPGP=[]` or `SIGPGP=[(none)]`.

**There is deliberately no signed counterpart.** Producing one needs a private
key, and a key in the repository would be a key anyone can sign with — so the
signed path is covered by the skip cases in case 19 plus the manual check in
`docs/agents/releasing.md`'s "Verifying a release by hand", and that gap is
stated in the case's own header rather than papered over.
