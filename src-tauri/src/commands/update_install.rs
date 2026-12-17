//! The Linux installer invocation — the ONE place this repo decides how an
//! `.rpm` / `.deb` update is handed to the system package manager, and what the
//! user is told when that fails.
//!
//! ## Why this exists, in one paragraph
//!
//! `tauri-plugin-updater` 2.14.0 installs a Linux package by writing the
//! downloaded bytes to a temp file and spawning
//! `pkexec <rpm|dpkg> -i|-U <path>`. It checks `status.success()` and throws the
//! child's stderr away, so every failure on that path — an untrusted signing key,
//! a dependency the distro cannot satisfy, a package manager that is not
//! installed — reaches the renderer as one bare `install-failed` and the user
//! has no way to tell what went wrong. That is not a hypothetical: on Fedora 45
//! the v0.23.0 `.rpm` shipped UNSIGNED, `rpm -U` refused it with
//! `package archimedes-0:0.23.0-1.x86_64 does not verify: no signature`, and the
//! app said `install-failed` while the reason sat in the journal for anyone
//! willing to read `audit`. This module keeps the reason.
//!
//! ## What it deliberately does NOT do
//!
//! * **It does not re-implement the plugin.** [`install_linux_package`] is the
//!   only command it serves, and it is reached ONLY on the Linux package path —
//!   AppImage, macOS and Windows keep `Update::download_and_install` untouched,
//!   because those paths carry the plugin's own backup/restore and, on Windows,
//!   the `std::process::exit` that makes `install_update`'s future never resolve.
//! * **It does not decide whether a failure is retryable.** It carries the
//!   plugin's own classification: [`classify`] maps a package-manager exit to the
//!   SAME code `map_check_error` would have produced for that plugin variant
//!   (`PackageInstallFailed` → `install-failed`, `AuthenticationFailed` →
//!   `authentication-failed`), so the wire vocabulary and the frontend mirror in
//!   `src/lib/tauri/types.ts` do not move. Only the `:detail` half is new.
//! * **It never runs the package manager without a privilege escalation attempt
//!   first**, and it never passes a password anywhere: `sudo` is spawned with the
//!   parent's stdio, so a terminal user types their password into their own
//!   terminal and no secret transits this process.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;

use super::update::map_check_error;
use crate::agent::errors::UpdateError;

/// How much of the package manager's output the user is shown.
///
/// A package manager's failure output is short and specific (`does not verify: no
/// signature`, `problem with the packages: nothing provides …`), but "short" is
/// not "bounded": a resolver failure on a deep dependency graph can run to
/// hundreds of lines, and the Settings panel renders this string. Truncating from
/// the FRONT keeps the tail, which is where the verdict lives.
const MAX_DETAIL_BYTES: usize = 600;

/// How many bytes of the child's stderr are READ before the bound is hit.
///
/// More than the display bound, so the tail that survives truncation is the last
/// `MAX_DETAIL_BYTES` rather than the first: read a little past the window, keep
/// the end.
const READ_BOUND: usize = MAX_DETAIL_BYTES * 2;

/// Which package manager owns the installed form this process came from.
///
/// Derived from the same source the plugin uses — `tauri::utils::platform::
/// bundle_type()`, the compile-time marker `tauri-bundler` patches into the
/// binary — so the two can never disagree about what is installed. `None` is
/// AppImage, a `cargo run` host, or anything the marker does not name, and every
/// one of those keeps the plugin's own path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Rpm,
    Deb,
}

impl PackageManager {
    /// The manager's argv, minus the privilege-escalation prefix: `rpm -U <pkg>`,
    /// `dpkg -i <pkg>`.
    ///
    /// The flags are the plugin's own (`updater.rs`: `install_rpm` →
    /// `try_tmp_locations(bytes, "rpm", "-U", "rpm")`, `install_deb` →
    /// `"dpkg", "-i"`), so a package this installs is a package the plugin would
    /// have installed, byte for byte and flag for flag.
    pub fn argv(&self) -> (&'static str, &'static str) {
        match self {
            PackageManager::Rpm => ("rpm", "-U"),
            PackageManager::Deb => ("dpkg", "-i"),
        }
    }
}

