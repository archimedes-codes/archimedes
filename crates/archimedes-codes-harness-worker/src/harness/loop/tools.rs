use std::sync::Arc;

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::AgentLoop;
use crate::harness::provider::ToolCall;
use archimedes_codes_harness_coding::interactive::{sudo_run_flow, todo_apply};
use archimedes_codes_harness_coding::tools::exec::saved_outputs::offload_oversized_tool_result;
use archimedes_codes_harness_coding::tools::{ContentBlock, ToolResult};
use archimedes_codes_harness_mcp::mcp_tool;

pub(super) fn cancelled_tool_result() -> ToolResult {
    ToolResult {
        content: vec![ContentBlock::Text {
            text: "cancelled".to_string(),
        }],
        details: None,
        is_error: true,
    }
}

pub(super) fn sudo_cancelled_result() -> ToolResult {
    ToolResult {
        content: vec![ContentBlock::Text {
            text: "cancelled — a Stop before the command started prevents it; a Stop mid-run kills the started command".to_string(),
        }],
        details: None,
        is_error: true,
    }
}

impl AgentLoop {
    pub(super) fn cancelled_tool_result() -> ToolResult {
        cancelled_tool_result()
    }

    pub(super) fn sudo_cancelled_result() -> ToolResult {
        sudo_cancelled_result()
    }

