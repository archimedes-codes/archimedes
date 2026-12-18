//! The pure argv / secret helpers for the `sudo_exec` tool: the `sudo -S -- sh
//! -c` argv builder, the secret scrubber, and the auth-failure signature. No
//! process, no channel — pure functions.

/// Build the argv `sudo_exec` spawns: `sudo -S -- sh -c "<command>"`.
///
/// **The command is a SHELL LINE, and it travels as ONE argv entry.** This is
/// the whole contract of the tool, and the previous shape — split the command
/// into words, hand the words to `sudo -S --` — was a bug with a measured
/// blast radius: `echo PROBE_OK; id -u` ran as `/usr/bin/echo` with the literal
/// arguments `PROBE_OK;` and `id`, so it printed `PROBE_OK; id -u` and exited 0.
/// The tool's own description says "Run a command", the card renders it beside
/// `bash`, and nothing in the tree said otherwise — so a shell-shaped command is
/// the model's reasonable assumption and the tool silently printed it instead
/// (session `arch_aa1b6928`, 2026-12-18, five consecutive calls). A metacharacter
/// is the difference between RUNNING a program and PRINTING one: `;`, `|`, `&&`,
/// `>`, a backtick and a newline all have to reach a shell, which is exactly the
/// contract [`exec_bash`](crate::tools::exec::bash) already carries ("`sh -c`
/// takes it verbatim, no re-parsing").
///
/// The leading-`sudo` strip is a PREFIX test on the trimmed line, applied before
/// the wrap so `sudo -S` is still applied exactly once.
///
/// A command that is ONLY a leading `sudo` (`"sudo"`, `"  sudo  "`) leaves the
/// strip with nothing behind it, so this returns an EMPTY argv — the builder's
/// "no command" signal.
///
/// The caller turns that into the SAME empty-command rejection it gives a
/// raw-empty `command`, before any prompt, so no credential is ever asked for a
/// command that cannot run. Wrapping the empty line instead would yield
/// `sh -c ""`: a root shell that parses nothing and exits 0 — a reported SUCCESS
/// for a command that never ran.
///
/// The raw-empty check alone does NOT cover this: `command.is_empty()` on
/// `"sudo"` is false. Do not "simplify" the empty-argv contract back into a doc
/// comment claiming the case is unreachable — it was claimed unreachable once and
/// a review measured otherwise.
///
/// Two properties the words-after-`--` shape had, kept deliberately:
///
/// * **`--` ends sudo's option space.** Without it a command line beginning with
///   a dash lands in SUDO's own options: `-u nobody id` would run as `nobody`
///   rather than root, and `-p x id` would install a custom prompt that DEFEATS
///   [`is_sudo_auth_failure`] (the `[sudo] password for` precondition never
///   appears in stderr, so a wrong password is not detected and the bad
///   credential stays cached for the TTL). Here the first word after `--` is
///   `sh`, which is never a dash word.
/// * **NO `-p`.** The password prompt text is never customized, because the
///   auth-failure signature depends on sudo's own prompt. (The suite's
///   `buildSudoArgv` has neither property — it passes the words straight
///   through, `--` included; both divergences are ours.)
///
/// `sh`, not `bash`: it is what [`exec_bash`](crate::tools::exec::bash) uses on
/// Unix, it is POSIX, and sudo resolves it through `secure_path` — sudo's OWN
/// PATH rather than the one this process inherited. (Upstream sudo ships no
/// `secure_path` of its own — it comes from the local sudoers — so what `sh`
/// resolves to is a property of that file, not of sudo and not of the `PATH`
/// this process inherited.) Windows is a separate shape entirely — there is no
/// `sudo` there at all (`sudo_exec` is
/// offered on that platform and cannot work;
/// `docs/research/windows-child-console-window.md` records it).
pub fn build_sudo_argv(command: &str) -> Vec<String> {
    let line = command.trim();
    let stripped = match line.strip_prefix("sudo") {
        // A PREFIX strip, so a program merely NAMED `sudo…` (`sudoise`,
        // `sudoers`) is untouched — only a word-boundary `sudo` is an
        // elevation request.
        Some(rest) if rest.is_empty() || rest.starts_with([' ', '\t', '\n', '\r']) => {
            rest.trim_start()
        }
        _ => line,
    };
    // A command that is ONLY a leading `sudo` has nothing behind it. Returning
    // an EMPTY argv is the builder's signal for "no command", and the caller
    // turns it into the honest non-run (`run_sudo_real`'s `split_first()` arm →
    // `no command in argv`). Wrapping the empty line instead would produce
    // `sh -c ""` — a root shell that parses nothing and exits 0, a reported
    // SUCCESS for a command that never ran.
    //
    // This is reachable, and the caller's own guard does NOT cover it:
    // `sudo_run_flow` rejects `command.is_empty()` on the RAW string, which
    // `"sudo"` (or `"  sudo  "`) passes. It is not merely theoretical either —
    // a model that has just been told "there is no `sudo`" may reasonably ask
    // for elevation by spelling it that way.
    if stripped.is_empty() {
        return Vec::new();
    }
    vec![
        "sudo".to_string(),
        "-S".to_string(),
        "--".to_string(),
        "sh".to_string(),
        "-c".to_string(),
        stripped.to_string(),
    ]
}

