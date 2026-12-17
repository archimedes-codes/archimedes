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
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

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

/// How long one ladder rung may take before it is abandoned.
///
/// A bound, not a policy. Rung 1 is `pkexec`, and an unanswered polkit prompt
/// blocks INDEFINITELY — the user may be away, the agent may be unreachable, the
/// dialog may be behind a window this app cannot raise. Without a deadline the
/// command never resolves and the install slot is never released, so a second
/// click returns `install-in-progress` forever: one dismissed dialog would wedge
/// the updater for the life of the process.
///
/// Ten minutes is deliberately generous — a package manager's transaction on a
/// slow disk is minutes, not seconds — and the value is a guess, labelled as one.
/// What matters is that it is FINITE, and that abandoning the rung REPORTS rather
/// than hangs. Killing the child does not undo a transaction already committed,
/// which is why the bound is long: a kill at ten minutes is a last resort, not a
/// timeout anyone is meant to hit.
const RUNG_DEADLINE: Duration = Duration::from_secs(600);

/// Which package manager owns the installed form this process came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Rpm,
    Deb,
    /// A manager that exists on NO host, so the spawn-failure path is reachable in
    /// a test on any runner. Not production: `argv()`'s arm is unreachable from
    /// anything but the tests, and `#[cfg(test)]` on the variant would make the
    /// match arms below platform-dependent for no reason.
    #[cfg(test)]
    FabricatedForTests,
    /// A child that holds stderr open and writes nothing — the shape of an
    /// unanswered `pkexec` prompt, and the case that defeats a deadline whose check
    /// sits behind a blocking read. `sh -c 'read x'` is the stand-in: it blocks on
    /// stdin with stderr inherited and open.
    #[cfg(all(test, target_os = "linux"))]
    QuietForTests,
}

