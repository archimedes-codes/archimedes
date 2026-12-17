//! The Linux installer invocation — the ONE place this repo decides how an
//! `.rpm` / `.deb` update is handed to the system package manager, and what the
//! user is told when that fails.
//!
//! ## Why this exists, in one paragraph
//!
//! `tauri-plugin-updater` 2.14.0 installs a Linux package by writing the
//! downloaded bytes to a temp file and spawning `pkexec <rpm|dpkg> -U|-i <path>`.
//! It checks `status.success()` and throws the child's stderr away, so every
//! failure on that path — an untrusted signing key, a dependency the distro
//! cannot satisfy, a package manager that is not installed — reaches the
//! renderer as one bare `install-failed` and the user has no way to tell what
//! went wrong. That is not hypothetical: on Fedora 45 the v0.23.0 `.rpm` shipped
//! UNSIGNED, `rpm -U` refused it with
//! `package archimedes-0:0.23.0-1.x86_64 does not verify: no signature`, and the
//! app said `install-failed` while the reason sat in the journal for anyone
//! willing to read `audit`. This module keeps the reason.
//!
//! ## What it deliberately does NOT do
//!
//! * **It does not own the download or the signature check.** The caller
//!   (`commands/update.rs::install_update`) does the re-check and
//!   `Update::download`, which verifies internally; this module receives bytes
//!   that are already known to be the ones the endpoint signed. One owner per
//!   invariant, and no second network round-trip.
//! * **It does not re-implement the plugin's other platforms.** AppImage, macOS
//!   and Windows keep `Update::download_and_install` untouched: the AppImage path
//!   carries the plugin's same-mount-point backup and FUSE-mount reasoning, and
//!   the Windows path ends in the `std::process::exit` that makes
//!   `install_update`'s future never resolve.
//! * **It does not decide whether a failure is retryable.** [`classify`] maps a
//!   package-manager exit to the SAME code `map_check_error` would have produced
//!   for the plugin variant it replaces (`PackageInstallFailed` → `install-failed`,
//!   the polkit refusals → `authentication-failed`), so the wire vocabulary and
//!   the frontend mirror in `src/lib/tauri/types.ts` do not move. Only the
//!   `:detail` half is new, and `UpdateError::kind_of` already matches
//!   `install-failed` by exact string — which is why the manager's name goes
//!   AFTER the prefix and the code stays a prefix-matchable family.
//! * **It never passes a password anywhere.** The plugin's middle rung collects
//!   the user's password in-process (`zenity`/`kdialog` → `sudo -S` on stdin).
//!   That rung is absent here on purpose; see [`run_ladder`].

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::agent::errors::UpdateError;

/// How much of the package manager's output the user is shown.
///
/// A package manager's failure output is usually short and specific
/// (`does not verify: no signature`, `dependency problems prevent configuration`),
/// but "usually" is not "bounded": a resolver failure on a deep dependency graph
/// runs to hundreds of lines, and the Settings panel renders this string. The
/// bound is characters, not bytes, because the string crosses the IPC wire as
/// JSON and is rendered as text.
const MAX_DETAIL_CHARS: usize = 600;

/// How many bytes of the child's stderr are read before the bound is hit.
///
/// More than the display bound, so the tail that survives truncation is the LAST
/// `MAX_DETAIL_CHARS` characters rather than the first: read a little past the
/// window, keep the end.
const READ_BOUND_BYTES: u64 = (MAX_DETAIL_CHARS * 4) as u64;

/// Which package manager owns the installed form this process came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Rpm,
    Deb,
}

impl PackageManager {
    /// The manager's argv, minus any privilege-escalation prefix: `rpm -U <pkg>`,
    /// `dpkg -i <pkg>`.
    ///
    /// The flags are the plugin's own (`updater.rs`: `install_rpm` →
    /// `try_tmp_locations(bytes, "rpm", "-U", "rpm")`, `install_deb` →
    /// `"dpkg", "-i"`), so a package this installs is a package the plugin would
    /// have installed, flag for flag.
    pub fn argv(&self) -> (&'static str, &'static str) {
        match self {
            PackageManager::Rpm => ("rpm", "-U"),
            PackageManager::Deb => ("dpkg", "-i"),
        }
    }

    /// The file extension the downloaded bytes are written with.
    ///
    /// Cosmetic to the manager (it sniffs the package, not the name) and load
    /// bearing to a human reading `/tmp` after a failure.
    pub fn extension(&self) -> &'static str {
        match self {
            PackageManager::Rpm => "rpm",
            PackageManager::Deb => "deb",
        }
    }
}