/// Belt-and-braces: drop any line that contains the raw password so it
/// can never appear in tool details/result content (normally stderr is
/// clean — the password never appears in argv — but scrub defensively;
/// applied PER STREAM).
///
/// STRONGER than the suite's `scrubSecret` (a deliberate choice): the
/// suite replaces the secret SUBSTRING within the line; this replaces the
/// ENTIRE line containing the secret with `[redacted]`. The over-redaction
/// is safe (a line that mentions the password carries no useful content
/// worth preserving) and is simpler to reason about.
pub fn scrub_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        return text.to_string();
    }
    text.split('\n')
        .map(|line| {
            if line.contains(secret) {
                "[redacted]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The suite's EXACT auth-failure signature (`tool.ts:225-228`): the
/// sudo-prompt precondition (`/[sudo] password for/i`) AND the
/// "incorrect password" marker (`/incorrect password/i`) — case-insensitive,
/// BOTH conditions (not an OR on bare substrings, not a "parse error" —
/// there is no "parse error" in the suite).
pub fn is_sudo_auth_failure(stderr: &str) -> bool {
    let lower = stderr.to_lowercase();
    lower.contains("[sudo] password for") && lower.contains("incorrect password")
}

#[cfg(test)]
mod tests {
    use super::{build_sudo_argv, scrub_secret};

    /// The `argv` the fix must produce, spelled out so the assertion reads as
    /// the wire shape rather than as a restatement of the implementation.
    fn wrapped(command: &str) -> Vec<String> {
        vec![
            "sudo".into(),
            "-S".into(),
            "--".into(),
            "sh".into(),
            "-c".into(),
            command.into(),
        ]
    }

    #[test]
    fn build_sudo_argv_hands_the_command_to_a_shell_verbatim() {
        // THE BUG THIS PIN KILLS (measured 2026-12-18, session
        // `arch_aa1b6928`, five consecutive calls): the command was split into
        // WORDS and handed to `sudo -S --`, so `echo PROBE_OK; id -u` ran as
        // `/usr/bin/echo` with the literal arguments `PROBE_OK;` and `id` and
        // `-u`. stdout came back `PROBE_OK; id -u`, exit 0, and the model read
        // the echo as "sudo_exec is broken / just echoing back" — the tool's
        // own description says "Run a command", so a shell-shaped command is
        // the model's reasonable assumption and nothing in the tree said
        // otherwise.
        //
        // A shell metacharacter is not cosmetic: it is the difference between
        // running a program and printing one. `|`, `>`, `&&`, `;` and a newline
        // must reach a shell, so the command travels as ONE argv entry behind
        // `sh -c` — the same contract `exec_bash` carries ("`sh -c` takes it
        // verbatim, no re-parsing").
        assert_eq!(
            build_sudo_argv("echo PROBE_OK; id -u"),
            wrapped("echo PROBE_OK; id -u"),
            "a `;` must reach a shell, not become a literal argument"
        );
        assert_eq!(
            build_sudo_argv("dnf install -y rpm-sign 2>&1 | tail -5"),
            wrapped("dnf install -y rpm-sign 2>&1 | tail -5"),
            "a redirect and a pipe are shell syntax, not argv"
        );
        // Newlines are command separators in a shell; the splitter used to
        // treat them as word boundaries.
        assert_eq!(
            build_sudo_argv("cd /tmp\npwd"),
            wrapped("cd /tmp\npwd"),
            "a newline separates two commands, it does not end an argument"
        );
    }

    #[test]
    fn build_sudo_argv_strips_a_leading_sudo_so_elevation_is_applied_once() {
        // The command string is a SHELL LINE now, so the leading-`sudo` strip
        // is a prefix check on the trimmed line — not a word test on a split.
        // (`sudo apt update` used to arrive as the words `apt update`; it now
        // arrives as the line minus its leading `sudo `.)
        assert_eq!(build_sudo_argv("sudo apt update"), wrapped("apt update"));
        // A lone `sudo` is NOT `sh -c ""` — it is the empty argv, the builder's
        // "no command" signal (see
        // `build_sudo_argv_a_command_that_is_only_a_leading_sudo_is_an_empty_argv`).
        assert!(
            build_sudo_argv("sudo").is_empty(),
            "a lone `sudo` has no command behind it, so it must not wrap to a \
             zero-effect success"
        );
        assert_eq!(
            build_sudo_argv("  ls -la  "),
            wrapped("ls -la"),
            "the line is trimmed"
        );
        // The strip is a PREFIX, so a command that merely STARTS with the
        // letters is untouched — `sudoise` is a program, not an elevation.
        assert_eq!(build_sudo_argv("sudoise"), wrapped("sudoise"));
    }

    #[test]
    fn build_sudo_argv_keeps_shell_syntax_the_word_splitter_used_to_destroy() {
        // The regression suite for the splitter itself. Every one of these was
        // MANGLED when the command was split into words and re-joined by the
        // OS as separate argv entries: the quotes were STRIPPED and the
        // metacharacters were left as literal words.
        //
        // Quoted text must arrive with its quotes INTACT, because the quotes
        // belong to the shell that now parses the line.
        assert_eq!(
            build_sudo_argv(r#"echo "hi there""#),
            wrapped(r#"echo "hi there""#)
        );
        assert_eq!(
            build_sudo_argv("grep -E 'a|b' f"),
            wrapped("grep -E 'a|b' f")
        );
        // A backslash escape is the SHELL's business too.
        assert_eq!(build_sudo_argv(r#"echo a\"b"#), wrapped(r#"echo a\"b"#));
        // Unterminated quotes are the shell's problem to report, not ours to
        // silently truncate the line at.
        assert_eq!(build_sudo_argv("echo 'unclosed"), wrapped("echo 'unclosed"));
    }

    #[test]
    fn build_sudo_argv_puts_the_shell_after_the_option_terminator() {
        // `--` still separates SUDO's options from what sudo runs, and the
        // FIRST word after it is the shell. Without the `--` a command line
        // beginning with a dash would land in sudo's own option space:
        // `-u nobody id` would run as `nobody` (not root), and `-p x id` would
        // install a custom prompt that DEFEATS `is_sudo_auth_failure` (the
        // `[sudo] password for` precondition never appears in stderr, so a
        // wrong password is not detected and the bad credential stays cached
        // for the TTL).
        //
        // It also means the shell is found through `sudo`'s OWN `secure_path`,
        // not through the inherited `PATH` — the elevated child resolves `sh`
        // the same way every other elevated command resolves its program.
        let argv = build_sudo_argv("-u nobody id");
        assert_eq!(argv[2], "--", "sudo's options end at `--`");
        assert_eq!(&argv[3..], ["sh", "-c", "-u nobody id"]);
        assert_eq!(
            argv.iter().position(|a| a == "--"),
            Some(2),
            "`--` appears exactly once, before the shell"
        );
    }

    /// A command that is ONLY a leading `sudo` is an empty command, not a
    /// zero-effect success. The flow's own guard tests the RAW string, which
    /// `"sudo"` passes, and the strip happens one layer down — so without a
    /// check here the run is `sh -c ""`: a root shell that parses nothing and
    /// exits 0, reported as a SUCCESS for a command that never ran.
    #[test]
    fn build_sudo_argv_a_command_that_is_only_a_leading_sudo_is_an_empty_argv() {
        // The builder answers a non-run with an EMPTY argv — the one input
        // `run_sudo_real`'s `split_first()` arm turns into the honest
        // `no command in argv` failure (`run_sudo_real_an_empty_argv_is_a_failure`).
        for command in ["sudo", "  sudo  ", "sudo\n", "\tsudo\t"] {
            assert!(
                build_sudo_argv(command).is_empty(),
                "{command:?} is an elevation request with no command behind it, \
                 so it must NOT become `sh -c \"\"` (a zero-effect success)"
            );
        }
        // A program merely NAMED `sudo…` is not an elevation request, so it is
        // untouched — the strip is a word-boundary prefix, never a substring.
        assert_eq!(
            build_sudo_argv("sudoise"),
            vec!["sudo", "-S", "--", "sh", "-c", "sudoise"]
        );
        assert_eq!(
            build_sudo_argv("sudoers"),
            vec!["sudo", "-S", "--", "sh", "-c", "sudoers"]
        );
    }

    #[test]
    fn scrub_secret_replaces_any_line_containing_the_secret() {
        assert_eq!(scrub_secret("a\nhunter2\nc", "hunter2"), "a\n[redacted]\nc");
        assert_eq!(scrub_secret("a\nhunter2", ""), "a\nhunter2");
        assert_eq!(scrub_secret("clean", "hunter2"), "clean");
    }
}