    /// The native `ToolRegistry`: the tool registry's entries (the built-ins —
    /// in-process, `ToolCtx { cwd, cancel }`) resolved FIRST, then the suite
    /// tools (the in-process cores of the interactive channel, called
    /// in-process — NOT over a socket) + `subagent` (a native parent spawns an
    /// IN-PROCESS native child via `dispatch_native`) as the loop arms below.
    /// Dispatch a single call. Returns the [`ToolResult`], whether a PERSON
    /// refused it, and whether the executor ACCEPTED the arguments and RAN —
    /// the same `(ToolResult, bool)` shape `codemode::run_nested` returns, for
    /// the same reason, plus a third half for the mirror-image false positive.
    ///
    /// The second half, `true`, reaches here from exactly ONE arm: `sudo_exec`,
    /// whose confirm and password sub-prompts are answered by a person and are
    /// refused INSIDE `sudo_run_flow`, so the permission gate never sees the
    /// decision and cannot supply the flag. Every other arm answers `false`,
    /// including the `unknown tool` / `tool not enabled` results and a
    /// `codemode` bridge refusal — those are the engine refusing, which IS a
    /// re-send instruction.
    ///
    /// The third half, `ran`, is FORWARDED and never decided here — no arm of
    /// this `match` can tell "the executor rejected these arguments" from "the
    /// executor accepted them and the command failed", and only `sudo_run_flow`
    /// knows which of those it just did. It matters because `sudo_exec`
    /// advertises `required: ["command", "reason"]` while the flow DEFAULTS an
    /// omitted `reason`: a granted-confirm call whose command then fails is
    /// `is_error` with an advertised-required key absent, which the refusal
    /// predicate's class 2 would read as an argument rejection. It was not one.
    /// `false` for every arm that never got that far, which is every other arm
    /// in this `match` (the built-in executors are reached through
    /// `execute_tool`, whose argument rejections this does NOT claim to see —
    /// see `refused_before_the_model_could_act`'s docblock for what that leaves
    /// as the guard's known weakness).
    ///
    /// Both flags exist for `run_tool_batch`'s refusal predicate and nothing
    /// else; `run_tool_batch` is this function's only production caller.
    pub(super) async fn dispatch_tool(
        &mut self,
        tc: &ToolCall,
        turn: &CancellationToken,
    ) -> (ToolResult, bool, bool) {
        // The `enabled_tools` filter (`None` = ALL — finding 13b): a
        // disabled tool is a tool-result error, NOT executed.
        // `dispatch_subagent` is an ALIAS of `subagent` (the `match`
        // below routes both to it): the gate must know the alias — a
        // parent with `enabled_tools: Some(["subagent"])` must not get
        // `tool not enabled: dispatch_subagent` when the model emits it.
        if !self.is_tool_enabled(&tc.name) {
            // The ENGINE refusing (the tool is not enabled), not a person — so
            // the flag is `false` and the refusal guard still counts it. The
            // third flag is `false` too: nothing ran.
            return (
                ToolResult {
                    content: vec![ContentBlock::Text {
                        text: format!("tool not enabled: {}", tc.name),
                    }],
                    details: None,
                    is_error: true,
                },
                false,
                false,
            );
        }
        // The `subagent` / `dispatch_subagent` alias (the single source of
        // truth is `is_subagent_call` — the parallel batch + this dispatch
        // share it; a future third alias updates only that one place).
        if crate::harness::dispatch::is_subagent_call(&tc.name) {
            let (result, child_cost) = self.dispatch_subagent(&tc.arguments, turn).await;
            // The child's money joins the session total HERE (the sequential
            // path — `run_tool_batch`'s concurrent batch folds at its own
            // consumption point). `dispatch_tool` is `&mut self`, so this is a
            // legal writer for `cost_acc`; `dispatch_subagent` itself stays
            // `&self` because the concurrent path calls it through a shared
            // borrow inside the batch's futures.
            self.fold_child_cost(child_cost);
            // A child's own result is never a PERSON's refusal of THIS call; the
            // child's gate ran inside the child, with its own refusal guard. The
            // third flag is `false` as well — the child ran, not THIS call, and a
            // child's result carries no verdict about this call's arguments.
            return (result, false, false);
        }
        // (ADR 0102 / issue #183 F1) THE REGISTRY IS THE DISPATCH AUTHORITY.
        //
        // What used to live here was a 19-name OR-list naming the built-ins, and
        // forgetting a name in it was not a compile error — the `match` fell
        // through to `unknown tool`, so the model was told a tool existed and got
        // that sentence for the whole session. Now the engine asks the registry it
        // was handed, and the set of names it can reach is the registry's own
        // membership plus the loop arms below.
        //
        // The lookup runs BEFORE the `match` and not as one of its arms, because
        // the registry's names and the loop arms' names are DISJOINT — that
        // disjointness is not a hope, it is the census
        // (`every_advertised_tool_reaches_an_executor`), and it is what makes the
        // reordering behaviour-identical rather than a coin flip on precedence.
        //
        // The ONE `ToolCtx` construction is still `PermissionContext::to_tool_ctx`
        // (finding 6): the frozen boundary + guard list, the per-turn rule list +
        // policy, the web config and the render requester all come from the SAME
        // bundle the gate judged with, so the executor cannot re-decide
        // differently from its gate. `cwd` is the loop's own `space_cwd` (not
        // permission state) and `cancel` is the TURN token.
        //
        // An executor's own verdict (a missing or malformed parameter, a failed
        // command) is the ENGINE refusing — counted. No person is involved here:
        // the permission gate decided that BEFORE this point, and its denial is
        // marked in `run_tool_batch`.
        //
        // The third flag is `false` HERE, and that is a deliberate CONSERVATISM,
        // not a claim — the same reason it was `false` as a `match` arm, now with
        // a type-level one behind it. The flag means "the executor accepted these
        // arguments and RAN them", and [`ToolExecutor::execute`] returns a bare
        // [`ToolResult`] that cannot say which of the two happened, so this arm
        // cannot attest it and an unattested call stays inside class 2. That is
        // what keeps the card's headline pin: `bash {}` omits the advertised-
        // required `command`, `exec_bash` answers ``bash: missing `command`
        // parameter``, and the 303-call burst must still cap at 4. Widening the
        // trait to carry a `ran` bool would let an implementer mark built-ins
        // `true` and silence the guard on the exact shape it exists for.
        if let Some(entry) =
            archimedes_codes_harness_coding::tools::exec::lookup(&self.tool_registry, &tc.name)
        {
            let tool_ctx = self
                .permissions
                .to_tool_ctx(self.space_cwd.clone(), turn.clone());
            let params = tc.arguments.clone();
            // `entry.executor` is an `Arc`, so the borrow of `self.tool_registry`
            // ends here and the call itself is on the shared handle.
            let executor = Arc::clone(&entry.executor);
            return (executor.execute(&tool_ctx, params).await, false, false);
        }
        match tc.name.as_str() {
            "manage_todo_list" => {
                // RACED against the TURN token (finding 8b, round 2 —
                // a cancel stops the turn, it is never waited out; the
                // flow's own `cancel` is the SESSION teardown token,
                // which a Stop does NOT set).
                (
                    tokio::select! {
                        r = todo_apply(
                            &self.todo_store,
                            &self.session_id,
                            "native",
                            &tc.arguments,
                            &self.sink,
                            &self.cancel,
                        ) => r,
                        _ = turn.cancelled() => Self::cancelled_tool_result(),
                    },
                    // The cancel arm is excluded by the predicate's own
                    // `turn.is_cancelled()` half, not by this flag. Neither flag
                    // is attested: `todo_apply` returns a plain `ToolResult`.
                    false,
                    false,
                )
            }
            "sudo_exec" => {
                // RACED against the TURN token (finding 8b, round 2 — the
                // confirm / password sub-prompts `select!`ed only on the
                // SESSION teardown token: a Stop while a dialog was open
                // waited for the answer, and a confirm answered AFTER the
                // Stop still EXECUTED the elevated command). The prompts
                // now carry no deadline at all, so this turn-token race is
                // the ONLY thing that settles a Stop promptly.
                // THE ONE arm in this `match` that can answer `true` on EITHER
                // flag, and the reason the tuple exists at all: a declined confirm
                // or a cancelled password entry is a PERSON'S "no", decided inside
                // `sudo_run_flow` where the permission gate cannot see it, and a
                // command that was confirmed, credentialed and RUN is a verdict on
                // the PROCESS and not on the arguments. Both flags ride out of the
                // flow rather than being read off the flow's sentence. The cancel
                // arm answers `false` on both because a Stop is excluded one layer
                // up, by the predicate's `turn.is_cancelled()` half.
                tokio::select! {
                    r = sudo_run_flow(
                        &self.session_id,
                        &tc.id,
                        "native",
                        &tc.arguments,
                        &self.sink,
                        &self.sudo.runner,
                        &self.sudo.pending_sudo,
                        &self.sudo.sudo_password,
                        &self.cancel,
                    ) => r,
                    _ = turn.cancelled() => (Self::sudo_cancelled_result(), false, false),
                }
            }
            "ask" => {
                // An `ask` ANSWER is not a refusal, and `ask_flow`'s only
                // `is_error` arm is an UNUSABLE payload — the engine refusing a
                // malformed call, which IS a re-send instruction. So `false`.
                // (An unanswered/cancelled `ask` is excluded by the predicate's
                // `turn.is_cancelled()` half, one layer up.)
                let result = crate::harness::ask::ask_flow(
                    &self.pending_bridge,
                    &self.sink,
                    &self.session_id,
                    &tc.arguments,
                    &tc.id,
                    turn,
                )
                .await;
                (result, false, false)
            }
            "list_agents" => (self.list_agents_tool().await, false, false),
            "mcp" => {
                // RACED against the TURN token (finding 8b, round 2 — a Stop
                // mid-mcp-call cancels the in-flight request + kills the stdio
                // child; the flow's internal `cancel` is the TURN token too).
                let result = tokio::select! {
                    r = mcp_tool(&self.mcp, &tc.arguments, turn) => r,
                    _ = turn.cancelled() => Self::cancelled_tool_result(),
                };
                (
                    offload_oversized_tool_result(
                        self.permissions.tool_results_dir.as_deref(),
                        result,
                    ),
                    false,
                    false,
                )
            }
            "codemode" => {
                // The `&mut self` here is exactly WHY the bridge takes `&AgentLoop`
                // and dispatches nested built-ins through `execute_tool` on a
                // CLONED `ToolCtx`: a script's nested call cannot re-enter this
                // method, so the gate corridor is re-implemented in
                // `loop/codemode.rs` against `&self` instead of reused from here.
                // The engine is per-call (no field on the loop) and the turn token
                // is the one cancellation authority.
                // The bridge's own refusals (a disabled tool, an unknown param,
                // the interactive `mcp auth` action) are the ENGINE refusing.
                // A nested call's gate denial lands in the script's row, not in
                // this batch's refusal vector, and `run_nested` marks it there.
                let result = crate::harness::r#loop::codemode::exec_codemode(
                    self,
                    &tc.id,
                    &tc.arguments,
                    turn,
                )
                .await;
                (
                    offload_oversized_tool_result(
                        self.permissions.tool_results_dir.as_deref(),
                        result,
                    ),
                    false,
                    false,
                )
            }
            // The ENGINE refusing an unreachable name — a re-send instruction.
            other => (
                ToolResult {
                    content: vec![ContentBlock::Text {
                        text: format!("unknown tool: {other}"),
                    }],
                    details: None,
                    is_error: true,
                },
                false,
                false,
            ),
        }
    }

    /// Whether `name` passes the `enabled_tools` filter (`None` = all
    /// enabled). The logic lives in `harness::dispatch` (no loop state).
    pub(super) fn is_tool_enabled(&self, name: &str) -> bool {
        crate::harness::dispatch::is_tool_enabled(self.enabled_tools(), name)
    }

    /// `subagent` dispatch — the thin wrapper that supplies the loop's
    /// fields; the dispatch flow itself lives in `harness::dispatch`.
    ///
    /// `&self`, NOT `&mut self`, and the child's cost comes back as the second
    /// half of the return value rather than being folded here: the CONCURRENT
    /// batch in `run_tool_batch` calls this through a shared borrow (`me`) so
    /// several children can be in flight at once, and a `&mut self` fold inside
    /// those futures is not expressible. The CALLER folds — `run_tool_batch` at
    /// the point it consumes each outcome, `dispatch_tool` on the sequential
    /// path — which is also where the fold's frame gets its order: one frame
    /// per child, in the batch's tool-call order.
    pub(super) async fn dispatch_subagent(
        &self,
        params: &Value,
        turn: &CancellationToken,
    ) -> (ToolResult, Option<f64>) {
        self.dispatch_subagent_with_close(params, turn, None).await
    }

    /// [`Self::dispatch_subagent`], plus the per-child EARLY CLOSE the
    /// concurrent batch needs.
    ///
    /// `on_close` is called the instant this child's outcome is in hand, with
    /// the `ToolResult` that outcome produced. The caller passes it only on the
    /// CONCURRENT path (`run_tool_batch`), where a finished child would
    /// otherwise sit at the `join_all` barrier with its card still spinning; the
    /// sequential path (`dispatch_tool`) passes `None`, because there the close
    /// follows a few statements later with nothing in between.
    ///
    /// The callback closes the row and NOTHING else. In particular it does not
    /// fold the child's cost: that needs `&mut self` (`fold_child_cost`), which
    /// these futures cannot hold, and the fold stays in `run_tool_batch`'s
    /// sequential loop where its frame order is the batch's tool-call order.
    pub(super) async fn dispatch_subagent_with_close(
        &self,
        params: &Value,
        turn: &CancellationToken,
        on_close: Option<&(dyn Fn(&ToolResult) + Send + Sync)>,
    ) -> (ToolResult, Option<f64>) {
        // Computed per dispatch (the registry is loop state, and this is the only
        // consumer): the resolver needs the parent's HOST names so a definition's
        // `tools:` list can narrow TO a host verb. Binding it first is a
        // readability choice — the field is an owned `Vec<String>`.
        let host_tool_names = self.host_tool_names();
        crate::harness::dispatch::dispatch_subagent_with_close(
            self.subagent.as_ref(),
            &crate::harness::dispatch::SubagentParent {
                session_id: &self.session_id,
                directories: crate::harness::dispatch::ParentDirectories {
                    identity: &self.identity_cwd,
                    execution: &self.space_cwd,
                },
                model: &self.model,
                enabled_tools: self.enabled_tools(),
                sink: &self.sink,
                catalog: &self.catalog,
                agent_overrides: self.packaged_agent_overrides.as_ref(),
                host_tool_names,
            },
            params,
            turn,
            on_close,
        )
        .await
    }

    /// The `list_agents` tool result: one line per discovered Agent
    /// definition (ADR 0020), or `"none"`.
    ///
    /// The `tools:` note is the EFFECTIVE set a child would get, not the
    /// frontmatter verbatim — this is a CAPABILITY view for choosing an agent,
    /// not a promise about a specific dispatch (the per-dispatch answer is
    /// `ResolvedLaunch`; do not "fix" this into one).
    pub(super) async fn list_agents_tool(&self) -> ToolResult {
        let agents =
            archimedes_codes_harness_coding::agents::discover_agents(Some(&self.space_cwd));
        let text = if agents.is_empty() {
            "none".to_string()
        } else {
            agents
                .iter()
                .map(|a| {
                    let description = a.description.replace('\n', " ");
                    let mut line = format!("{} ({}): {}", a.name, a.scope, description);
                    let mut notes: Vec<String> = Vec::new();
                    if let Some(m) = &a.model {
                        notes.push(format!("model: {m}"));
                    }
                    if let Some(t) = &a.thinking {
                        notes.push(format!("thinking: {t}"));
                    }
                    // An EMPTY frontmatter list is unreachable here —
                    // `parse_tools` normalizes `[]` and `""` to `None` — so the
                    // guard is the honest shape of the rule and not a live
                    // branch: the refusal sentence claims the frontmatter NAMED
                    // something and none of it survives.
                    if let Some(t) = a.tools.as_ref().filter(|t| !t.is_empty()) {
                        let (kept, dropped) = self.effective_child_tools(t);
                        notes.push(if kept.is_empty() {
                            // The narrowing gate REFUSES a dispatch whose tool
                            // list empties, so say it HERE — an empty `tools:`
                            // would read as "all tools" everywhere else.
                            "tools: (none available — a dispatch to this agent \
                             would be refused)"
                                .to_string()
                        } else if dropped.is_empty() {
                            format!("tools: {}", kept.join(", "))
                        } else {
                            let losses: Vec<String> = dropped
                                .iter()
                                .map(|lost| format!("{lost}: not available"))
                                .collect();
                            format!("tools: {} ({})", kept.join(", "), losses.join(", "))
                        });
                    }
                    if !notes.is_empty() {
                        line.push_str(&format!(" [{}]", notes.join(", ")));
                    }
                    line
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        ToolResult {
            content: vec![ContentBlock::Text { text }],
            details: None,
            is_error: false,
        }
    }

    /// The `tools:` a child of this session would ACTUALLY receive: the
    /// definition's frontmatter names run through the SAME three rules `narrow`
    /// applies in `harness::launch`, in the SAME order — strip `subagent` /
    /// `list_agents` (no layer may hand a child a delegation route), keep names
    /// the COMPOSED set carries (`tool_specs()` ⊎ [`AgentLoop::host_tool_names`]),
    /// then keep names that pass [`AgentLoop::is_tool_enabled`] (`None` = all).
    ///
    /// Returns `(survivors, losses)` in frontmatter order. The two are reported
    /// apart because the note names the loss: a verb the child cannot get must
    /// never print as a verb it can.
    fn effective_child_tools(&self, names: &[String]) -> (Vec<String>, Vec<String>) {
        let specs = super::tool_specs();
        let host = self.host_tool_names();
        let mut kept: Vec<String> = Vec::new();
        let mut dropped: Vec<String> = Vec::new();
        for name in names {
            // The strip is FIRST and UNCONDITIONAL (a guard, not a filter), and
            // the membership test is the COMPOSED set — a host verb is not in
            // the table and would otherwise be reported lost.
            let known = name != "subagent"
                && name != "list_agents"
                && (specs.iter().any(|s| s.name == *name)
                    || host.iter().any(|host_name| host_name == name));
            if known && self.is_tool_enabled(name) {
                kept.push(name.clone());
            } else {
                dropped.push(name.clone());
            }
        }
        (kept, dropped)
    }
}

impl AgentLoop {
    /// (Context-controls Task 4) Set the session's saved-output directory
    /// (`<app_data_dir>/tool-results/<session-id>/`) and append it to the
    /// read boundary so `read`/`grep` can recover saved output under
    /// Sandboxed reads. Called by `default_build_loop` before the first
    /// dispatch (setter pattern, no new positional parameter).
    ///
    /// ONLY this session directory is added — never the parent `tool-results/`
    /// root. The directory is CREATED (owner-only modes where supported) if
    /// missing, then canonicalized with symlink-escape rejection. An
    /// uncanonicalizable or symlinked path is not added (fail closed).
    /// Sandboxed Bash is NOT granted saved-output access — recovery uses
    /// `read`/`grep`.
    ///
    /// The directory is created HERE (not lazily in `write_unique`) so that
    /// the boundary and the save path agree: if the directory cannot be
    /// created and canonicalized safely, `tool_results_dir` stays `None` and
    /// the receipt policy falls back to a bounded inline excerpt. This
    /// prevents the inconsistent state where `write_unique` later creates a
    /// directory that is NOT in the read boundary — producing a saved file
    /// that `read`/`grep` cannot recover.
    ///
    /// `None` leaves the boundary unchanged and the receipt policy falls back
    /// to a bounded inline excerpt (the fixture / old-envelope posture).
    pub fn set_tool_results_dir(&mut self, dir: Option<std::path::PathBuf>) {
        let canonical = dir.and_then(|d| resolve_tool_results_dir(&d));
        if let Some(ref c) = canonical {
            if !self.permissions.read_boundary.contains(c) {
                self.permissions.read_boundary.push(c.clone());
            }
        }
        self.permissions.tool_results_dir = canonical;
    }
}

/// Resolve a tool-results directory to a canonical, symlink-safe path.
///
/// SECURITY ORDER (fail closed at every step — no write occurs through an
/// untrusted symlinked ancestor):
///
/// 1. Make the path absolute and normalize `.`/`..` lexically (no filesystem
///    access — `canonicalize()` would follow symlinks and is NOT safe here).
/// 2. Walk UP from the target to find the nearest EXISTING ancestor. That
///    ancestor must not itself be a symlink (`symlink_metadata` does not
///    follow links). Canonicalize the ancestor and require the canonical
///    form to equal the lexical form — if any ancestor of the ancestor is a
///    symlink, the paths differ and we reject.
/// 3. For every component between the existing ancestor and the target,
///    verify it does not exist OR exists and is not a symlink. If any
///    existing component is a symlink, reject — we must not create the
///    missing directories through it.
/// 4. ONLY NOW create the missing directories (owner-only modes).
/// 5. Re-canonicalize the full path and require it to equal the lexical
///    form. If it differs, a symlink was introduced — reject.
///
/// Returns `None` on any failure (fail closed: the caller leaves
/// `tool_results_dir` unset and the receipt policy falls back to a bounded
/// inline excerpt).
///
/// WINDOWS VERBATIM PREFIX: `canonicalize()` on Windows returns paths with
/// the `\\?\` prefix (e.g. `\\?\C:\Users\…`), while the lexical forms
/// (`normalized`, `ancestor`) are ordinary paths (`C:\Users\…`). A raw
/// `canon != lexical` comparison would therefore ALWAYS differ on Windows,
/// rejecting every legitimate directory. [`canonical_paths_equal`] strips
/// the verbatim prefix from the canonical side before comparing, so the
/// symlink-detection semantics (differ ⇒ symlinked ancestor ⇒ reject) are
/// preserved on every platform.
fn resolve_tool_results_dir(d: &std::path::Path) -> Option<std::path::PathBuf> {
    // Step 1: absolute + lexical normalization of `.` and `..`.
    let absolute = if d.is_absolute() {
        d.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(d)
    };
    let normalized = normalize_lexically(&absolute);

    // Step 2: find the nearest existing ancestor, collecting the missing
    // components on the way up.
    let mut ancestor = normalized.clone();
    let mut missing: Vec<std::ffi::OsString> = Vec::new();
    loop {
        match ancestor.symlink_metadata() {
            Ok(meta) => {
                // The ancestor exists and must NOT be a symlink itself.
                if meta.file_type().is_symlink() {
                    return None;
                }
                // Canonicalize the ancestor. Since we verified it is not a
                // symlink, this is safe — but we still require the canonical
                // form to match, which detects symlinked ancestors ABOVE it.
                let canon = ancestor.canonicalize().ok()?;
                if !canonical_paths_equal(&canon, &ancestor) {
                    return None;
                }
                break;
            }
            Err(_) => {
                // Does not exist — pop it and record the component name.
                let name = ancestor.file_name()?.to_os_string();
                if !ancestor.pop() {
                    return None; // reached filesystem root with nothing existing
                }
                missing.push(name);
            }
        }
    }

    // Step 3: verify every existing component between the ancestor and the
    // target is not a symlink. Walk DOWN from the ancestor, re-building the
    // path component by component.
    let mut current = ancestor.clone();
    for name in missing.iter().rev() {
        current.push(name);
        if let Ok(meta) = current.symlink_metadata() {
            if meta.file_type().is_symlink() {
                // An existing component is a symlink — we must not create
                // anything through it.
                return None;
            }
        }
        // If it doesn't exist, that's fine — we'll create it below.
    }

    // Step 4: create the missing directories (owner-only where supported).
    // At this point we have verified no existing component is a symlink, so
    // create_dir_all cannot be tricked into writing through one.
    create_owner_dir_for_tool_results(&normalized).ok()?;

    // Step 5: re-canonicalize the full path and require it to match the
    // lexical form exactly. Any difference means a symlink was introduced
    // (e.g. a race) — reject.
    let canon = normalized.canonicalize().ok()?;
    if !canonical_paths_equal(&canon, &normalized) {
        return None;
    }
    Some(canon)
}

/// Compare a canonicalized path against a lexical form, tolerating the
/// Windows verbatim (`\\?\`) prefix that `canonicalize()` prepends and,
/// for drive paths, only the drive letter's case normalization.
///
/// On Windows, `Path::canonicalize()` returns verbatim paths
/// (`\\?\C:\Users\…`, `\\?\UNC\server\share\…`) while the lexical forms
/// built by `normalize_lexically` are ordinary (`C:\Users\…`,
/// `\\server\share\…`). A raw `==` would report a difference on EVERY
/// Windows path, turning the symlink check into a permanent rejection.
/// Strip the verbatim prefix from the canonical side's string form before
/// comparing. After prefix stripping, the comparison is case-sensitive
/// except for the drive letter itself: `canonicalize()` may lowercase that
/// letter, but a symlink or junction whose target differs only by the case
/// of another component must still be rejected. On Unix the prefix never
/// appears and this is a plain case-sensitive equality check.
fn canonical_paths_equal(canon: &std::path::Path, lexical: &std::path::Path) -> bool {
    if canon == lexical {
        return true;
    }
    #[cfg(windows)]
    {
        let canon_str = canon.to_string_lossy();
        let lexical_str = lexical.to_string_lossy();
        // Strip the verbatim prefix: `\\?\` for drive paths,
        // `\\?\UNC\` for UNC paths (which maps to `\\`).
        let stripped = canon_str
            .strip_prefix("\\\\?\\UNC\\")
            .map(|rest| format!("\\\\{rest}"))
            .or_else(|| canon_str.strip_prefix("\\\\?\\").map(str::to_string));
        match stripped {
            Some(s) => windows_paths_equal_with_drive_case_tolerance(&s, lexical_str.as_ref()),
            None => false,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (canon, lexical);
        false
    }
}

/// Compare paths after the Windows verbatim prefix has been removed. Only
/// the spelling of the drive letter is case-insensitive; every other byte,
/// including every path component, must match exactly.
#[cfg(windows)]
fn windows_paths_equal_with_drive_case_tolerance(canon: &str, lexical: &str) -> bool {
    if canon == lexical {
        return true;
    }
    let canon_bytes = canon.as_bytes();
    let lexical_bytes = lexical.as_bytes();
    canon_bytes.len() == lexical_bytes.len()
        && canon_bytes.len() > 2
        && canon_bytes[1] == b':'
        && lexical_bytes[1] == b':'
        && canon_bytes[0].eq_ignore_ascii_case(&lexical_bytes[0])
        && canon.get(2..) == lexical.get(2..)
}

/// Normalize a path lexically: resolve `.` and `..` components WITHOUT
/// touching the filesystem. This is safe to call on paths that may not
/// exist and does not follow symlinks.
fn normalize_lexically(p: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Create a directory (and parents) with owner-only permissions where
/// supported, for the session's tool-results directory. Shares the
/// owner-only mode policy with `saved_outputs::create_owner_dir`.
///
/// CALLER CONTRACT: the caller must have already verified (via
/// [`resolve_tool_results_dir`]) that no existing ancestor or component of
/// `dir` is a symlink. Calling this directly on an untrusted path can write
/// through a symlinked ancestor.
fn create_owner_dir_for_tool_results(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Best-effort: chmod the leaf dir to owner-only. Failure to chmod is
        // not fatal (the dir may be shared), but the FILE mode is still 0600.
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> archimedes_codes_harness_core::test_support::ScratchDir {
        // Use a canonical temp root: on macOS the raw `temp_dir()` can contain
        // the system `/var` symlink, which is unrelated to the fixture under
        // test and would otherwise make the resolver reject before it reaches
        // the intended leaf or ancestor link.
        let base = std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory exists");
        archimedes_codes_harness_core::test_support::ScratchDir::in_dir(
            &base,
            "tool-results-test-",
            tag,
        )
        .expect("a scratch directory can be created below the canonical temp root")
    }

    #[test]
    fn resolve_creates_a_nonexistent_directory_and_returns_canonical_path() {
        let base = scratch("nonexistent");
        let target = base.path().join("tool-results").join("session-abc");
        assert!(!target.exists(), "the target must not exist yet");

        let resolved = resolve_tool_results_dir(&target).expect("should resolve");
        assert!(target.exists(), "the directory was created");
        assert_eq!(resolved, target.canonicalize().unwrap());
        // The resolved path equals the lexical path (no symlinks involved).
        assert_eq!(resolved, target);
    }

    #[test]
    fn resolve_existing_real_directory_returns_its_canonical_form() {
        let base = scratch("existing");
        let target = base.path().join("session-abc");
        std::fs::create_dir_all(&target).unwrap();
        let resolved = resolve_tool_results_dir(&target).expect("should resolve");
        assert_eq!(resolved, target.canonicalize().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_rejects_a_symlinked_leaf() {
        let base = scratch("symlink-leaf");
        let real = base.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = base.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        assert!(
            resolve_tool_results_dir(&link).is_none(),
            "a symlinked leaf must be rejected (fail closed)"
        );
        // The real directory was NOT modified and no directory was created
        // through the symlink.
        assert!(!real.join("session-abc").exists());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_rejects_a_symlinked_ancestor_and_creates_nothing_through_it() {
        let base = scratch("symlink-ancestor");
        let real_parent = base.path().join("real-parent");
        std::fs::create_dir_all(&real_parent).unwrap();
        let link_parent = base.path().join("link-parent");
        std::os::unix::fs::symlink(&real_parent, &link_parent).unwrap();
        let target = link_parent.join("session-abc");

        assert!(
            resolve_tool_results_dir(&target).is_none(),
            "a symlinked ancestor must be rejected — we must not create \
             directories through it"
        );
        // CRITICAL: the directory must NOT have been created through the
        // symlink (i.e. under real-parent).
        assert!(
            !real_parent.join("session-abc").exists(),
            "no directory was created through the symlinked ancestor"
        );
        assert!(!target.exists(), "the target was never created");
    }

    #[cfg(unix)]
    #[test]
    fn resolve_rejects_a_symlinked_intermediate_component() {
        let base = scratch("symlink-intermediate");
        // base/real/session exists; base/link -> base/real
        let real = base.path().join("real");
        std::fs::create_dir_all(real.join("session-abc")).unwrap();
        let link = base.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        // target goes THROUGH the symlinked intermediate: link/session-xyz
        let target = link.join("session-xyz");

        assert!(
            resolve_tool_results_dir(&target).is_none(),
            "a symlinked intermediate component must be rejected"
        );
        assert!(
            !real.join("session-xyz").exists(),
            "nothing was created through the symlink"
        );
    }

    #[test]
    fn resolve_handles_dotdot_and_dot_lexically() {
        let base = scratch("dotdot");
        let target = base
            .path()
            .join("a")
            .join("..")
            .join("b")
            .join(".")
            .join("session-abc");
        // The lexical path normalizes to base/b/session-abc.
        let resolved = resolve_tool_results_dir(&target).expect("should resolve");
        let expected = base.path().join("b").join("session-abc");
        assert!(expected.exists(), "the normalized directory was created");
        assert_eq!(resolved, expected.canonicalize().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_sets_owner_only_mode_on_created_directory() {
        use std::os::unix::fs::PermissionsExt;
        let base = scratch("mode");
        let target = base.path().join("session-abc");
        let _ = resolve_tool_results_dir(&target).expect("should resolve");
        let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode & 0o077,
            0,
            "group/other have no permissions on the tool-results dir: {mode:o}"
        );
    }

    #[test]
    fn create_owner_dir_for_tool_results_creates_parents() {
        let base = scratch("parents");
        let nested = base.path().join("a").join("b").join("c");
        assert!(!nested.exists());
        let result = create_owner_dir_for_tool_results(&nested);
        assert!(
            result.is_ok(),
            "create_dir_all should create parents: {result:?}"
        );
        assert!(nested.exists(), "the nested directory now exists");
    }

    // ── canonical_paths_equal: Windows verbatim prefix tolerance ───────

    #[test]
    fn canonical_paths_equal_plain_equality_on_all_platforms() {
        let p = std::path::PathBuf::from("/tmp/foo");
        assert!(canonical_paths_equal(&p, &p));
    }

    #[test]
    fn canonical_paths_equal_difference_is_not_tolerated() {
        // A genuine difference (symlink, different directory) must still
        // be detected — the tolerance is ONLY for the verbatim prefix.
        let a = std::path::PathBuf::from("/tmp/real");
        let b = std::path::PathBuf::from("/tmp/link");
        assert!(!canonical_paths_equal(&a, &b));
    }

    #[cfg(windows)]
    #[test]
    fn canonical_paths_equal_strips_the_verbatim_prefix() {
        // Windows canonicalize() returns \\?\C:\… while the lexical form
        // is C:\…. The comparison must tolerate that difference.
        let canon = std::path::PathBuf::from("\\\\?\\C:\\Users\\test\\dir");
        let lexical = std::path::PathBuf::from("C:\\Users\\test\\dir");
        assert!(
            canonical_paths_equal(&canon, &lexical),
            "the verbatim prefix must be stripped before comparing"
        );
    }

    #[cfg(windows)]
    #[test]
    fn canonical_paths_equal_tolerates_lowercase_drive_letter() {
        // Windows canonicalize() may normalize the drive letter to
        // lowercase (c:\… instead of C:\…). The comparison must tolerate
        // this case difference after prefix stripping.
        let canon = std::path::PathBuf::from("\\\\?\\c:\\Users\\test\\dir");
        let lexical = std::path::PathBuf::from("C:\\Users\\test\\dir");
        assert!(
            canonical_paths_equal(&canon, &lexical),
            "a lowercase drive letter must be tolerated after prefix stripping"
        );
    }

    #[cfg(windows)]
    #[test]
    fn canonical_paths_equal_rejects_case_difference_in_drive_path_component() {
        // The drive letter is the sole case tolerance. A symlink or junction
        // whose target differs only by component case must not compare equal.
        let canon = std::path::PathBuf::from("\\\\?\\C:\\Users\\Test\\dir");
        let lexical = std::path::PathBuf::from("C:\\Users\\test\\dir");
        assert!(
            !canonical_paths_equal(&canon, &lexical),
            "a case-different path component must still be detected"
        );
    }

    #[cfg(windows)]
    #[test]
    fn canonical_paths_equal_rejects_case_difference_in_unc_path() {
        // UNC paths receive prefix stripping, not arbitrary component-case
        // tolerance.
        let canon = std::path::PathBuf::from("\\\\?\\UNC\\SERVER\\share\\dir");
        let lexical = std::path::PathBuf::from("\\\\server\\share\\dir");
        assert!(
            !canonical_paths_equal(&canon, &lexical),
            "UNC path component case differences must be rejected"
        );
    }

    #[cfg(windows)]
    #[test]
    fn canonical_paths_equal_strips_the_verbatim_unc_prefix() {
        let canon = std::path::PathBuf::from("\\\\?\\UNC\\server\\share\\dir");
        let lexical = std::path::PathBuf::from("\\\\server\\share\\dir");
        assert!(
            canonical_paths_equal(&canon, &lexical),
            "the UNC verbatim prefix must map to \\\\"
        );
    }

    #[cfg(windows)]
    #[test]
    fn canonical_paths_equal_still_rejects_a_real_difference_on_windows() {
        let canon = std::path::PathBuf::from("\\\\?\\C:\\Users\\test\\real");
        let lexical = std::path::PathBuf::from("C:\\Users\\test\\link");
        assert!(
            !canonical_paths_equal(&canon, &lexical),
            "a genuine path difference must still be detected"
        );
    }

    #[cfg(windows)]
    #[test]
    fn canonical_paths_equal_still_rejects_a_different_path_on_windows() {
        // A different directory name still compares unequal. Case tolerance
        // is limited to the drive letter and never hides another difference.
        let canon = std::path::PathBuf::from("\\\\?\\C:\\Users\\test\\real");
        let lexical = std::path::PathBuf::from("C:\\Users\\test\\other");
        assert!(
            !canonical_paths_equal(&canon, &lexical),
            "a different path component must still be detected"
        );
    }
}