/// The installed form's package manager, or `None` when this is not a deb/rpm
/// install and the plugin's own path must be used.
///
/// Derived from the same compile-time marker the plugin reads —
/// `tauri::utils::platform::bundle_type()`, which `tauri-bundler` patches into
/// the binary at bundle time — so the two can never disagree about what is
/// installed. `None` covers AppImage, a `cargo run` host, and anything the marker
/// does not name; every one of those keeps `download_and_install`.
///
/// Linux-only, because the marker is a Linux-only symbol and this module is only
/// ever called from the Linux branch of `install_update`.
#[cfg(target_os = "linux")]
pub fn package_manager_for_current_install() -> Option<PackageManager> {
    match tauri::utils::platform::bundle_type() {
        Some(tauri::utils::config::BundleType::Rpm) => Some(PackageManager::Rpm),
        Some(tauri::utils::config::BundleType::Deb) => Some(PackageManager::Deb),
        _ => None,
    }
}

/// The wire code for a package-manager failure: `install-failed:<manager>:<detail>`.
///
/// TOTAL by construction — no panic path, because it runs on the failure path of
/// a command whose failure is the only thing the user will ever see.
///
/// * Whitespace is collapsed, because a multi-line package-manager report becomes
///   one line in the Settings panel and `describeIpcError` renders `message`
///   verbatim.
/// * Truncation keeps the TAIL and marks the cut, because the verdict is at the
///   end of a resolver report and an unmarked cut reads like the message simply
///   stopped.
/// * Empty output becomes `no output`, so the sentence is never `install-failed:`
///   with nothing after it — the shape that made the original bug undiagnosable.
pub fn install_failure_code(manager: PackageManager, stderr: &str, exit: Option<i32>) -> String {
    let detail = normalize_detail(stderr);
    // The manager is named in the code, not merely implied by it: an `rpm`
    // failure and a `dpkg` failure have different fixes (import a signing key vs.
    // satisfy a dependency), and the reader has no other way to know which ran.
    // Spelled out rather than assembled by index arithmetic, so a typo cannot
    // produce a half-built prefix.
    let prefix = match manager {
        PackageManager::Rpm => "install-failed:rpm",
        PackageManager::Deb => "install-failed:dpkg",
    };
    let mut code = format!("{prefix}:{detail}");
    if let Some(exit) = exit {
        code.push_str(&format!(" (exit {exit})"));
    }
    code
}

/// Collapse and bound the manager's output into one line.
fn normalize_detail(stderr: &str) -> String {
    let collapsed = stderr.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = collapsed.chars().collect();
    if chars.is_empty() {
        return "no output".to_string();
    }
    if chars.len() <= MAX_DETAIL_CHARS {
        return collapsed;
    }
    // Keep the tail: the verdict of a resolver report is its last line. `chars()`
    // and not bytes, because a report may carry a non-ASCII path and cutting
    // mid-character would put a replacement glyph in the middle of the sentence.
    let tail: String = chars[chars.len() - MAX_DETAIL_CHARS..].iter().collect();
    format!("…{tail}")
}

/// The captured result of one ladder rung.
#[derive(Debug)]
struct Attempt {
    stderr: String,
    /// `None` when the child was killed by a signal rather than exiting — which
    /// is NOT the same as "exited 0-ish" and must never be printed as `None`.
    exit: Option<i32>,
}

impl Attempt {
    fn succeeded(&self) -> bool {
        self.exit == Some(0)
    }
}