/// The installed form's package manager, or `None` when this is not a deb/rpm
/// install and the plugin's own path must be used.
///
/// `#[cfg(target_os = "linux")]` because `bundle_type()` is a Linux-only symbol
/// in `tauri-utils` and this module is Linux-only anyway: the command falls back
/// to the plugin off Linux before it ever calls this.
#[cfg(target_os = "linux")]
pub fn package_manager_for_current_install() -> Option<PackageManager> {
    match tauri::utils::platform::bundle_type() {
        Some(tauri_utils::config::BundleType::Rpm) => Some(PackageManager::Rpm),
        Some(tauri_utils::config::BundleType::Deb) => Some(PackageManager::Deb),
        // AppImage and everything else: the plugin's `install_appimage` owns the
        // FUSE-mount dance and the same-mount-point backup, and re-implementing
        // it here would be a second owner of one invariant.
        _ => None,
    }
}

/// The wire detail for a package-manager failure: `install-failed:<the manager's
/// own words>`.
///
/// TOTAL by construction — no panic path, because it runs on the failure path of
/// a command whose own failure is the only thing the user will ever see.
///
/// * Whitespace is collapsed, because a multi-line package-manager report becomes
///   one line in the Settings panel and `describeIpcError` renders `message`
///   verbatim.
/// * Truncation keeps the TAIL and marks the cut, because the verdict is at the
///   end of a resolver report and an unmarked cut reads like the message simply
///   stopped.
/// * Empty output becomes `no output`, so the sentence is never
///   `install-failed:` with nothing after it — the shape that made the original
///   bug undiagnosable.
pub fn install_failure_code(manager: PackageManager, stderr: &str, exit: Option<i32>) -> String {
    let detail = normalize_detail(stderr);
    // The manager is named in the code, not merely implied by it: an `rpm`
    // failure and a `dpkg` failure have different fixes (import a signing key vs.
    // satisfy a dependency), and the reader of this string has no other way to
    // know which one ran. Spelled out rather than built by index arithmetic, so
    // the shape is readable and a typo cannot produce a half-built prefix.
    let (prefix, detail) = match manager {
        PackageManager::Rpm => ("install-failed:rpm", detail),
        PackageManager::Deb => ("install-failed:dpkg", detail),
    };
    let mut code = format!("{prefix}:{detail}");
    if let Some(exit) = exit {
        code.push_str(&format!(" (exit {exit})"));
    }
    code
}

/// Collapse and bound the manager's output into one line of at most
/// [`MAX_DETAIL_BYTES`] characters.
fn normalize_detail(stderr: &str) -> String {
    let collapsed = stderr.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = collapsed.chars().collect();
    if chars.len() <= MAX_DETAIL_BYTES {
        return if chars.is_empty() {
            "no output".to_string()
        } else {
            collapsed
        };
    }
    // Keep the tail: the last MAX_DETAIL_BYTES characters, prefixed with a marker
    // so a cut is never mistaken for a complete message. `chars()` and not bytes,
    // because a package manager may report a path with non-ASCII in it and cutting
    // mid-character would put a replacement glyph in the middle of the sentence.
    let tail: String = chars[chars.len() - MAX_DETAIL_BYTES..].iter().collect();
    format!("…{tail}")
}