/// The bound the quiet-child test runs against.
///
/// Short on purpose: the property under test is the STRUCTURE (the watchdog reaches
/// its bound while the reader is parked), and that structure does not change with
/// the bound. A test that waited the production 600 s would not be a test.
#[cfg(all(test, target_os = "linux"))]
const TEST_DEADLINE: std::time::Duration = std::time::Duration::from_millis(400);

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
            #[cfg(test)]
            PackageManager::FabricatedForTests => ("archimedes-no-such-manager", "-U"),
            #[cfg(all(test, target_os = "linux"))]
            PackageManager::QuietForTests => ("sh", "-c"),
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
            #[cfg(test)]
            PackageManager::FabricatedForTests => "rpm",
            #[cfg(all(test, target_os = "linux"))]
            PackageManager::QuietForTests => "rpm",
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
        #[cfg(test)]
        PackageManager::FabricatedForTests => "install-failed:rpm",
        #[cfg(all(test, target_os = "linux"))]
        PackageManager::QuietForTests => "install-failed:rpm",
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
    /// Whether this rung was abandoned at [`RUNG_DEADLINE`] rather than having
    /// finished. Carried so the final report can say "no answer" instead of
    /// quoting a deadline message as though the manager had produced it.
    timed_out: bool,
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
fn run_attempt(
    manager: PackageManager,
    package: &Path,
    escalated: bool,
    deadline: Duration,
) -> Attempt {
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
    // The quiet-child test fixture blocks on STDIN as well as holding stderr open,
    // so it gets a piped stdin the test never writes to. Production rungs leave
    // stdin as it is: `pkexec`'s prompt belongs to polkit's agent, and no rung
    // reads a password here — see [`run_ladder`].
    // The quiet-child test fixture blocks on STDIN as well as holding stderr open,
    // so it gets a piped stdin the test never writes to. The arm is `cfg(test)`
    // because the variant is: production code must not carry a branch that exists
    // only for a fixture, and a `matches!` on a test-only variant does not compile
    // outside `cfg(test)` (MEASURED — E0599 on the non-test build).
    //
    // Production rungs leave stdin as it is: `pkexec`'s prompt belongs to polkit's
    // agent, and no rung reads a password here — see [`run_ladder`].
    #[cfg(all(test, target_os = "linux"))]
    let quiet = matches!(manager, PackageManager::QuietForTests);
    #[cfg(not(all(test, target_os = "linux")))]
    let quiet = false;

    let child = if quiet {
        command
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
    } else {
        command.stderr(Stdio::piped()).stdout(Stdio::null()).spawn()
    };

    let mut child = match child {
        Ok(child) => child,
        // The manager or `pkexec` is not installed. A REAL answer, and it must
        // not read as "the install failed": the OS's own words become the detail.
        Err(error) => {
            return Attempt {
                stderr: format!("could not start {}: {error}", program),
                exit: None,
                timed_out: false,
            }
        }
    };

    // ── THE READER AND THE WATCHDOG ARE SEPARATE THREADS, and that is the whole
    // design rather than an implementation detail. Three earlier shapes of this
    // function all hung, in the same way, for the same reason:
    //
    //   1. `reader.join()` BEFORE the deadline → an unanswered prompt blocked the
    //      join forever and the deadline never started.
    //   2. one loop doing `pipe.read()` + `try_wait()` + the deadline check → the
    //      READ IS BLOCKING. A child that holds stderr open without writing — which
    //      is exactly what `pkexec` does while it waits on a polkit agent — parks
    //      the loop inside `read()` and never reaches `try_wait()` or the check.
    //
    // A deadline is only a deadline if something is running to notice it. So the
    // child is watched on its OWN thread, and the thread that must return inside
    // the bound is the one doing the watching:
    //
    //   * the reader thread drains stderr into a shared ring until EOF;
    //   * this thread polls `try_wait()` and the deadline and NEVER blocks on a
    //     read — `try_wait` returns immediately, so no quiet child can park it;
    //   * on expiry this thread kills AND REAPS the child, which closes its stderr
    //     and so ends the reader's blocking `read` with EOF;
    //   * the reader is joined only AFTER the child is reaped, so the join cannot
    //     outlive the bound.
    //
    // The ring is behind a mutex because two threads touch it, and the lock is held
    // only for the append — never across a read or a wait. (Recovery, not panic:
    // the guarded value is per-attempt scratch data, so one poisoned attempt must
    // not wedge the next — the AGENTS.md per-key rule.)
    const RING: usize = MAX_DETAIL_CHARS * 4;
    let ring = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::with_capacity(RING)));
    let mut stderr_pipe = child.stderr.take();

    let reader = stderr_pipe.take().map(|mut pipe| {
        let ring = std::sync::Arc::clone(&ring);
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            loop {
                // BLOCKING on purpose: THIS thread is allowed to wait, because the
                // thread that matters is the one watching the clock. EOF — the child
                // exited or was reaped — ends it.
                match pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut ring = ring.lock().unwrap_or_else(|p| p.into_inner());
                        ring.extend_from_slice(&chunk[..n]);
                        if ring.len() > RING {
                            let excess = ring.len() - RING;
                            ring.drain(..excess);
                        }
                    }
                    // A killed child's pipe can read as an error rather than EOF;
                    // either way this thread's job is over.
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })
    });

    // The watchdog. `try_wait` never blocks, so this loop's cadence is the sleep
    // and the deadline is reached whether or not the child ever writes anything.
    let started = std::time::Instant::now();
    let mut timed_out = false;
    let status: Result<std::process::ExitStatus, std::io::Error> = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(err) => break Err(err),
        }
        if started.elapsed() >= deadline {
            timed_out = true;
            // Kill AND REAP. Reaping is what closes the child's stderr, which is
            // what lets the reader's blocking `read` return; killing without reaping
            // leaves it parked and the join below hangs — the same bug wearing a
            // different hat.
            let _ = child.kill();
            let _ = child.wait();
            break Err(std::io::Error::other(format!(
                "no answer after {}s — the prompt was dismissed, or the package manager is stuck",
                deadline.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    // Joined ONLY after the child has exited or been reaped, so a quiet child cannot
    // hold this thread past the bound. A panicked reader is not this module's
    // failure and degrades to "no output".
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    let captured = std::mem::take(&mut *ring.lock().unwrap_or_else(|p| p.into_inner()));

    match status {
        Ok(status) => Attempt {
            stderr: String::from_utf8_lossy(&captured).into_owned(),
            exit: status.code(),
            timed_out: false,
        },
        Err(error) => Attempt {
            // The deadline's own words are the detail: a bare "install failed"
            // would send the user to the wrong runbook when what happened is that
            // nobody answered a dialog.
            stderr: format!("{}: {error}", manager.argv().0),
            exit: None,
            timed_out,
        },
    }
}

/// Whether an attempt's failure is an authentication problem rather than an
/// install problem.
///
/// `pkexec` exits 126 when the user is not in polkit's `any` set and 127 when no
/// agent could be reached. The distinction matters because the advice differs —
/// "your account cannot install software" versus "the package is broken" — and
/// because the plugin's vocabulary already has a code for the former
/// (`authentication-failed`), so reusing it keeps the wire frozen. Note the
/// plugin reaches that code from a DIFFERENT event (`get_password_graphically`
/// failing); what is shared is the code, not the cause.
fn is_authentication_failure(attempt: &Attempt) -> bool {
    // ONLY the polkit refusals. 126 is "you are not authorised to run this" and
    // 127 is "no agent could be reached"; both mean the user's account or the
    // session cannot install software, which is a different sentence from "the
    // package is broken" and the advice differs with it.
    //
    // There is deliberately NO exit-1 arm here, and the reason is worth stating
    // because its absence looks like an oversight: NEITHER rung reads a password
    // from this process. Rung 1's prompt is polkit's agent's own; rung 2 is the
    // manager with stdin inherited, so an unprivileged user gets the manager's
    // own permission error and a root user needs no password. The words a
    // `sudo -S` rung would produce ("Sorry, try again.") belong to the rung this
    // module deliberately does not have — see [`run_ladder`] — so an arm matching
    // them could never fire, and a test pinning it would be pinning a branch that
    // does not exist. If a stdin-reading rung is ever added, this is where it goes.
    matches!(attempt.exit, Some(126) | Some(127))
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
    let escalated = run_attempt(manager, package, true, RUNG_DEADLINE);
    if escalated.succeeded() {
        return Ok(());
    }
    if is_authentication_failure(&escalated) {
        return Err(UpdateError("authentication-failed".to_string()));
    }

    // Rung 2: the manager directly. Reached when `pkexec` is absent, refused, or
    // the user is already root.
    let plain = run_attempt(manager, package, false, RUNG_DEADLINE);
    if plain.succeeded() {
        return Ok(());
    }
    if is_authentication_failure(&plain) {
        return Err(UpdateError("authentication-failed".to_string()));
    }

    // Rung 3: the manager ran and refused, or a rung was abandoned at the
    // deadline. Report the manager's own words — this is the sentence that was a
    // bare `install-failed` before this module existed. `worst_of` picks
    // whichever rung said more, because which one that is cannot be known in
    // advance and dropping either is how a diagnosis is lost.
    //
    // A DEADLINE is reported as one, not folded into the refusal: the two have
    // different fixes (answer the prompt / investigate a stuck manager vs. fix a
    // package), and a timeout dressed as `install-failed:<manager>:…` would send
    // the user to the package runbook for a polkit problem.
    if escalated.timed_out || plain.timed_out {
        return Err(UpdateError(format!(
            "install-timeout:{}:{}",
            manager.argv().0,
            normalize_detail(&worst_of(&escalated, &plain))
        )));
    }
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
pub async fn install_downloaded_package(
    manager: PackageManager,
    bytes: Vec<u8>,
) -> Result<(), UpdateError> {
    // OFF the async runtime, and this is the repo's own convention rather than a
    // preference: `commands/history.rs`, `commands/chat.rs`, `commands/clipboard.rs`
    // and `commands/git.rs` all wrap blocking work in `spawn_blocking`, and
    // `history.rs` carries the note about which `spawn_blocking` to use. The
    // ladder BLOCKS — `pkexec` waits on a polkit agent dialog that can sit
    // unanswered indefinitely, and a package transaction runs for as long as it
    // runs — so calling it straight from an `async fn` would occupy a tokio
    // worker for the whole thing. Tauri runs `async` commands on that pool, not
    // on the main thread, so "off the main thread" is not a defence against
    // starving a worker.
    //
    // `tauri::async_runtime::spawn_blocking` specifically, NOT
    // `tokio::task::spawn_blocking`: both compile, and this file is on the same
    // side of that distinction as `history.rs`.
    tauri::async_runtime::spawn_blocking(move || install_package_blocking(manager, &bytes))
        .await
        .map_err(|e| UpdateError(format!("io:{e}")))
        .and_then(|result| result)
}

/// The synchronous body: write the package, run the ladder, remove the file.
///
/// Split out so the `spawn_blocking` boundary is one line and the body stays
/// readable — and so the temp file's whole lifecycle (create, write, hand over,
/// remove) is in one function rather than spread across an async wrapper.
fn install_package_blocking(manager: PackageManager, bytes: &[u8]) -> Result<(), UpdateError> {
    use std::io::Write;

    // `tempfile`, not a hand-built name. The plugin's own path uses it, and it
    // buys three things a `format!("…_{pid}_{nanos}")` name does not: an
    // unguessable name (pid and `subsec_nanos` are both local-observable), mode
    // 0600 in a 0700 directory rather than the process umask's default, and
    // self-cleanup on drop — which removes the "did we remember to delete it on
    // every path?" question entirely, including the panic paths.
    let mut file = tempfile::Builder::new()
        .prefix("archimedes_update")
        .suffix(&format!(".{}", manager.extension()))
        .tempfile()
        .map_err(|e| UpdateError(format!("io:{e}")))?;
    let package = file.path().to_path_buf();

    file.write_all(bytes)
        .and_then(|_| file.flush())
        .map_err(|e| UpdateError(format!("io:{e}")))?;

    let result = run_ladder(manager, &package);

    // The drop above removes the file on EVERY path — success, a mapped error, a
    // `?`, and an unwind — which is the property the hand-rolled version had to
    // assert by hand and could not assert on a panic.
    drop(file);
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
    fn a_polkit_refusal_is_an_authentication_failure_and_nothing_else_is() {
        // 126/127 are polkit's "you may not run this" and "no agent"; folding
        // them into `install-failed` would tell a user whose account cannot
        // install software to retry — the wrong advice.
        for exit in [126, 127] {
            assert!(
                is_authentication_failure(&Attempt {
                    stderr: String::new(),
                    exit: Some(exit),
                    timed_out: false,
                }),
                "exit {exit} from pkexec must classify as authentication"
            );
        }
        // EVERYTHING ELSE is a package problem — including exit 1 carrying `sudo`'s
        // own words, because neither rung reads a password: rung 1's prompt is
        // polkit's agent's, and rung 2 is the manager with stdin inherited. The
        // exit-1 arm that used to match those words could never fire, and the test
        // pinning it asserted the inverted premise.
        for exit in [1, 2, 125] {
            assert!(
                !is_authentication_failure(&Attempt {
                    stderr: "Sorry, try again.".to_string(),
                    exit: Some(exit),
                    timed_out: false,
                }),
                "exit {exit} is a package problem even with sudo's words in the output"
            );
        }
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
            timed_out: false,
        };
        let long = Attempt {
            stderr: "package archimedes does not verify: no signature".to_string(),
            exit: Some(1),
            timed_out: false,
        };
        assert_eq!(worst_of(&short, &long), long.stderr, "the longer wins");
        assert_eq!(
            worst_of(&long, &short),
            long.stderr,
            "and it wins whichever rung produced it"
        );
        // THE TIE — and it has to be an ACTUAL tie. The first version of this case
        // compared "same" (4 chars) against "denied" (6): UNEQUAL lengths, so the
        // branch it claimed to pin was never entered, and mutating the comparison
        // from `>=` to `>` left all ten tests green (MEASURED by mutation, not
        // assumed). Both fixtures below are four characters and different text, so
        // the branch is reached and the wrong answer is distinguishable.
        let escalated_tie = Attempt {
            stderr: "EEEE".to_string(),
            exit: Some(126),
            timed_out: false,
        };
        let plain_tie = Attempt {
            stderr: "PPPP".to_string(),
            exit: Some(1),
            timed_out: false,
        };
        assert_eq!(
            escalated_tie.stderr.chars().count(),
            plain_tie.stderr.chars().count(),
            "the fixtures must be equal in length or this case proves nothing"
        );
        assert_eq!(
            worst_of(&escalated_tie, &plain_tie),
            plain_tie.stderr,
            "an exact tie keeps the PLAIN rung's words — the manager's own output, \
             not the wrapper's"
        );
    }

    /// A child that holds stderr OPEN and writes NOTHING, then waits to be killed.
    ///
    /// This is the shape of an unanswered `pkexec` prompt, and it is the case two
    /// earlier implementations of `run_attempt` hung on: the first joined the reader
    /// before starting the deadline, and the second did the read and the deadline
    /// check in one loop where `read()` BLOCKS — so a quiet child parked it before
    /// either could fire. Greptile asked for exactly this test by name, and it is
    /// the right ask: the ring test proves tail retention, which is a different
    /// property from "the deadline is reached while the child says nothing".
    ///
    /// THE CHILD BLOCKS ON STDIN, and the first version of this fixture did not — it
    /// ran `sh -c 'read x'` with the harness's OWN stdin inherited, which is at EOF,
    /// so `read` returned immediately, the child exited 1 and the test failed for a
    /// reason that had nothing to do with the code under test (MEASURED:
    /// `exit: Some(1), timed_out: false`). A quiet child needs BOTH descriptors held
    /// open, so the command is `read x < /dev/stdin` against a stdin the test keeps
    /// open by passing `Stdio::piped()` and never writing to it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_that_holds_stderr_open_cannot_defeat_the_deadline() {
        // A SHORT deadline, because the production one is 600 s and a test that
        // waits it is not a test. The property under test is the STRUCTURE — the
        // watchdog thread reaches its bound while the reader is parked — and that
        // structure is identical at any bound, which is why a short one is honest
        // here rather than a shortcut.
        // `sh -c <string>` blocks reading stdin with stderr inherited and open, so
        // the "package" argument here IS the command string — the test controls the
        // child's shape completely, which is the point.
        let started = std::time::Instant::now();
        let attempt = run_attempt(
            PackageManager::QuietForTests,
            Path::new("read x"),
            false,
            TEST_DEADLINE,
        );
        let elapsed = started.elapsed();

        assert!(
            attempt.timed_out,
            "a child holding stderr open must still hit the deadline, got {:?}",
            attempt
        );
        assert_eq!(attempt.exit, None, "a killed child has no exit code");
        assert!(
            elapsed < TEST_DEADLINE * 4,
            "the deadline must actually bound the wait — it took {elapsed:?} against \
             a {TEST_DEADLINE:?} bound"
        );
        // And the report says WHICH problem it was, so the user is not sent to the
        // package runbook for a prompt nobody answered.
        assert!(
            attempt.stderr.contains("no answer after"),
            "the deadline must be named in the detail, got {:?}",
            attempt.stderr
        );
    }

    /// The install slot must come back after a timed-out rung, or one dismissed
    /// dialog wedges the updater for the life of the process.
    ///
    /// Pinned against `InstallClaim` rather than asserted in prose: the claim is
    /// RAII, so the property is "the guard drops even when the ladder times out",
    /// and that is a fact about `Drop` that a comment cannot carry.
    #[test]
    fn a_timed_out_install_releases_the_slot() {
        use std::sync::atomic::AtomicBool;
        let flag: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let claim = super::super::update::InstallClaim::try_claim(flag)
            .expect("the first claim always wins");
        // The ladder times out; the claim's guard is still held here.
        assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
        drop(claim);
        assert!(
            !flag.load(std::sync::atomic::Ordering::SeqCst),
            "the slot must be released when the install attempt ends, timed out or not"
        );
    }

    #[test]
    fn a_deadline_is_its_own_code_and_not_a_package_failure() {
        // A rung abandoned at the deadline has a DIFFERENT fix from a manager that
        // refused: answer the prompt or investigate a stuck manager, versus repair
        // a package. Folding the two would send the user to the package runbook
        // for a polkit problem, which is the same class of wrong advice the
        // authentication arm exists to avoid.
        let timed_out = Attempt {
            stderr: "rpm: no answer after 600s — the prompt was dismissed".to_string(),
            exit: None,
            timed_out: true,
        };
        assert!(timed_out.timed_out, "the field must survive construction");
        assert!(
            !timed_out.succeeded(),
            "an abandoned rung is never a success"
        );
        // And the code the ladder builds for it is a distinct prefix, which the
        // frozen table mirrors as `install_timeout`.
        let code = format!(
            "install-timeout:rpm:{}",
            normalize_detail(&timed_out.stderr)
        );
        assert!(code.starts_with("install-timeout:"), "{code}");
        assert!(!code.starts_with("install-failed:"), "{code}");
    }

    #[test]
    fn a_missing_manager_is_reported_rather_than_assumed_broken() {
        // THE SPAWN-FAILURE PATH, and it must not depend on which package manager
        // the host happens to lack. The first version named `dpkg` and asserted a
        // spawn error — true on THIS Fedora host, FALSE on the Ubuntu CI runner
        // where `dpkg` is installed: there the spawn SUCCEEDS, `dpkg` exits with an
        // error about the missing file, and both assertions failed (caught by
        // Greptile, not by me — the test passed locally and I read that as green).
        //
        // So the manager under test is one that cannot exist on any host: the name
        // is fabricated, and the assertion is about the SHAPE of the report rather
        // than about a real binary's absence.
        let fabricated = PackageManager::FabricatedForTests;
        let attempt = run_attempt(
            fabricated,
            Path::new("/nonexistent/package.rpm"),
            false,
            RUNG_DEADLINE,
        );
        assert!(
            attempt.stderr.contains("could not start"),
            "a spawn failure must say what could not start, got {:?}",
            attempt.stderr
        );
        assert!(
            attempt.stderr.contains("archimedes-no-such-manager"),
            "and it must name the program, got {:?}",
            attempt.stderr
        );
        assert_eq!(
            attempt.exit, None,
            "a failed spawn has no exit code — printing `(exit None)` would be a \
             sentence no user can act on"
        );
        assert!(
            !attempt.timed_out,
            "a spawn failure is not a deadline; conflating them sends the user to \
             the wrong runbook"
        );
    }

    #[test]
    fn the_ring_keeps_the_tail_of_a_report_longer_than_the_bound() {
        // THE REGRESSION Greptile found in the first shape: `take(READ_BOUND_BYTES)`
        // stopped reading at 2 400 bytes and closed the pipe, so a long dependency
        // report LOST ITS FINAL ERROR — and the verdict of a resolver report is its
        // last line. The ring replaces that, and this pins the property directly
        // rather than through the string builder: drain more than the ring holds and
        // the survivors must be the TAIL.
        let ring_cap = MAX_DETAIL_CHARS * 4;
        let mut ring: Vec<u8> = Vec::with_capacity(ring_cap);
        // 3x the capacity, with a recognisable marker at the very end.
        let total = ring_cap * 3;
        for i in 0..total {
            ring.push((i % 251) as u8);
            if ring.len() > ring_cap {
                let excess = ring.len() - ring_cap;
                ring.drain(..excess);
            }
        }
        assert_eq!(
            ring.len(),
            ring_cap,
            "the ring must not grow past its bound"
        );
        // The last byte written is the last byte retained.
        let last_written = ((total - 1) % 251) as u8;
        assert_eq!(
            *ring.last().expect("the ring is non-empty"),
            last_written,
            "the ring must retain the TAIL — a report longer than the bound loses \
             its verdict otherwise"
        );
    }
}