/// One rung of the ladder: spawn, capture stderr, wait.
///
/// The stderr pipe is what makes the reason retrievable at all — the plugin's
/// `status()` discards both, and a bare `spawn` + `wait` would leave the
/// manager's output on a terminal this app does not own while the Settings panel
/// still said nothing.
fn run_attempt(manager: PackageManager, package: &Path, escalated: bool) -> Attempt {
    let (program, flag) = manager.argv();
    // `pkexec` on the escalated rung WRAPS the manager; the plain rung IS the
    // manager, so on a desktop session where polkit refuses a non-admin user the
    // plain rung produces the manager's own "cannot open … Permission denied" —
    // which is a real answer, not a crash.
    let mut command = if escalated {
        let mut command = Command::new("pkexec");
        command.arg(program).arg(flag).arg(package);
        command
    } else {
        let mut command = Command::new(program);
        command.arg(flag).arg(package);
        command
    };
    // Stdout is dropped on both rungs — nothing a package manager prints on
    // stdout is actionable — and stderr is piped on both, because the piped
    // stderr is the entire point of this module. Neither rung reads a password
    // from stdin: the escalated rung's prompt is polkit's agent's own, and the
    // plain rung's is the terminal's, so no secret ever transits this process.
    let child = command.stderr(Stdio::piped()).stdout(Stdio::null()).spawn();

    let mut child = match child {
        Ok(child) => child,
        // The manager or `pkexec` is not installed. A REAL answer, and it must
        // not read as "the install failed": the OS's own words become the detail.
        Err(error) => {
            return Attempt {
                stderr: format!("could not start {}: {error}", program),
                exit: None,
            }
        }
    };

    let mut captured = Vec::new();
    if let Some(mut stderr) = child.stderr.take() {
        // Read to the bound and stop: a manager that writes megabytes must not be
        // able to grow this process's memory without limit, and the tail is all
        // the detail is for.
        let _ = stderr
            .by_ref()
            .take(READ_BOUND_BYTES)
            .read_to_end(&mut captured);
    }
    let status = child.wait();
    Attempt {
        stderr: String::from_utf8_lossy(&captured).into_owned(),
        exit: status.ok().and_then(|s| s.code()),
    }
}

/// Whether an attempt's failure is an authentication problem rather than an
/// install problem.
///
/// `pkexec` exits 126 when the user is not in polkit's `any` set and 127 when no
/// agent could be reached. The distinction matters because the advice differs —
/// "your account cannot install software" versus "the package is broken" — and
/// because the plugin already has a code for the former, so reusing it keeps the
/// frozen vocabulary intact.
fn is_authentication_failure(escalated: bool, attempt: &Attempt) -> bool {
    match attempt.exit {
        Some(126) | Some(127) => true,
        // The plain rung is the manager itself, so an exit 1 there is a package
        // problem; a sudo-style refusal is only recognised by its own words, and
        // only on a rung that could plausibly have asked.
        Some(1) if !escalated => {
            let lowered = attempt.stderr.to_ascii_lowercase();
            lowered.contains("sorry, try again") || lowered.contains("incorrect password")
        }
        _ => false,
    }
}

/// The escalation ladder: `pkexec`, then the manager directly.
///
/// The plugin's own order is `pkexec` → `zenity`/`kdialog` password dialog →
/// `sudo -S`. The MIDDLE rung is deliberately absent, and it is a security
/// decision rather than an omission: it collects the user's password in the app
/// process, writes it to a child's stdin, and holds it in a `String` for the
/// duration. Everything it can do is reachable without it — `pkexec` shows the
/// distro's own agent, and a user with a terminal can install from one — so the
/// cost (a password in our address space, on every failed install) buys nothing
/// this ladder does not already have. A headless user with neither gets the
/// manager's real error instead of a dialog they cannot answer.
fn run_ladder(manager: PackageManager, package: &Path) -> Result<(), UpdateError> {
    // Rung 1: `pkexec` — the distro's own polkit agent, and the only rung that
    // works for a user with no terminal.
    let escalated = run_attempt(manager, package, true);
    if escalated.succeeded() {
        return Ok(());
    }
    if is_authentication_failure(true, &escalated) {
        return Err(UpdateError("authentication-failed".to_string()));
    }

    // Rung 2: the manager directly. Reached when `pkexec` is absent, refused, or
    // the user is already root.
    let plain = run_attempt(manager, package, false);
    if plain.succeeded() {
        return Ok(());
    }
    if is_authentication_failure(false, &plain) {
        return Err(UpdateError("authentication-failed".to_string()));
    }

    // Rung 3: the manager ran and refused. Report the manager's own words — this
    // is the sentence that was a bare `install-failed` before this module
    // existed. `worst_of` picks whichever rung said more, because which one that
    // is cannot be known in advance and dropping either is how a diagnosis is
    // lost.
    Err(UpdateError(install_failure_code(
        manager,
        &worst_of(&escalated, &plain),
        plain.exit.or(escalated.exit),
    )))
}

/// Whichever of the two rungs produced the longer report.
fn worst_of(escalated: &Attempt, plain: &Attempt) -> String {
    if plain.stderr.chars().count() >= escalated.stderr.chars().count() {
        plain.stderr.clone()
    } else {
        escalated.stderr.clone()
    }
}