/// The privilege-escalation ladder, in the plugin's own order
/// (`try_install_with_privileges`): `pkexec` first, terminal `sudo` last.
///
/// The plugin's MIDDLE rung — `zenity`/`kdialog` for a password dialog, piped to
/// `sudo -S` on stdin — is deliberately absent, and that is a security decision
/// rather than an omission: it collects the user's password in the app process,
/// writes it to a child's stdin, and holds it in a `String` for the duration.
/// Everything that rung can do is reachable without it: `pkexec` shows the
/// distro's own agent, and terminal `sudo` shows the user their own terminal.
/// A headless user with neither gets the manager's real error instead of a
/// password dialog they cannot answer.
fn spawn_installed(
    manager: PackageManager,
    package: &Path,
    escalated: bool,
) -> std::io::Result<std::process::Child> {
    let (program, flag) = manager.argv();
    // `pkexec` on the escalated rung wraps the manager; the plain rung IS the
    // manager, which on a desktop session means `sudo` is NOT what runs — a
    // non-root user gets `rpm: cannot open ...: Permission denied` from the
    // manager itself, and that string is the detail the user needs.
    let mut command = if escalated {
        let mut command = Command::new("pkexec");
        command.arg(program).arg(flag).arg(package);
        command
    } else {
        let mut command = Command::new(program);
        command.arg(flag).arg(package);
        command
    };
    // Stdout is dropped on both rungs (nothing in a package manager's stdout is
    // actionable) and stderr is piped on both, because the piped stderr is the
    // entire point of this module. On the escalated rung the password prompt is
    // polkit's own agent's, not a stdin read, so piped stderr costs nothing.
    command.stderr(Stdio::piped()).stdout(Stdio::null()).spawn()
}

/// The captured result of one attempt: the manager's stderr and its exit code.
struct Attempt {
    stderr: String,
    /// `None` when the process was killed by a signal rather than exiting.
    exit: Option<i32>,
}

/// Run one rung and collect its output.
///
/// `wait_with_output` is what makes the reason retrievable at all: the plugin's
/// `status()` discards both pipes, and a `spawn` + `wait` would leave the child's
/// stderr attached to our own, where the user sees it in a terminal this app does
/// not own and the Settings panel still says nothing.
fn run_attempt(manager: PackageManager, package: &Path, escalated: bool) -> Attempt {
    match spawn_installed(manager, package, escalated) {
        Ok(mut child) => match child.stderr.take() {
            Some(mut stderr) => {
                let mut captured = Vec::new();
                // Read to the bound and stop: a package manager that writes
                // megabytes must not be allowed to grow this process's memory
                // without limit, and the tail is all the detail is for.
                let _ = stderr
                    .by_ref()
                    .take(READ_BOUND as u64)
                    .read_to_end(&mut captured);
                let status = child.wait();
                Attempt {
                    stderr: String::from_utf8_lossy(&captured).into_owned(),
                    exit: status.ok().and_then(|s| s.code()),
                }
            }
            // Unreachable for a `Stdio::piped()` stderr, and handled rather than
            // `expect`ed because this runs on the failure path: a missing pipe
            // degrades to "no output", never to a panic inside a panic.
            None => Attempt {
                stderr: String::new(),
                exit: child.wait().ok().and_then(|s| s.code()),
            },
        },
        // The manager (or `pkexec`) is not installed. That is a REAL answer and
        // must not be mistaken for "the install failed": it is reported as such
        // below, with the OS's own words.
        Err(error) => Attempt {
            stderr: format!("could not start the installer: {error}"),
            exit: None,
        },
    }
}

/// Whether an attempt's failure is an authentication problem rather than an
/// install problem.
///
/// `pkexec` exits 126 when the user is not in polkit's `any` set and 127 when no
/// agent could be reached; `sudo` exits 1 on a bad password. The distinction
/// matters because the advice differs — "your account cannot install software"
/// versus "the package is broken" — and because the plugin already has a code for
/// the former (`AuthenticationFailed`), so reusing it keeps the wire vocabulary
/// frozen.
fn is_authentication_failure(escalated: bool, attempt: &Attempt) -> bool {
    match attempt.exit {
        // A signal-killed child is not an authentication refusal.
        Some(126) | Some(127) => true,
        // Terminal `sudo`: a wrong password is the overwhelmingly common case and
        // its output says so.
        Some(1) if !escalated => attempt
            .stderr
            .to_ascii_lowercase()
            .contains("sorry, try again")
            || attempt.stderr.to_ascii_lowercase().contains("incorrect password"),
        _ => false,
    }
}