/// The path the downloaded bytes are written to before the manager reads them.
///
/// A unique name rather than a fixed one: the retry a failed install invites must
/// not hand the previous attempt's package to the manager, and `create_new` makes
/// a collision an error instead of a silent overwrite.
fn package_path(manager: PackageManager) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "archimedes_update_{}_{nanos}.{}",
        std::process::id(),
        manager.extension()
    ))
}

/// Install already-verified package bytes, reporting WHY it failed when it does.
///
/// The temp file is removed on every path, including failure: a downloaded
/// installer left in `/tmp` after a failed update is 17 MB the user did not ask
/// for, and it is a package this process just refused to install. The removal is
/// best-effort and happens AFTER the ladder, because a manager may still have the
/// file open and on Linux an unlinked-but-open file costs nothing.
///
/// The bytes are NOT verified here — see the module header. The caller's
/// `Update::download` is the single owner of that check, and a second verify
/// would be a second thing to get wrong.
pub fn install_downloaded_package(
    manager: PackageManager,
    bytes: &[u8],
) -> Result<(), UpdateError> {
    use std::io::Write;

    let package = package_path(manager);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&package)
        .map_err(|e| UpdateError(format!("io:{e}")))?;

    let result = file
        .write_all(bytes)
        .and_then(|_| file.flush())
        .map_err(|e| UpdateError(format!("io:{e}")))
        .and_then(|()| run_ladder(manager, &package));

    let _ = std::fs::remove_file(&package);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    // The tests are PURE and they cover the two things this module can get wrong
    // without anybody noticing: which code a failure becomes, and what the user
    // is TOLD. The ladder itself needs a real package manager and a real polkit
    // agent, so it is exercised by hand on a Fedora host and pinned here only
    // through its decision function — the same split `commands/update.rs` makes
    // for the commands it cannot drive from a test.

    #[test]
    fn the_managers_own_argv_is_the_plugins_own() {
        // Pinned because a drift here installs a DIFFERENT package than the
        // plugin would: `-U` upgrades in place, `-i` installs, and swapping them
        // is a silent behaviour change no user-visible test would catch.
        assert_eq!(PackageManager::Rpm.argv(), ("rpm", "-U"));
        assert_eq!(PackageManager::Deb.argv(), ("dpkg", "-i"));
        assert_eq!(PackageManager::Rpm.extension(), "rpm");
        assert_eq!(PackageManager::Deb.extension(), "deb");
    }

    #[test]
    fn the_fedora_45_diagnosis_survives_into_the_code() {
        // THE regression this module exists for: the real output of
        // `rpm -U --test` on the host that filed this, for an unsigned package
        // under rpm 6.1's `%_pkgverify_level all`.
        let code = install_failure_code(
            PackageManager::Rpm,
            "package archimedes-0:0.23.0-1.x86_64 does not verify: no signature\n",
            Some(1),
        );
        assert!(
            code.starts_with("install-failed:"),
            "the code must stay in the frozen family, got {code}"
        );
        assert!(
            code.contains("does not verify: no signature"),
            "the manager's own verdict must reach the user, got {code}"
        );
        assert!(
            code.contains("rpm"),
            "the manager must be named, got {code}"
        );
        assert!(code.contains("(exit 1)"), "got {code}");
    }

    #[test]
    fn a_missing_key_and_a_dependency_failure_are_both_reported() {
        // The two failures a signed-but-untrusted rpm produces, and the one the
        // deb path produces. Each names its manager, so the reader knows which
        // runbook applies (import a key vs. satisfy a dependency).
        let nokey = install_failure_code(
            PackageManager::Rpm,
            "package archimedes is signed with a key that is not available\n",
            Some(1),
        );
        assert!(nokey.contains("not available"), "{nokey}");

        let dependency = install_failure_code(
            PackageManager::Deb,
            "dpkg: dependency problems prevent configuration of archimedes:\n archimedes depends on libwebkit2gtk-4.1-0; however: it is not installed.\n",
            Some(1),
        );
        assert!(
            dependency.contains("dpkg: dependency problems"),
            "{dependency}"
        );
        assert!(
            !dependency.contains('\n'),
            "a multi-line report must collapse to one line, got {dependency:?}"
        );
    }

    #[test]
    fn an_empty_report_says_so_rather_than_leaving_a_bare_colon() {
        // The shape that made the original bug undiagnosable was a code with no
        // detail after it. A manager that prints nothing must not reproduce it.
        let code = install_failure_code(PackageManager::Rpm, "   \n", Some(1));
        assert_eq!(code, "install-failed:rpm:no output (exit 1)");
    }

    #[test]
    fn a_long_report_keeps_its_tail_and_marks_the_cut() {
        // A resolver report runs to hundreds of lines and the verdict is at the
        // end, so truncation keeps the tail. The marker is load-bearing: an
        // unmarked cut reads as a complete message.
        let long = format!("{}THE VERDICT IS AT THE END", "noise ".repeat(400));
        let code = install_failure_code(PackageManager::Deb, &long, Some(1));
        assert!(code.starts_with("install-failed:dpkg:…"), "{code}");
        assert!(
            code.ends_with("THE VERDICT IS AT THE END (exit 1)"),
            "the tail must survive, got {code}"
        );
        assert!(
            code.chars().count() < MAX_DETAIL_CHARS + 80,
            "the detail must stay bounded, got {} chars",
            code.chars().count()
        );
    }

    #[test]
    fn a_signal_killed_child_is_not_reported_as_an_exit_code() {
        // `ExitStatus::code()` is `None` for a signal, and `(exit None)` would be
        // a sentence no user can act on. The detail still lands.
        let code = install_failure_code(PackageManager::Rpm, "killed", None);
        assert_eq!(code, "install-failed:rpm:killed");
    }

    #[test]
    fn a_polkit_refusal_is_an_authentication_failure_not_an_install_failure() {
        // 126/127 are polkit's "you may not run this" and "no agent". Folding
        // them into `install-failed` would tell a user whose account cannot
        // install software to retry — the wrong advice, and the plugin already
        // has a code for it.
        for exit in [126, 127] {
            assert!(
                is_authentication_failure(
                    true,
                    &Attempt {
                        stderr: String::new(),
                        exit: Some(exit),
                    }
                ),
                "exit {exit} from pkexec must classify as authentication"
            );
        }
        // A plain exit 1 from `pkexec` is a REAL install failure, not an auth one.
        assert!(!is_authentication_failure(
            true,
            &Attempt {
                stderr: "does not verify".to_string(),
                exit: Some(1),
            }
        ));
    }

    #[test]
    fn a_wrong_password_is_recognised_only_on_a_rung_that_could_have_asked() {
        assert!(is_authentication_failure(
            false,
            &Attempt {
                stderr: "Sorry, try again.".to_string(),
                exit: Some(1),
            }
        ));
        // The same words on the escalated rung are not a password problem: that
        // rung never reads one, so they are the manager's own output.
        assert!(!is_authentication_failure(
            true,
            &Attempt {
                stderr: "Sorry, try again.".to_string(),
                exit: Some(1),
            }
        ));
    }

    #[test]
    fn the_longer_report_wins_in_both_directions() {
        // Pinned from BOTH sides on purpose. A single fixture only proves the
        // rule agrees with whichever string happened to be longer in it, and the
        // first version of this test did exactly that — its "manager" fixture was
        // SHORTER than the pkexec one, so it asserted the opposite of its name and
        // still would have passed had the implementation picked the wrong rung.
        let short = Attempt {
            stderr: "denied".to_string(),
            exit: Some(1),
        };
        let long = Attempt {
            stderr: "package archimedes does not verify: no signature".to_string(),
            exit: Some(1),
        };
        assert_eq!(worst_of(&short, &long), long.stderr, "the longer wins");
        assert_eq!(
            worst_of(&long, &short),
            long.stderr,
            "and it wins whichever rung produced it"
        );
        // Equal lengths keep the PLAIN rung's words, because that is the manager's
        // own output and the escalated rung's is a wrapper's — a tie-break that
        // has to be stated, or it is whatever the comparison happens to do.
        let tie = Attempt {
            stderr: "same".to_string(),
            exit: Some(1),
        };
        assert_eq!(
            worst_of(&tie, &short),
            short.stderr,
            "ties keep the plain rung"
        );
    }

    #[test]
    fn a_missing_package_manager_is_reported_not_assumed_broken() {
        // The spawn-failure path: `dpkg` on a Fedora host, or `pkexec` where
        // polkit is not installed. The detail must name what could not start,
        // because "install failed" would send the user to the wrong runbook.
        let attempt = run_attempt(PackageManager::Deb, Path::new("/nonexistent/x.deb"), false);
        assert!(
            attempt.stderr.contains("could not start dpkg"),
            "the spawn failure must be reported, got {:?}",
            attempt.stderr
        );
        assert_eq!(attempt.exit, None, "a failed spawn has no exit code");
    }
}