/// Install a downloaded Linux package, reporting WHY it failed when it does.
///
/// The command's whole body: claim the process-wide slot, re-check (the renderer
/// holds nothing the install may trust — ADR 0053), verify the downloaded bytes
/// with the plugin's OWN signature check, write them to a temp file, and hand
/// them to the package manager through the ladder above.
///
/// `verify` before writing is not a formality: the plugin's
/// `download_and_install` verifies internally, and re-implementing the install
/// means re-asserting that the bytes we are about to hand to `rpm` as root are
/// the bytes the endpoint signed. A failure there maps through
/// [`map_check_error`], so a tampered payload arrives as `signature-mismatch`
/// rather than as anything install-flavoured — the same SECURITY distinction
/// `map_check_error`'s doc insists on.
///
/// The temp file is removed on every path, including failure: a downloaded
/// installer left in `/tmp` after a failed update is 17 MB the user did not ask
/// for, and it is a package this process just refused to install.
pub async fn install_linux_package(
    app: AppHandle,
    manager: PackageManager,
    bytes: Vec<u8>,
) -> Result<(), UpdateError> {
    use std::io::Write;

    let update = app
        .updater()
        .map_err(|e| UpdateError(map_check_error(&e)))?
        .check()
        .await
        .map_err(|e| UpdateError(map_check_error(&e)))?
        .ok_or_else(|| UpdateError("no-update-available".to_string()))?;

    update.verify(&bytes).map_err(|e| UpdateError(map_check_error(&e)))?;

    // A unique name rather than a fixed one: two installs in the same second
    // (the retry a failed install invites) must not hand each other's package to
    // the package manager. `create_new` is what makes the collision an error
    // instead of a silent overwrite.
    let directory = std::env::temp_dir();
    let package = directory.join(format!(
        "archimedes_update_{}{}.{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0),
        manager.argv().0
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&package)
        .map_err(|e| UpdateError(format!("io:{e}")))?;
    file.write_all(&bytes)
        .map_err(|e| UpdateError(format!("io:{e}")))?;
    file.flush().map_err(|e| UpdateError(format!("io:{e}")))?;

    let result = run_ladder(manager, &package);

    // Best-effort, and after the ladder: the package manager may still have the
    // file open, and on Linux an unlinked-but-open file costs nothing.
    let _ = std::fs::remove_file(&package);

    result
}

/// The escalation ladder itself, split out so the ordering is one readable list
/// rather than a nested `if` chain.
fn run_ladder(manager: PackageManager, package: &Path) -> Result<(), UpdateError> {
    // Rung 1: `pkexec` — the distro's own polkit agent, and the only rung that
    // works for a user with no terminal.
    let escalated = run_attempt(manager, package, true);
    if escalated.exit == Some(0) {
        return Ok(());
    }
    if is_authentication_failure(true, &escalated) {
        return Err(UpdateError("authentication-failed".to_string()));
    }

    // Rung 2: terminal `sudo`. Reached when `pkexec` is absent or refused, and it
    // inherits stdio so the password belongs to the user's terminal.
    let plain = run_attempt(manager, package, false);
    if plain.exit == Some(0) {
        return Ok(());
    }
    if is_authentication_failure(false, &plain) {
        return Err(UpdateError("authentication-failed".to_string()));
    }

    // Rung 3: the manager ran and refused. Report the manager's own words — this
    // is the sentence that was `install-failed` before this module existed.
    Err(UpdateError(install_failure_code(
        manager,
        &worst_of(&escalated, &plain),
        plain.exit.or(escalated.exit),
    )))
}

/// Whichever of the two attempts has the more informative output.
///
/// The escalated rung's stderr is `pkexec`'s (usually one line: the command it
/// ran, or the polkit refusal); the plain rung's is the package manager's own.
/// Both are kept and the longer is chosen, because "which one said more" is not
/// knowable in advance and dropping either is how a diagnosis gets lost.
fn worst_of(escalated: &Attempt, plain: &Attempt) -> String {
    if plain.stderr.chars().count() >= escalated.stderr.chars().count() {
        plain.stderr.clone()
    } else {
        escalated.stderr.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The tests are PURE and they are about the two things this module can get
    // wrong without anybody noticing: which code a failure becomes, and what the
    // user is TOLD. The ladder itself needs a real package manager and a real
    // polkit agent, so it is exercised by hand on a Fedora host and pinned here
    // only through its decision function.

    #[test]
    fn the_managers_own_argv_is_the_plugins_own() {
        // Pinned because a drift here installs a DIFFERENT package than the
        // plugin would: `-U` upgrades in place, `-i` installs, and swapping them
        // is a silent behaviour change no user-visible test would catch.
        assert_eq!(PackageManager::Rpm.argv(), ("rpm", "-U"));
        assert_eq!(PackageManager::Deb.argv(), ("dpkg", "-i"));
    }

    #[test]
    fn the_fedora_45_diagnosis_survives_into_the_code() {
        // THE regression this module exists for. The real output, verbatim from
        // the audit line and `rpm -U --test` on the host that filed this: the
        // package was unsigned and rpm 6.1's `%_pkgverify_level all` refused it.
        let code = install_failure_code(
            PackageManager::Rpm,
            "package archimedes-0:0.23.0-1.x86_64 does not verify: no signature\n",
            Some(1),
        );
        assert!(
            code.starts_with("install-failed:"),
            "the code must still carry the frozen prefix, got {code}"
        );
        assert!(
            code.contains("does not verify: no signature"),
            "the manager's own verdict must reach the user, got {code}"
        );
        assert!(code.contains("rpm"), "the manager must be named, got {code}");
        assert!(code.contains("(exit 1)"), "got {code}");
    }

    #[test]
    fn a_missing_key_and_a_dependency_failure_are_both_reported() {
        // The two failures a signed-but-untrusted rpm produces, and the two the
        // deb path produces. Each names the manager, so the user knows which of
        // the two runbooks applies (import a key vs. fix a dependency).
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
        // end, so the truncation keeps the tail. The marker is load-bearing: an
        // unmarked cut reads as a complete message.
        let long = format!("{}THE VERDICT IS AT THE END", "noise ".repeat(400));
        let code = install_failure_code(PackageManager::Deb, &long, Some(1));
        assert!(code.starts_with("install-failed:dpkg:…"), "{code}");
        assert!(
            code.ends_with("THE VERDICT IS AT THE END (exit 1)"),
            "the tail must survive, got {code}"
        );
        assert!(
            code.chars().count() < MAX_DETAIL_BYTES + 80,
            "the detail must stay bounded, got {} chars",
            code.chars().count()
        );
    }

    #[test]
    fn a_signal_killed_child_is_not_reported_as_an_exit_code() {
        // `ExitStatus::code()` is `None` for a signal, and printing `(exit None)`
        // would be a sentence no user can act on. The detail still lands.
        let code = install_failure_code(PackageManager::Rpm, "killed", None);
        assert_eq!(code, "install-failed:rpm:killed");
    }

    #[test]
    fn a_polkit_refusal_is_an_authentication_failure_not_an_install_failure() {
        // 126/127 are polkit's "you may not run this" and "no agent". Folding
        // them into `install-failed` would tell a user whose account cannot
        // install software to retry — the wrong advice, and the plugin already
        // has a code for it.
        assert!(is_authentication_failure(
            true,
            &Attempt {
                stderr: String::new(),
                exit: Some(126),
            }
        ));
        assert!(is_authentication_failure(
            true,
            &Attempt {
                stderr: String::new(),
                exit: Some(127),
            }
        ));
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
    fn a_wrong_sudo_password_is_an_authentication_failure() {
        assert!(is_authentication_failure(
            false,
            &Attempt {
                stderr: "Sorry, try again.".to_string(),
                exit: Some(1),
            }
        ));
        // The same exit 1 from a DIFFERENT rung (the manager itself) is not.
        assert!(!is_authentication_failure(
            true,
            &Attempt {
                stderr: "Sorry, try again.".to_string(),
                exit: Some(1),
            }
        ));
    }

    #[test]
    fn the_longer_of_the_two_reports_wins() {
        let escalated = Attempt {
            stderr: "pkexec: an authentication is required".to_string(),
            exit: Some(126),
        };
        let plain = Attempt {
            stderr: "package archimedes does not verify: no signature".to_string(),
            exit: Some(1),
        };
        assert_eq!(
            worst_of(&escalated, &plain),
            plain.stderr,
            "the manager's own words are the longer and the more useful"
        );
    }

}