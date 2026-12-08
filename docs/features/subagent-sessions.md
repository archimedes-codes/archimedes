---
status: live
last-verified: 2026-12-08
verified-by: >-
  2026-12-08: the new § The collapsed header's aggregate, the new § Known gaps, and the THREE
  corrections inside § Presentation and § Side pane todo boards, all measured on this tree at implement
  time. NO COMMIT HASH IS CITED (ADR 0125 §1 — a branch-local hash is never the citation, and this
  branch squash-merges), so the anchor is FILES AND SYMBOLS: `src/components/SubagentDelegatingCard.tsx`
  (`headerSummary`, `summaryKey`, the two per-key selectors, `const [open, setOpen] = useState(false)`,
  the `getActivityDisplay(…, sessionMessages, now)` call inside `SubagentRow`),
  `src/components/ToolCallCardHeader.tsx` (the optional `summaryOverride` prop and the summary `<span>`
  it threads into), `src/lib/toolHeaderSummary.ts` (`summarizeToolCallHeader`'s `case "subagent"`),
  `src/lib/subagentActivity.ts` (`currentToolTitle`, `inFlightToolRow`, `isOpenToolCall`),
  `src/lib/toolOutput.ts` (`formatDuration` — read, and the `Nh` claim in its doc comment is recorded as
  a gap rather than fixed here), `src/store/interactive.ts` (`applyTodoUpdate`,
  `applyTodoClear`, `dismissSession` — the todos writers named in § The collapsed
  header's aggregate),
  `src/hooks/useChecklists.ts` (`checklistsOf`, `useChecklists`), and
  `src/components/SubagentDelegatingCard.headerSummary.test.tsx`. COMMANDS RUN, output as written:
  `grep -rn "todoBoardsOf\|useTodoBoards" src/ | wc -l` gives **0** — the two symbols this file named
  for the child-board join exist NOWHERE in `src/`, and `grep -rn "export function checklistsOf\|export
  function useChecklists" src/hooks/useChecklists.ts` gives the two real ones; the doc's "open by
  default" claim was falsified by `useState(false)` in the card and by `SubagentDelegatingCard.test.tsx`'s
  own `expandCard()` helper, whose comment already said the card defaults to collapsed; and the
  "resolves only from each card's own `rawOutput.details`" claim was falsified by reading
  `SubagentRow`'s `getActivityDisplay` call, whose second argument is the per-child transcript
  (`useSessions((s) => s.messages[row.sessionId])`), not a `details` projection. RUN GREEN in the same
  sitting: `npx vitest run src/components/SubagentDelegatingCard.headerSummary.test.tsx` (**10 passed**),
  `src/components/SubagentDelegatingCard.test.tsx` (**32 passed**, at 8 consecutive runs),
  `src/components/MessageBubble.test.tsx`
  (**35 passed**, with ZERO edits — the aggregate legitimately appears at its seeded-child site and
  stays green), `src/lib/themeTokens.test.ts` (**127 passed**, the `toBe(19)` muted-utility total
  unchanged because the aggregate renders through the header's EXISTING span),
  `src/components/ToolCallCard.test.tsx` (**60**), `src/components/lib/transcriptRow.test.tsx`
  (**12**), `src/lib/toolDetailsRegistry.test.ts` (**39**); plus `npx tsc --noEmit`, `pnpm build` and
  `bash scripts/check-file-size.sh` (exit 0, `SubagentDelegatingCard.test.tsx` at **961** code
  lines against the 1,000-line test gate — the pair sums to **1,249** once this pass's own edit is
  counted, so the gate trips whether it is read per file or as a sum). THE TRIPLE behind those two
  numbers, each anchor a commit this branch can name and each re-measured by the repo's OWN
  instrument (`grep -vcE '^[[:space:]]*(//|\*|/\*|$)' <file>`) rather than copied from another
  stamp: `SubagentDelegatingCard.test.tsx` measured **950** at the branch point `58807817`, **955**
  at the feature commit `a1e941b8`, and **961** at the fix pass `c86cc4ff` — and no later commit
  touched it, so it is **961** at HEAD too; this pass's own edits moved it NOT AT ALL. The sibling
  `SubagentDelegatingCard.headerSummary.test.tsx` did not exist at the branch point (the
  instrument's whole-file reading of an absent path is **0**, which is absence and NOT a
  measurement), so its first figure is **248** at `a1e941b8`, **287** at `c86cc4ff`, and **288** at
  HEAD after this pass's one new assertion — so the pair stands at **1,249** against the 1,000-line
  test gate, and folding the sibling into `SubagentDelegatingCard.test.tsx` would put **1,249** in
  one file. That SUM, not headroom inside the 1,000, is why the new tests are a
  dotted sibling file. The full `pnpm test` was NOT run here; the
  orchestrator owns that gate.
  UPDATED BY THE SAME REVIEW PASS, same day, three commits later: the sibling grew from
  **288** to **338** code lines when the P1 review finding added three pins (the task-text
  fallback, the identity gate's other direction, and the closed child with no metrics), so the
  pair now stands at **1,299** — while `SubagentDelegatingCard.test.tsx` is UNCHANGED at **961**
  and NEITHER file is ledgered, so the per-file verdict against the 1,000-line test gate is the
  only one `scripts/check-file-size.sh` enforces (re-run at that tree, exit 0). The SUM above is
  a reader's hazard note and NOT a gate; recorded so the two figures are never read as one
  number. Instrument, both files: `grep -vcE '^[[:space:]]*(//|\*|/\*|$)' <file>`.
  THE THREE TRANSCRIPT FIGURES quoted in the aggregate's gate comment (mean 179 frames, p90 338, max
  1,009) and the `0 of 2,086` persisted-frame figure behind "one child per call" are CARRIED from
  `docs/research/subagent-delegating-header-summary-text.md`, which measured them; they are not
  re-measured by this stamp. Every other stamp below is RE-READ and NOT re-measured.

  AND THE PART OF THIS CHANGE THAT IS NOT IN THE PLAN, recorded because a future reader cannot
  reconstruct it from the diff: `SubagentDelegatingCard.test.tsx` was FLAKY once the aggregate landed —
  the same file alternating between 32 passed and 1-3 failures across consecutive runs, while the same
  tree at HEAD was 6/6 green. The cause is NOT a leak and isolation does not fix it; it is RTL's TEXT
  MATCHING RULE. `getNodeText` (in `@testing-library/dom`) builds a node's text from its TEXT-NODE
  CHILDREN ONLY, so a node matches when those concatenate to the needle — and segment 1 of the new
  aggregate IS the agent name, so the header's summary span can carry the SAME string a name pin
  looks for. WHICH string it carries depends on the clock arm: the card's `now` is
  `useState(() => Date.now())` and `addSession` stamps `startedAt` BEFORE mount, so within a test's
  synchronous body `now - startedAt` is sub-millisecond and the span reads `"<name> · <0.1s"` — or,
  when the span is exactly 0 and the `durationMs > 0` guard skips the segment, bare `"<name>"`, which
  a BARE needle then matches and yields two nodes. Changed in consequence: the THREE name pins
  (`"coder"`, `"subagent"`, `"reviewr"`) are single-node `getByText` calls SCOPED to the directory
  row's own class, `span.text-foreground` — CSS class tokens are exact, so that selector cannot match
  the header's `text-foreground-subtlest` summary span in EITHER clock case, and the pin is immune to
  both. (An earlier revision of this stamp attributed the alternation to the 1 s tick and to a probe
  that concluded a `selector` scope could not help; both were wrong — the tick never fires inside a
  synchronous test, and the probe tested the `<button>`, whose text lives in element children,
  instead of the summary span.) Two hygiene fixes ride along and are explicitly NOT that fix: the
  file's root `beforeEach` now calls `resetStores()` (`src/test/resetStores.ts`) instead of a
  hand-written `dismiss`-every-entry loop — the loop reset `useSubagents.entries` only, so
  `useSessions.messages`
  and `useInteractive.todos` leaked between tests, which the aggregate's two new reads would
  otherwise have turned into a `Todo: n/m` segment in a LATER test's header — and the file now calls
  `cleanup()` in an `afterEach` (~55 sibling test files do the same).
  2026-12-07: the new § Presentation paragraph and the two corrected bullets in the sibling
  `tool-card-zcode-style.md` (the second file carries NO front matter and so makes no claim of its
  own) — measured on this tree, in the worktree
  `archimedes-subagent-transcript-ungroup-impl` on `feature/subagent-transcript-ungroup`, on the tree
  carrying the `flat` change and the five leak-guard pins; NOT copied from the plan or the run's
  reports. NO COMMIT HASH IS CITED, deliberately: ADR 0125 §1 — a branch-local hash is never the
  citation, and this branch squash-merges, so any hash named here dangles the moment it lands, and
  the one that was named when this stamp was first written is NOT reachable from `main`. The branch
  name plus the files and symbols each measurement read is the anchor instead, which is what a
  `verified-by` stamp is for: dated provenance. Re-measured the same sitting (the first pass of this
  stamp had shipped three figures that were false on the tree it claimed to measure — see the
  2026-12-07 re-measure note below). READ, not executed, of `src/lib/toolGroups.ts` (`CHANGE_TOOLS`,
  `UNGROUPED_TOOLS`, `isWorkMessage`, both collapsing branches and the one `tools.length >= 2 && !flat`
  guard), `src/components/SubagentTranscript.tsx` (the sole `true`-passing call site and the
  `entry.status !== "running"` gate on the metrics line), `src/lib/toolOutput.ts` (`editChangeStat`'s
  `title !== "edit"` early return, `fileSummaries`), `src/components/WorkingGroupCard.tsx`
  (`Worked · N steps`, the live `Working` + latest-step line, `summarizeFileChanges`),
  `src/components/ChangesGroupCard.tsx`, `src/components/ToolCallCard.tsx` (the `files[0].path` chip),
  `src/components/SubagentDetailHost.tsx` (the `flex-1 overflow-y-auto` body and the 64 px auto-pin
  threshold), `src/components/chat/MessageList.tsx`, `src/components/chat/TranscriptUnitList.tsx` and
  `src/lib/subagentSheetLayout.test.ts` (which test lists this file as its only prose source, which is
  what makes it the ONE doc-scanning suite); and the front matter of `docs/agents/repo-gotchas.md`,
  whose front-matter rules this stamp follows.
  COMMANDS RUN, output as written: `grep -rn 'groupConsecutiveFileWrites' src/ --include=*.tsx` gives
  **six** production call sites and exactly one passing `true` (`SubagentTranscript.tsx`);
  `grep -c 'scrollToBottom\|scroll-to-bottom\|scrollToIndex'
  src/components/SubagentDetailHost.tsx src/components/chat/MessageList.tsx` gives **0** and **11**,
  and the bare word `scrollToBottom` alone is in NEITHER file — its only two occurrences in `src/` are
  `autoscrollToBottom` inside `MessageList.scroll.test.tsx`'s Virtuoso mock, so that narrower check
  reads 0-and-0 and makes the gap look absent — the instinct behind that narrower check is the right
  one, and the reason is exactly the decomposition of the **11** below, which the first pass of this
  stamp got wrong in BOTH halves. The eleven matched lines are NOT nine calls plus a testid/aria-label
  pair; they are **5 `scrollToIndex` invocations + 4 comment mentions of the symbol + 1 comment naming
  the button + 1 line carrying the `data-testid`** (the
  `data-testid="scroll-to-bottom-button"` element itself), and the
  `aria-label="Scroll to bottom"` is NOT among the eleven at all — the pattern's lowercase hyphenated
  `scroll-to-bottom` does not match `Scroll to bottom`, whose capitals and spaces are what the
  `grep -c` never sees. So of the eleven lines only **6** are code and **5** are comments — the five
  invocations plus the one `data-testid` line against the five comment lines, the gloss following from
  the decomposition just written rather than from the first pass's inverted 5-and-6 — and the
  floating control the body paragraph describes is accounted for by that ONE `data-testid` line, not
  by a testid/aria-label pair: the `aria-label` sits on the line below and is invisible to the
  instrument. Decomposing a count this way is the whole discipline — a bare corrected number is what
  rotted here, since the **9** `scrollToIndex` token lines were read as **9** invocations when **4** of
  the 9 are prose.

  2026-12-07 RE-MEASURE of this stamp's own three figures. The first pass of this stamp — the one that
  retired the two false claims in `tool-card-zcode-style.md` — shipped three figures of its own that
  were false on the very tree it claimed to measure, and all three are corrected above and in the body
  paragraph: the `scrollToIndex` invocation count (was "nine", is 5 invocations among the 9 lines that
  carry the symbol, the other 4 being prose), the decomposition of the **11** (was "nine calls plus the
  testid/aria-label pair",
  is 5 + 4 + 1 + 1 with the `aria-label` outside the pattern entirely), and the dead-path re-count
  (was inverted — see below). A figure written from a plan or from another stamp's prose is not
  measured; re-run the command at your own HEAD.

  THE DEAD PATH, re-counted honestly. The 2026-11-23 stamp below scopes one dead crate path to the BODY
  of this file. Re-counted on this sitting: the BODY has **0** occurrences, the front matter has
  **1** — that one being the older stamp's own sentence, which quotes the path and so scopes itself —
  and the WHOLE file has **1**. The first pass of this stamp had it exactly backwards, claiming
  **1** in the BODY and **0** in the front matter, and the instrument it quoted was the cause:
  `tail -n +5`, a FIXED OFFSET, piped to `grep -c`. That offset was already wrong when it was written,
  because this file's closing `---` is not at line 5 — `grep -n '^---$' docs/features/subagent-sessions.md`
  gives the two delimiters, and everything between them is the front matter. Cut on the delimiter
  instead of guessing at it, counting each delimiter as it is met and printing only the band between
  the two — so the BODY is everything after the second:
  `awk '/^---$/{n++; next} n>=2' docs/features/subagent-sessions.md | grep -c 'src-tauri/src/agent/worker/manager\.rs'`
  for the BODY (it prints **0** on this file) and
  `awk '/^---$/{n++; next} n==1' docs/features/subagent-sessions.md`
  piped to the same `grep -c` for the front matter (it prints **1**, off a cut whose first line is
  `status: live`). Both cuts were run on this
  sitting, and the BODY cut was also proved NOT vacuous — the failure mode this very stamp shipped a
  round earlier, when the command it printed for the BODY count was `awk 'f&&/^---$/{exit} f' …`, whose
  `f` is never assigned, so it prints nothing at all (0 bytes) and its `grep -c` returns 0 no matter
  what the file says: a pin that passes on the broken thing, and worse here because this stamp's own
  rule below is to RE-RUN the printed command rather than carry the number. The replacement was
  checked by injecting the path into a scratch COPY of the file's body, which moved its count 0 → 1
  while the front-matter cut stayed at 1 on the same copy, proving the two bands are disjoint and that
  the BODY cut reads real bytes. The warning the first pass gave about trusting a
  fixed offset is CORRECT advice and stays; what was wrong was obeying anything but it.
  `grep -rn 'SubagentPanel' src/` finds it **only** in a test comment describing the modal Task 1
  deleted, so `src/lib/subagentSheetLayout.test.ts` is the one suite that READS a doc and it reads the
  BODY, not this front matter — nothing in `src/` parses this file's front
  matter and no test reads `docs/` beyond that one body scan, so a green suite proves nothing here and
  the greps above are the instrument. RUN GREEN in the same sitting: `npx vitest run
  src/lib/subagentSheetLayout.test.ts` and `bash scripts/check-file-size.sh`; the full `pnpm test` was
  NOT run here, the orchestrator owns the final gate. The 2026-11-23 stamp above is RE-READ and NOT
  re-measured: the delivery-address / origin-address generalisation in "Metrics are real" and its ADR
  0117 and `fulcrum-harness` 0.6.0 citations, the `a_subagents_task_request_is_answered_in_the_child_and_not_the_parent`
  test it names, the liveness rule (ADR 0055), the client half, the persistence re-verification and the
  pre-ADR 0025 driver history are all OUT of this stamp's scope. The dead path that stamp scopes to
  the BODY of this file is re-counted ABOVE, in this stamp's own re-measure note, with the honest
  split — BODY **0**, front matter **1**, whole file **1** — and with the fixed-offset instrument that
  produced the inverted first-pass reading named and withdrawn. That note deliberately does NOT spell
  the path out again, for the reason its own sentence gives: a stamp that NAMES the path adds a
  self-reference and moves the very count it is reporting. So the numbers to carry are the ones the
  delimiter cut prints, not any figure written here — re-run `grep -n '^---$'` to find where the front
  matter ends, then the two `awk … | grep -c` above — the BODY cut and the front-matter cut — for the
  split. That is the rule the board-seam
  entry below already states: a stamp or a comment that names a needle moves the count, so RE-RUN the
  command rather than carrying the number.
  2026-11-23 pass over the addressing rule and two dead paths — the **delivery address** / **origin address** generalisation in "Metrics are real" (ADR 0117) and the corrected `worker/manager/pump.rs` and `worker/manager/mod.rs` paths are prose, so nothing here was RE-RUN and no test reads `docs/`. What was RE-READ at this HEAD — `docs/decisions/0117-*.md` in full, both `CONTEXT.md` entries, `src-tauri/Cargo.toml` pinning `fulcrum-harness` 0.6.0 at the time of that measurement (2026-11-23; the desktop now pins a later crate — this clause is dated, not current, and nothing else in this stamp was re-verified against it), and the crate extract's `worker/manager/pump.rs` (where `delivery_id` is computed) and `worker/manager/mod.rs` (where `DEFAULT_SUBAGENT_DEAD_BOUND` lives), which is what the two path fixes cite now that `src-tauri/src/agent/worker/` is a pure re-export shell with no `manager.rs`; that dead path `src-tauri/src/agent/worker/manager.rs` is GONE from the BODY prose — everything below the front-matter greps **0** for it — and this sentence is its ONLY remaining occurrence in this file, so a `grep -c` over the WHOLE file gives **1** and that 1 is this assertion quoting the very path it scopes itself to, NOT a regression (the check is therefore stated over the body, which is what was measured). The one test the new prose names, `a_subagents_task_request_is_answered_in_the_child_and_not_the_parent`, was READ in `src-tauri/tests/worker_e2e.rs` and NOT executed here, and its failing-message quote is carried from that test's own mutation note. The liveness rule (ADR 0055 — the drive's race, the `SubagentLiveness` signal, the gate-close and failure-`reason` wiring) and the client half carry their earlier stamp and were not re-measured, and the pre-ADR 0025 driver prose below stays HISTORY except for the one dead path corrected in it — the earlier stamp on that half was the `feature/harness-cost-close-out` wave-end six-command gate, measured at implement time. Re-measured the SAME sitting 2026-11-23 for one overclaim this file was carrying in the board seam's bound entry — "every path that fails to answer records an always-on `diagnostics` line" was FALSE as an unqualified universal. `grep -c "diagnostics::record(" src-tauri/src/agent/session/router.rs` gives **5** lines and FOUR call sites (re-measured 2026-11-25, and the fifth is the arm's own comment naming the census, which is exactly the trap this file's board-seam entry warns about — a comment that names a needle moves the count, so RE-RUN the command rather than carrying this number) — the trailing paren is what makes a line a call site, because the bare symbol greps **6** in that file and the extra lines are a doc comment and a test comment, not paths — and all four sit inside the `WorkerInboundEvent::HostToolCall` arm (the `TaskRequest` arm this sentence named was renamed with the frame pair by ADR 0102 / issue #183), which the arm-scoped instrument proves without a single drifting line number (`sed -n '/WorkerInboundEvent::HostToolCall {/,/WorkerInboundEvent::Exited(code)/p' src-tauri/src/agent/session/router.rs | grep -c "diagnostics::record("` gives the same **5** lines / **4** sites — the range's start pattern moved with the frame name, since `TaskRequest` no longer exists), and they cover only the four paths the arm's own comment scopes them to, its words being "every path below that fails to answer" — an unroutable child frame, a missing `WorkerManager`, a `handle_for` miss, and a `send_inbound_frame` `Err`. A panic inside the spawned answering task (the `JoinHandle` is dropped and tokio swallows it) and a `tokio::spawn` on a shutting-down runtime (the task never runs) leave NO trace. The entry then said the deadline is landed BESIDE those two rather than instead of them, and THAT WAS ALSO FALSE — corrected in the same entry the same sitting, found by reading where the bound is armed instead of trusting the paragraph it had been written into; `with_board_deadline` is awaited INSIDE the spawned future (`tokio::spawn` to `run_task_call` to `spawn_board` to `with_board_deadline`), so a task that panics or never runs never reaches it, and the **Dead bound** does not cover them either because it is disarmed while a `tool_call_id` is outstanding, which is exactly a parked child's state. Those two are covered by NEITHER mechanism and the entry now names them as the residual this seam does not close. The record claim itself is now scoped with the arm comment's OWN words — "every path below that fails to answer" — rather than paraphrased as a quotation. Nothing else in this entry was re-measured and no test reads `docs/`, so the greps above ARE the instrument. Runs in that sitting, for the sibling doc's claims — `cargo test --lib -- a_board_call an_unanswerable unroutable a_subagents a_main_frame` gives **6 passed** and `cargo test --test worker_e2e` gives **13 passed**, which is what makes it safe to say the deadline and the four `record` sites still behave as described here. The render `timeoutMs` figure the sibling `task-board-known-gaps.md` had been citing as 5000 was found to be TEST code and is corrected THERE, not here — this file never cited it.
re-verified: 2026-11-23 — the PERSISTENCE clauses only (the intro "ephemeral" parenthetical, "The driver task" steps 2/3/7 and the PRE-ADR 0025 note under it, and "Trust inheritance"), against ADR 0025 and ADR 0118; the 2026-11-23 stamp above is RE-READ and NOT re-measured — the delivery-address / origin-address generalisation in "Metrics are real", its ADR 0117 and `fulcrum-harness` 0.6.0 citations, the `a_subagents_task_request_is_answered_in_the_child_and_not_the_parent` test it names, the liveness rule (ADR 0055) and the client half are all OUT of this re-verification's scope, and the remaining in-process plumbing names in the driver-task history list are still unrepaired
---

# Subagent sessions

> **Stale below this line (parts of the Rust half).** The stamp above covers
> the **liveness** rule (ADR 0055 — the drive's race, the `SubagentLiveness`
> signal, the gate-close and failure-`reason` wiring) and the client half; it
> does NOT redeem the **pre-ADR 0025** driver prose below. The intro paragraph,
> the numbered list in "The driver task", the CHILD-RESULT tail of the "Metrics
> are real" paragraph (whose cost half has since been corrected twice over —
> first for issue #87, then for #105/#106/#107, so the #87 text alone is NOT the
> shipped final state) and the "Trust inheritance" section still describe the
> IN-PROCESS driver — a
> throwaway
> `:memory:` `Db`, the `TempFileGuard`, `NativeDeps`, `ExternalClose`,
> `agent/interactive.rs` — none of which exist under `src-tauri/src` any more
> since the drive moved Supervisor-side into `WorkerManager` (ADR 0025). Read
> them as history; the plumbing names in that list are still unrepaired,
> and a probe proves it — `grep -rn "open_throwaway_db\|TempFileGuard"
> --include='*.rs' src-tauri/src/` is exit 1 today, as are `open_temp_db`,
> `dispatch_native_inner`, `NativeDeps`, `ExternalClose` and
> `agent/interactive.rs`. **The PERSISTENCE clauses have since been
> corrected** (2026-11-23): a child's rows DO persist, in the Supervisor's
> `Db`, and ADR 0118 bounds them at 24 h. Read those clauses as shipped,
> not as history.

A **Subagent session** is a native `AgentLoop` child the desktop spawns **in
process** — the SAME in-process runtime (the main tokio runtime) and the
same shared `SessionDriver` machinery as the parent session (ADR 0011/0022) —
the external `pi` embodiment is removed (ADR 0022), so a subagent session is
always an in-process native child. The `subagent` tool's dispatch
(`dispatch_native` on the `SubagentSessionManager`) `tokio::spawn`s a driver
task that builds the child, drives its single task turn, and resolves with
the final output + metrics. Subagent sessions are **ephemeral** in the sense
that survives ADR 0025 — the child's **Worker process** is torn down and
there is no Resume — but their transcripts **are** persisted, by the
Supervisor, as a hidden `is_subagent = 1` `sessions` row plus its **stored
display rows** (`messages`) and its **provider transcript**
(`native_messages`). They are not `:memory:` and not throwaway: ADR 0025
deleted that machinery on 2026-10-04. **ADR 0118 bounds them** — once the
child is a **closed Subagent session** older than
`MAX_CLOSED_SUBAGENT_TRANSCRIPT_AGE` (24 h) its provider transcript goes
entirely and all but the newest stored display row go with it; the
`sessions` row survives. They are excluded from the one-live policy by
definition. A
subagent cannot dispatch subagents (the `subagent` tool is stripped from the
child's tool set — the recursion guard).

## Config resolution (layered: explicit > override > frontmatter > parent defaults)

The main agent's `subagent` tool takes `task` (required) + optional
`agentName` / `model` / `systemPrompt` / `tools` / `thinking` (`launch`
params). `agentName` is resolved **case-insensitively against the discovered
Agent definitions** (ADR 0020 — flat `*.md` files, space-level
`.agents/agents` + `.pi/agents` walked up to the repo root, user-level
`~/.agents/agents` + `~/.pi/agent/agents`; advertised by the `list_agents`
tool). An **unknown or omitted `agentName` is a config-less label-only
dispatch** — never an error. The layers:

- **`model`**: the explicit param, else the **settings override** (the
  `settings.json` `agentOverrides` entry for the agent's name — ADR 0066, the
  trio map that replaced ADR 0023's single-field `subagentModels` map (legacy,
  folded into it on read); read at dispatch time; a stale value degrades to the
  next layer, like the frontmatter), else the frontmatter `model`, else the
  parent's model.
  Resolved **at dispatch time against the effective catalog**
  (`EffectiveCatalog::resolve` — the base catalog + the settings' providers
  + live discovery; `NativeDeps` carries a catalog *supplier*, NOT a startup
  snapshot — the base catalog is empty after the pi-config seeding removal,
  so a named agent's `model:` must resolve against user providers). An
  explicit unknown model **fails** the dispatch (`unknown model: …`); a
  frontmatter model that resolves to nothing **degrades** to the next layer
  (a stale user file must not break a dispatch). A trailing `:<level>`
  suffix is stripped for resolution and becomes a thinking-level candidate.
- **`thinking`**: the explicit param, else the model key's `:<level>` suffix,
  else the frontmatter `thinking` (a native extension of the pi agent
  format). Validated against the model's `thinking_levels` (an empty set
  soft-passes; a mismatch is DROPPED — never sent upstream as a bogus
  `reasoning_effort`).
- **`tools`**: the explicit param VERBATIM (a non-empty set that empties out
  after the minus yields NO tools — not re-expanded, and **never gated** — this
  is the fourth route to a child's tool set and the one the Settings checkbox
  does not reach), else the frontmatter `tools` (names found in NEITHER table
  are dropped and a list that empties out is treated as absent — but since ADR
  0126 a **Host** verb named there is no longer an unknown name, because
  `narrow`'s membership set is `tool_specs()` ⊎ the parent's
  `host_tool_names`, so `tools: [write_artifact]` now yields exactly that verb),
  else the parent's `enabled_tools` (the `[]` = all harness convention — and
  since ADR 0126 that expansion is the **COMPOSED** set, the engine's
  `tool_specs()` **plus** the parent envelope's Host tools, deduped
  first-occurrence-wins, not `tool_specs()` alone) — **always minus `subagent`
  AND `list_agents`**. Since ADR 0127 there is a third step between membership
  and the answer, and it is the user's: the `Override` and `File` rungs'
  surviving names are INTERSECTED with the parent Session's `enabled_tools`
  (guard → membership → gate, in that order), so a definition can only choose
  from what the user enabled and a verb the user unchecked cannot be handed to
  a named child. **A rung the gate empties REFUSES the dispatch** — an error
  tool result naming the dropped verbs and the rung that spoke, with no child
  started — rather than falling through to the parent's set, because falling
  through would make adding a restriction grant tools; an empty `enabled_tools`
  is "no opinion" and refuses nothing, and a typo'd name is still absent, not
  refused. The guard stays FIRST and input-independent — a strip, not a filter,
  so it may not depend on the input — and the gate runs THIRD, on what
  membership left; `subagent` and `list_agents` leave whichever rung spoke.
- **system prompt**: the explicit `systemPrompt`, else the frontmatter body
  (an empty body means "no system prompt"), plus the todo-guidance line when
  the child has `manage_todo_list` (ADR 0017); `None` → no system message.

## The driver task (settle / cancel / teardown)

`dispatch_native` (and the test-only
`dispatch_native_force_temp_file`) call `dispatch_native_inner`, which
`tokio::spawn`s ONE driver task on the **main runtime** (in-process — the
oneshot is the observation point; the `JoinHandle` is detached). The task:

1. Resolves the effective catalog (step 0 — at dispatch time),
2. Opens the **throwaway child `Db`** — `:memory:` first, a temp-file
   fallback (`open_temp_db`), guarded by a `TempFileGuard` held for the
   WHOLE task (the temp file is removed on ANY exit — happy OR
   panic/early-return; the `Arc<Db>` is released FIRST so the SQLite
   connection closes before the file is removed — safe on Windows),
3. Records the child session in the throwaway `Db` (the `native_messages`
   FK — the child is ephemeral, never archived, ADR 0016),
4. Builds the child `AgentLoop` with FRESH channels / tokens (NOT the
   parent's), the `CapturingSink`, the manager's **SHARED `pending_*` maps**
   (the UI's `respond_*` searches the shared maps — fresh maps would park the
   child on a gate nobody can answer, which the liveness rule below then reads
   as a perfectly **Active** child), and `trust_db` threaded from
   `NativeDeps` (below),
5. Seeds the system message, spawns the loop, emits
   `subagent-session-started` on the parent's REAL sink (NOT the
   `CapturingSink` — the resolved `model` / `thinkingLevel` /
   `enabledTools` make the child's config observable), and sends the task
   prompt (a `SendError` preflight failure = the child died before the turn
   started → `Failed`),
6. Races: the child's **settle** vs the **Dead bound** (`dead_bound` /
   `DEFAULT_SUBAGENT_DEAD_BOUND`, the crate's `worker/manager/mod.rs` — re-exported
   desktop-side by `src-tauri/src/agent/worker/mod.rs`, which is a pure re-export
   shell) vs
   the **`SubagentCancel`** handle vs the child Worker process **exiting**
   unexpectedly (→ `Failed { reason: Crashed }`; a `settle_tx` drop → `Failed`,
   NOT `Completed`). The bound is a **self-rearming silence clock**, not a
   ceiling on the delegation: it is rearmed on EVERY frame the pump sees for
   the child and is NOT armed at all while a `tool_call_id` is outstanding, so
   an **Active Subagent** is never reaped and only a **Dead** one — silent with
   nothing in flight — is torn down and reported `Failed { reason:
   Unresponsive }` with its partial output + real usage (ADR 0055 — see
   **Liveness: Active vs Dead** below),
7. Tears down **unconditionally on EVERY exit** (session + turn tokens,
   `abort()` — the belt-and-braces for a child hung inside a provider HTTP
   read that ignores cancellation, the `events_rx` drain, the throwaway
   `Db` / temp file via the `TempFileGuard`),
8. Resolves the `SubagentOutcome` (`Completed { output, metrics }` /
   `Failed { reason, error, output, metrics }` — a cancel is
   `Failed { reason: Cancelled }`, and EVERY `Failed` carries the
   `SubagentCapture`'s partial output + real usage) and emits
   `subagent-closed` on the parent's real sink.

**Steps 1–8 are the PRE-ADR 0025 driver:** the drive now runs **Supervisor-side**
in `WorkerManager` (`dispatch_subagent` → `drive_subagent`) against a Worker
PROCESS — no throwaway `Db`, no `TempFileGuard`, no `dispatch_native_inner`. Only
step 6's race survived the move; **Liveness: Active vs Dead** below documents it. Concretely, the three steps above that
name a database describe a mechanism with no home: step 2's
`open_temp_db`/`TempFileGuard`, step 3's "records the child session in the
throwaway `Db`", and step 7's teardown of "the throwaway `Db` / temp file"
all probe exit 1. **What happens instead:** the Worker holds no `Db` at all;
the Supervisor's persister creates the child's hidden `sessions` row
(`ensure_session_row`, keyed off the payload's `sessionId` — the frame's
**origin address**, not its **delivery address**, which is ADR 0117's
distinction and the reason the child's row is the child's and not the
parent's) and writes both transcript tables from the event stream;
`src-tauri/tests/ipc.rs::a_subagent_transcript_persists_as_a_hidden_ephemeral_row`
is the pin. So the child's rows are durable from the child's first frame — and
ADR 0118 is what finally bounds them.

**Cancel — the `SubagentCancel` / `ExternalClose` pair:** despite the
`ExternalClose` type name (a harness-neutral rename survivor, ADR 0022),
this is the **native** cancel plumbing: `SubagentCancel::new_external_close`
builds one `watch` flag + one first-set-wins `CloseKind` (kind `User` set
before the flag flips); `cancel()` (idempotent) is the caller's path — a
parent turn cancel, a parent session close, or an app exit cancels the
in-flight dispatch, and the driver task's select arm sees the flipped flag
and tears the child down. A pre-aborted signal short-circuits the dispatch
before it starts.

**Metrics are real; the cost is per model CALL, and it is the provider's own
figure.** The child's own loop emits ONE `cost_update` frame for every provider
call whose usage chunk carried a cost (the `ProviderEvent::Usage` arm of
`loop/turn.rs` → `emit_cost_update` in `loop/emit.rs`; inner payload
`{ costUsd, source: "main" }`, keyed to the CHILD). The figure is the
PROVIDER's, read from the response BODY's `usage.cost` (then its two known
variants, `usage.cost_details.upstream_inference_cost` and
`usage.estimated_cost`) — never derived from tokens, never from a header (the
roadmap's D4 — ADR 0082's decision,
`docs/decisions/0082-the-sessions-money-is-the-providers-per-call-figure-read-from-the-response-body.md`:
body-not-header, the first-present field order, the never-derived-from-tokens
rejection, and unknown-renders-as-nothing). A call that reported no
cost emits NOTHING at all: emitting a zero is what manufactures the phantom
`$0.00`, so absence is the only honest spelling. The Supervisor's
`SubagentCapture` SUMS those frames into `SubagentMetrics.cost` — a sum,
deliberately NOT the `max` the token fields next door use, because per-message
token usage is cumulative while money accumulates across calls — and
`finish_subagent` then emits ONE parent-keyed roll-up frame (`source:
"subagent"`) when the child's `SubagentMetrics.cost` is `Some` — the gate is the
`Option` ITSELF, the same frame-existence rule the main path uses, never a value
filter on the number: a child that reported nothing contributes nothing, a
priced child contributes exactly its total, a real zero included.
`SubagentMetrics.cost` is an `Option<f64>` — `None` means "no call reported a
cost", `Some(0.0)` means "a call reported a real zero", which IS a figure — so
the hand-off carries the distinction through untouched (issue #107 — the
branch-side commit that shipped it is orphaned by the squash, so the issue number
is the durable anchor here, per ADR 0125 §2's rank 2; ADR 0082's Amendment 3
closes that follow-up). **The figure survives a reload** (#105): the Supervisor — the
sole DB writer, since the Worker holds no `Db` — accumulates every `cost_update`
frame it already routes into `sessions.cost_usd`, a nullable `REAL` with no
`DEFAULT` so `NULL` ("no call ever reported a cost") stays distinct from `0.0`
("a call reported a real zero"), which is the D5 distinction at rest. A child's
own frames land on the CHILD's row: the pump re-targets them to the parent's
delivery id, so the router keys the write off the payload's `sessionId` instead
— writing them to the delivery id would put a child's per-call deltas on the
parent's row and the roll-up would add the child's SUM again. **That is not a
`cost_update` quirk — it is the general rule, and ADR 0117 is what settled it.**
The id the pump hands a frame to the Client under is that frame's **delivery
address** (`CONTEXT.md`), and it names the SCOPE THE FRAME RENDERS IN and nothing
else: for a **Subagent session** that is the PARENT's id, because the child's UI
belongs to the parent's scope, and reading a frame's other identity off it is
therefore correct for transcripts, gates and money. It is **never** the address of
a process that must be answered. The address of a reply is the frame's **origin
address** (`CONTEXT.md`) — the id the emitting loop stamps on its OWN frame, the
child's own id — and the reason `Outbound::FetchRenderRequest` re-extracts
`payload["sessionId"]` and the `cost_update` arm keys off the payload for the same
reason is that both frames carry their originator inside themselves.
`Outbound::TaskRequest` carried none, and so could not be answered in a child at
all: the desktop's board arm had only the delivery address available and used it as
the reply address, which is why a Subagent's board verb hung for 255m55s while the
answer was written into the parent's Worker. **Amended 2026-11-25 — that frame is
deleted.** ADR 0102 / issue #183 replaced the `TaskRequest` / `TaskResponse` pair with
the vocabulary-free `Outbound::HostToolCall` / `Inbound::HostToolResponse`, and the new
pair carries the origin `session_id` FROM ITS FIRST COMMIT — the engine's own
`protocol.rs` states the rule on the field, that a `HostToolResponse` "MUST be addressed
by THIS field and NEVER by" the delivery id — so the ADR 0117 rule is now structural in
the wire rather than a field the desktop has to remember to read. `task_reply_target` is
unchanged and vocabulary-free, and the arm that calls it is now
`WorkerInboundEvent::HostToolCall` in the same file. The wire field that fixes it ships in
`fulcrum-harness` **0.6.0** (tag **`v0.6.0`**; fulcrum PR #36 adds the field, PR #37
releases it) and the desktop's arm still reads it, under its new spelling. The proofs are
`a_subagents_host_tool_call_is_answered_at_its_origin_and_not_its_delivery_id` and
`a_subagent_frame_with_no_origin_is_never_routed_to_the_delivery_id` (D1 renamed both with
the frame) and, end to end,
`a_subagents_task_request_is_answered_in_the_child_and_not_the_parent` in
`src-tauri/tests/worker_e2e.rs`, and the seam's own record is
`docs/features/task-board-known-gaps.md` §2 (with
`docs/research/board-tool-hang-subagent-task-response-misroute.md` behind it). Two
consequences bind here as much as there: a reply-bearing frame must **never** fall
back to the delivery address when its originator field is absent (the `cost_update`
arm's own comment says of its fallback — *"Do not read it as a safe default."*), and
the reason this file's two idioms — "the pump re-targets them to the parent's
delivery id" and "the router keys the write off the payload's `sessionId`" — are
load-bearing phrasing rather than loose description is that the two ids are
different ids and only one of them is legal for any given job. The roll-up itself
no longer bypasses persistence: it goes through `route_event`, which persists it
and re-emits it verbatim, so the parent's stored figure equals the number under
its own title. The frontend reads map-first-then-row (`lib/sessionCost.ts`) and
seeds the live accumulator from the row at resume — DIRECTLY, never through
`applyCost`, which normalises AND sums and would add a stored total to itself.
Two limits are deliberate: the write is **not idempotent** (frames carry no
identity — `"seq": 0` — so a replayed frame doubles the figure; bounded by
`emit_cost_update`'s production call sites — today the turn's `Usage` arm and
the compaction summariser's call — neither a Resume-replay path, and pinned as
a hazard, not prevented; **deliberately not stated as a count**, because the
`CONTEXT.md` Cost channel entry's rule is that a count here goes stale the
moment a third emitter lands), and
**no token fields are persisted**, because the frame never carried them, so
`applyCost`'s token accumulation is provably `0 + 0` and `SubagentDelegatingCard`'s
context-% chain has never run — widening the frame would activate it, unclamped
and fed by a SUMMED field whose values are cumulative per call. Nor is it a
session's TOTAL spend — and the caution no longer rests on the summariser being
unseen: the compaction summarizer's own call is now COSTED through the same seam
(issue #106) — `compact.rs::summarize` reads the provider's `Usage` event and
returns its cost, and the loop's `run_compaction` emits it through
`emit_cost_update`, keyed to the SAME session — so the figure no longer excludes
the summariser's calls, and an absence is still only ever "the provider said
nothing", never a gap. The totality caution stands for the reasons that remain:
the figure is only ever **what the provider says it spent**, never a session's
TOTAL spend, because the operator-side pricing flag and the gateway's web-search
drop both still hold (see the paragraph below). (Token fields are real when the session
pushed usage, 0 otherwise; `durationMs` is the desktop's wall clock.) The wire
metrics shape is
unchanged: `{ output, inputTokens, outputTokens, cost, durationMs }` (no cache
fields ride either shape: the emitter's pinned inner payload is exactly
`{ costUsd, source }`, and the cache-token fields the frontend store still
declares have no producer — YAGNI). The `subagent` tool's result to the main
agent is the `Completed` output (or `subagent failed: {error}` / `cancelled`).
A failed child TURN (an
exhausted-retry model call) settles "successfully" via a bare
`agent_settled` and reports `Completed { output: "" }` — a documented
follow-up, not a bug to fix here.

**The figure is a deployment fact, not a promise.** The provider's per-call
figure exists only when the gateway is configured to price streams: LiteLLM's
`include_cost_in_streaming_usage` is an **operator-side flag the client cannot
enable**, and it defaults **off** — so most deployments will show **no figure at
all**, and that is **not a bug**. "Absence is the only honest spelling" covers a
deployment that priced nothing exactly as it covers a call that reported no
cost: no money on the wire, no frame, no element. Absence is not the only
incompleteness, though: `usage.cost` **under-reports on Claude
web-search streams** (LiteLLM rebuilds the usage dict from five fields and drops
the search fees), so a figure that IS present can still be partial. Both are
why the number is only ever **what the provider says it spent** — never "total
spend" (ADR 0082, limit 5).

## Liveness: Active vs Dead

A **Subagent session** is **Active** — NO timeout of any kind — while it produces
frames OR holds an outstanding `tool_call_id`, and **Dead** only after
`DEFAULT_SUBAGENT_DEAD_BOUND` of silence **the pump actually observed** with
NOTHING in flight: only a Dead child is reaped, as
`Failed { reason: Unresponsive }` with its partial output + REAL usage (ADR 0055,
whose rationale stays there). The clock reads observed frames, not the child: a
parent starved of CPU can observe a gap a live child never stopped producing
into, which is why the default is 30 min and not a second (issue #34's one
recorded CI failure implies ~700 ms of observation stall on a loaded runner —
0.04% of the bound).

Four legitimately-silent states, each covered by a frame the pump already sees:

| Silent because the child is… | What keeps it **Active** |
| --- | --- |
| inside a tool (`bash` / `edit` / an MCP call) | its `tool_execution_start` has no matching `tool_execution_end` — the id is outstanding |
| parked on an `ask` | the `InteractiveRequest`'s id IS that tool-call id, open for the whole human wait |
| parked on a **Permission prompt** or a sudo `:confirm` / `:password` prompt | `gate_tool` blocks INSIDE the announced call; a prompt's `requestId` is recorded VERBATIM (`p1`, or the derived `t2:confirm`), which is the same announced call it blocks inside |
| awaiting a nested **Subagent** | `tool_execution_start { tool_name: "subagent" }` would stay open across the whole nested run, whose frames the pump already relays into the parent's stream — DEFENSIVE today: the recursion guard (`subagent_enabled: false` on a child's `StartEnv`, pinned by `a_child_excludes_subagent_and_list_agents_tools`) means a child cannot dispatch one, so this row documents the invariant a future un-guard would need, not a reachable state |

A gate is ALWAYS an outstanding id: `tool_execution_start` fires at ANNOUNCE time
while the Provider still streams the `toolCall` (`loop.rs`), and `gate_tool`
blocks later inside that SAME call. The wiring: the pump's `feed_capture` bumps
`SubagentLiveness::seq` on every frame + maintains `in_flight` / `open_gates`
under the one `drives` lock → the drive's race re-arms on `liveness_rx.changed()`
→ the sleep arm is guarded off (`if !in_flight`) while `in_flight` is non-empty —
there, the bound is not longer, it does not run.

**Accepted non-goal:** a child deadlocked INSIDE a tool holds an outstanding id,
so it is Active forever and never reaped — deliberately: reaping it re-arms a
ceiling over an Active child, the removed defect. `bash` bounds itself (300 s),
so the exposure is a hung MCP tool call, and that bound belongs in the tool layer.

**Operators:** `subagentDeadBoundSecs` (`settings.json`, default **1800**) is the
Dead bound; no value cuts a working child. A torn-down child closes its OWN gate
cards (`finish_subagent` drains `open_gates` into child-id-keyed
`interactive-request-close` frames; `App.tsx`'s listener clears both the
`useInteractive` and `usePermissions` stores). The drained ids are the gate's
`requestId` VERBATIM — including the sudo flow's derived `:confirm` / `:password`
forms, which is what the Client filed the card under — and a record is retired
only by the ANSWER (`WorkerManager::note_gate_answered`, relayed from
`respond_permission` / `respond_interactive_request`), never by the gate's
`tool_execution_end`: a cancelled gate closes its tool call too, while its card
stays on screen. Failure cards carry a structured `reason`
(`unresponsive` / `crashed` / `cancelled` / `other`) instead of string-matched `error`.

## Trust inheritance

`NativeDeps.trust_db` is the TRUST lookup source threaded onto the child
(ADR 0010): a subagent in a **Trusted Space** inherits the parent's trust —
the in-process permission gate auto-approves the gated tools
(`bash`/`edit`/`write`), so the child does not prompt; `sudo_exec` (its own
confirm + password modal) and `ask` (a `select` request, not a confirm) are
unaffected. `None` = fail-closed (the gate prompts on every `bash` /
`edit` / `write` in the child). It is SEPARATE from the driver's `db`
(transcript persistence — `None` on the Worker-side driver because ADR 0025
gives the Worker **no `Db` at all**; the Supervisor is the sole writer). The
reason is the sole-writer rule, **not** a missing row: the child's `sessions`
row DOES exist — `ensure_session_row` creates it, which is why the
`native_messages` FK holds and why ADR 0118 has anything to prune. The
lookup and the persistence are deliberately decoupled.

## Interactive tools (ask, sudo_exec)

The subagent's interactive tools run in the desktop's **in-process
interactive channel** (`agent/interactive.rs`): their prompts
(`interactive-request` / permission / sudo `:confirm` / `:password`
sub-prompts) go **directly to the Client** — without relaying through the
main agent. `SubagentSessionManager::respond_interactive_request` /
`respond_permission` resolve them from the driver's shared `pending_bridge`
/ `pending_sudo` / `pending_permissions` maps (keyed
`"{session_id}/{request_id}"`, `:confirm` / `:password` suffixes for the
sudo sub-prompts); awaiting the answer carries **no deadline** — it ends
when the PERSON answers or the session close / teardown cancels the waiter
(a timer that expires on a human wait is not a timeout, it is a lost
answer: the caps this used to carry — 330 s interactive, 300 s `ask` /
permission — resolved as a cancel, which the UI showed as
"User cancelled the question." and the permission gate mapped to a silent
DENY). Only the `sudo` RUN that follows is time-bounded, by the caller's
`timeoutMs`. The drive-side bound now AGREES with that: a child parked on a gate
holds its tool call open, so it is an **Active Subagent** and the **Dead bound**
never runs on a human wait (ADR 0055).

## Presentation

Subagents live under the "Delegating" tool card in the main chat view
(`SubagentDelegatingCard` — one row per subagent: status icon + agent name +
task + a live one-line activity preview; COLLAPSED by default, `useState(false)`
— this used to say "open by default" and was wrong); clicking a row
opens a dedicated right-side transcript SHEET (`SubagentDetailHost`). The
sidebar Subagents panel is removed (`SidePane` is a todo-board surface: it holds
no auto-open rule at all any more — ADR 0094 deleted it with the pane's
collapsed state — so a **Subagent session** earns its block through its own
**board** and nothing else, merely STARTING with no board yet rendering nothing,
which a test still pins — and the pane mounts NO gate host of any kind). That
surface is PERMANENT (ADR 0094, superseding ADR 0042): it never opens itself and
it has nothing to close, so a board completing leaves the frame open, the Todos
section gone with it (data-gated) and the session title still there — and no
toggle collapses it, because no toggle exists. Grouping is session-level: every
`SubagentDelegatingCard` in a session lists all of that session's subagent
rows (the `subagent-session-started` payload carries no `toolCallId`), while
the activity preview resolves from each row's OWN child transcript —
`getActivityDisplay(…, sessionMessages, now)` in `SubagentRow`, where
`sessionMessages` is `useSessions((s) => s.messages[row.sessionId])`. The
`rawOutput.details` projection (`extractTargetInfo`) feeds the row's DESCRIPTOR
(fields, model, status) and nothing else; this sentence used to claim the
preview came from there, which is false for the tool name, the thought text and
the final message alike.

### The collapsed header's aggregate

A collapsed card is ONE row: the tool verb, then a caller-computed aggregate in
`ToolCallCardHeader`'s summary slot —

```
Delegating researcher · 5m34s · Todo: 3/5 · bash
```

— `·`-separated, each segment after the verb omitted when its data is absent,
and NO task prose at any length. The verb is the row's own `<span>` and is never
part of the string.

WHERE IT IS BUILT — `SubagentDelegatingCard`'s render body, at card level, not
inside the header:

- `headerSummary` is the string. It reads `rows[0]` (one child per call: `tasks[]`
  is not in the `subagent` schema and unknown params are rejected before
  dispatch), joins `agentName` (never omitted — it defaults to the literal
  `"subagent"`), `formatDuration(durationMs)`, `Todo: n/m` and
  `currentToolTitle(childMessages)`. The clock reads the same five inputs
  `SubagentRow`'s does (`status`, `storeEntry`, `progress`, `result`, and the
  card's `now`), so it needs no subscription of its own.
- The two NEW reads are per-key selectors keyed on `rows[0].sessionId`:
  `useInteractive((s) => s.todos[summaryKey])` and
  `useSessions((s) => s.messages[summaryKey])`. Both are conditionals returning
  the store's OWN value or `undefined` — the shape `SessionCostLine.tsx` and
  `useSessionStatus.ts` use — never `?? []` and never a fresh object inside the
  selector (`src/lib/sessionLookup.ts` records what that does: it HANGS rather
  than fails). The bail-out is on the per-key VALUE, not on the map — the selector
  returns `s.todos[summaryKey]`, so a writer that replaces the map but not the
  array at that key still yields the same reference. `src/store/interactive.ts`
  has two kinds of writer: `applyTodoUpdate` and `applyTodoClear` replace the
  per-key value, and `dismissSession` rebuilds the map but deletes only its own
  Session's key, so every other key's array keeps its identity. Either way a
  sibling card's selector bails on `Object.is`.
- The transcript read is GATED on **running AND has a non-empty board** — the
  only case where a tool name can exist, and the only one worth a scan over a
  transcript averaging 179 frames (p90 338, max 1,009). A completed child's open
  tool row is an ORPHAN, not what it is doing.
- `currentToolTitle` (`src/lib/subagentActivity.ts`) returns the tool's NAME and
  nothing else, deliberately: see **Known gaps** below for why the per-tool clock
  is not safe in a collapsed row.

HOW IT REACHES THE ROW — `summaryOverride?: string`, an OPTIONAL prop on
`ToolCallCardHeader`, threaded into `summarizeToolCallHeader(title, rawInput,
rawOutput, summaryOverride)`'s `case "subagent"`
(`src/lib/toolHeaderSummary.ts`). The override WINS when present and the
task-prose cut (`summarizeToolCall`) stays the fallback, so a frame with no
resolved child renders exactly what it did before. It renders through the
header's EXISTING summary `<span>` and adds no element and no new
`text-foreground-subtle*` utility, because `src/lib/themeTokens.test.ts` counts
the three row files' de-emphasis utilities as a TOTAL of exactly 19 — so every
separator glyph lives inside the string, never in markup.

WHAT IT COSTS — the card subscribes to `useSubagents.entries` and
`useModelCatalog.models` and ticks a clock while any child runs, so a collapsed
card was never "subscribing to nothing at all"; it now adds the two gated
per-key reads above. `SubagentRow` mounts only while the card is open, so its
transcript and cost subscriptions are an EXPANDED-card cost.

WHAT IS PINNED — `SubagentDelegatingCard.headerSummary.test.tsx` (the aggregate,
the gate, the bare-verb fallback, the `subagent` default, no task prose, a capped
segment 1, the collapsed clock and the expanded metadata chip agreeing, and the
row staying a single inert `<button>`; EVERY test in that file renders WITHOUT
clicking `tool-call-toggle`, EXCEPT the drift pin, which reads the header first
and only then expands — so the collapsed state IS the feature, in every test
but the one whose subject is the two clocks agreeing). The expanded body's
lines are asserted by the **22** `it` blocks of
`SubagentDelegatingCard.test.tsx`'s first `describe` ("the subagent tool card with
the nested list"), whose bodies this change did not touch. There is NO
`SubagentRow.test.tsx` and no test file names the symbol `SubagentRow` — it is a
module-private function, so those assertions reach it through the card. Verified
against `git diff a23c3bfa..HEAD --
src/components/SubagentDelegatingCard.test.tsx`: 8 hunks, of which 3 are the
imports, the `beforeEach` isolation seam and the `afterEach(cleanup)` block, and 5
touch a test body — 4 of them inside that first `describe`, and all 4 name pins or
counts the collapsed header now legitimately duplicates: two `toHaveLength(2)`
task-text counts that became `toHaveLength(1)` (the header no longer echoes the
task prompt), and two name pins (`"coder"`, `"subagent"`) whose needle is segment 1
of the new aggregate. The remaining name pins in the file are not weakened, only
scoped: `getByText(name, { selector: "span.text-foreground" })`.

The SHEET's body shows **one row per tool-call step**: `SubagentTranscript`
calls `groupConsecutiveFileWrites` with its `flat` second argument, so no run is
folded and every step — and every interleaved thought — is its own row in source
order. The five other call sites still collapse, and what that costs HERE is
stated rather than buried. What a collapsed group carried depends on WHICH of the two group cards it
was, and the sentence that said "a group carried `N steps`, the group's duration and an aggregate
`+A -R`" was false for one of them. `WorkingGroupCard`'s settled row is
`Worked · N steps · <duration> · N files changed · +A -R` — step count, duration and the aggregate
diffstat are all real there. `ChangesGroupCard`'s row is `Changes · N files · <chip list> · +A -R`:
it has the aggregate diffstat but **no step count and no duration at all**, so "the group's duration"
was only ever true of one of the two cards. What is true of BOTH is the narrower claim: the one
number each row aggregates over the run — the step count or the file count — has no per-row analogue,
and the diffstat a row sums over several calls is likewise unrecoverable per call.
`ChangesGroupCard`'s one-line-every-file chip list is gone too — a `ToolCallCard`
names `files[0]` only — and that one chip is what a row gets even when a call
touched several files, since `fileSummaries` returns at most one entry — and
**`write` contributes no per-row stat at all**
(`editChangeStat` returns `undefined` unless the title is `edit`), so the
diffstat of a run of five writes is unrecoverable by summing anything on screen.
What survives is the metrics line (tokens / cost / duration), and it is
**close-time only**: it is gated on the entry no longer being `running`, so no
timing shows anywhere in the pane WHILE a subagent runs. What this deliberately
does NOT fix is the pane it lands in — its transcript body is uncapped and
**non-virtualized** (the only production `react-virtuoso` import in `src/` is
`MessageList.tsx`) and carries **no jump-to-bottom control**:
`SubagentDetailHost.tsx` contains none of `scrollToBottom`, `scroll-to-bottom` or
`scrollToIndex` (`grep -c` over that file and over `MessageList.tsx` gives 0 and
11), while `MessageList` ships a floating one — the `data-testid="scroll-to-bottom-button"` element
carrying `aria-label="Scroll to bottom"` on the line below it — driven by
`scrollToIndex({ index: "LAST", align: "end" })`, which appears in **five** real invocations in that
file (of its 11 matching lines **9** carry the `scrollToIndex` symbol at all — those 5 plus 4 comment
mentions — and the other two are the comment naming the button and the `data-testid` line the front
matter's re-measure note decomposes). The sheet does
auto-pin while it is near the bottom. Ungrouping makes long runs longer, so that
gap is worse than it was and is still a separate card; this paragraph exists so
the gap is not lost when the plan family that produced it is deleted —
`docs/roadmap/` plans are working memory.

### Side pane todo boards

Every **Session** owns exactly ONE **Todo board** — its own
`manage_todo_list` list — held in `useInteractive.todos` under THAT session's
id, never under the frame's `source` label (which is the constant `"native"`
for a main session and a child alike —
`docs/decisions/0041-todo-boards-are-keyed-by-session-not-by-source.md`). A
child's board is therefore found by joining `useSubagents` on
`parentSessionId` (`checklistsOf` / `useChecklists`, in
`src/hooks/useChecklists.ts` — this paragraph used to name `todoBoardsOf` /
`useTodoBoards`, which exist nowhere in `src/`), and the pane renders the
active Session's board FIRST, then one labelled block per child:

- **The parent yields to its children** (`CONTEXT.md`: **Current todo** /
  **Reduced board**). With no child board the parent shows its FULL list; once
  any child board shows it shows its ONE Current todo (its `in_progress` item,
  else its first OPEN one — and NO row at all when it has nothing open). One
  child block gets that child's full list; two or more reduce EACH to one row.
  Density is a render choice — the store always holds the full list, so every
  header still counts its whole board (`2/3`).
- **Which children get a block**: only `status === "running"` entries whose
  list has an OPEN item (an all-completed list holds no block open, exactly as
  a fully-completed parent list hides its own), ordered by `startedAt` — child
  ARRIVAL — and labelled with the agent name, disambiguated `researcher 2`,
  `researcher 3`… in arrival order ONLY when a visible sibling shares the name.
- **The block's header IS the accessible control** (`aria-label`
  `Open <label> transcript`, focusable, `Enter`/`Space`), while the WHOLE block
  is the MOUSE target: a click anywhere on it — a row body included — opens that
  child's transcript sheet (`useSubagentSelection.select` →
  `SubagentDetailHost`), with ONE exception: a click that ENDS a text selection
  inside the block is the release of a select-drag, not an activation, so it
  opens nothing — on the block surface OR on the header line, whose own label and
  count are selectable text (both handlers read one `endsSelection` predicate).
  The exception is exactly as wide as that predicate and no wider: it fires only
  on a LIVE range, so a DOUBLE-CLICK that selects a WORD still opens the sheet —
  by the time that first click lands the mousedown has collapsed the selection to
  a caret, which is not a range, and the click is indistinguishable from pointing
  AT the board (which is what a double-click on a board is)
  The rows sit as SIBLINGS of the control rather than
  inside it, so assistive tech still reads the child's checklist instead of one
  opaque button name — and each checklist is a NAMED list region (`Todos` for
  the parent's, `<label> checklist` for a child's), because the pane can present
  three anonymous `list`s at once and "list" alone never says which board they
  belong to.
- **A child's board is freed at `subagent-closed`** (`App.tsx`), and narrowly:
  `applyTodoClear(childSessionId)` — todos only, never its gates or permission
  prompts (those are closed by `finish_subagent`'s own child-id-keyed
  `interactive-request-close` frames, ADR 0055, never by the todo handler). No
  `session-closed`
  ever names a child id and `src-tauri/src/` emits no `todos_clear` frame, so
  that handler is the ONLY thing that reclaims a child's slice.
- **The Side pane is PERMANENT, so the checklist has exactly one home** (ADR
  0094, superseding ADR 0042): the frame is always mounted at its own width and
  nothing hides it, so there is no second readout to keep in step and no
  collapsed state to keep honest. What is data-gated is the SECTION, never the
  frame: the checklist renders while SOME list has an open item — the parent's
  or a running child's — and the section simply disappears when every list
  completes, with the session title and the **session config block** still
  there. A board finishing therefore leaves the checklist gone and the frame
  standing, which is the outcome ADR 0042 bought at the price of a permanently
  open empty frame; ADR 0094 pays nothing for it, because the frame was never
  going to close. (The rail that used to draw one mark per board for a collapsed
  pane is deleted with the pane's collapsed state — see `CONTEXT.md`'s retired
  **Checklist rail** entry, which records why the word "rail" leaves the
  vocabulary entirely: it named both the sliver and the readout inside it, and
  both meanings die here.)
- **The frame never opens or closes itself, because it has nothing to open or
  close into** (ADR 0094, superseding ADR 0042): the auto-open effect, its edge
  ref, and the per-Session and per-hydration re-baseline refs it needed are all
  deleted, along with the collapsed flag they wrote. ADR 0042's rule — a board
  finishing leaves the frame open with the section gone — still describes what
  the user sees, and now nothing has to enforce it: the frame is permanent, the
  section is data-gated, and a SESSION SWITCH is not an edge for anything
  because there is no edge to judge. The open-item derivation the section gates
  itself on is unchanged and still lives inside `ChecklistPanel`, so the frame
  cannot disagree with the section it hosts.

The click-through is deliberately asymmetric: the sheet is a TRANSCRIPT, and
`SubagentTranscript` (inside `SubagentDetailHost`) renders the child's
`manage_todo_list` calls as ordinary collapsed tool cards — the pane's block is
the only place a child's list reads as a board.

**The render-site partition (load-bearing):** a Subagent session's four
gates (`ask`, `confirm`, `password`, Permission prompt) are answerable in
exactly ONE place per gate, split on ONE question — **is this gate's parent
the ACTIVE session** — with the derivation in one place (`childGatesOf` /
`useChildGates`, `src/hooks/useChildGates.ts`) and the contract stated on
`SubagentModals`:

- `ask` / Permission prompt of a child whose parent IS active → **inline** at
  the bottom of that parent's transcript (`MessageList`, fed by
  `useChildGates(activeSessionId)` in `ChatStream`), below the parent's own
  cards and labelled `↳ <agentName>` — that is the conversation the user is
  already reading, so answering there is the point.
- `ask` / Permission prompt of a child whose parent is NOT active → the
  **`SubagentModals` overlay** (a right-anchored `fixed` panel). `ChatStream`
  renders only `activeSessionId`, so there is no transcript for it to render
  into.
- `confirm` / `password` of EVERY child, active parent or not → the overlay,
  always. `SudoConfirmModal` / `SudoPasswordModal` are Radix `Dialog`s and
  modal by nature; inlining a `Dialog` into a scrolling transcript is not on
  the menu, so these two kinds never move.

Exactly one site draws any one gate: never twice (two live copies would mean
divergent typed-but-unsubmitted `ask` drafts and an Esc that closes only one),
and never nowhere **while the workspace view is mounted**. The one accepted
exception is the Settings view with the gate's parent the active Session — the
hole the accepted-geometry list below names, pinned by `App.test.tsx`'s
`KNOWN HOLE (accepted, documented)` test.

**The never-nowhere invariant (the guarantee is unchanged; nothing rescues a
breach).** A gate MUST be rendered by a mounted component — while the
workspace view is mounted, with the one accepted Settings-view exception the
list below records. The interactive
wait carries no deadline (above), and neither does the drive: a child parked on
an unrendered gate holds its `tool_call_id` open, so it is an **Active
Subagent** and NO clock resolves it — the child is stranded **indefinitely**,
still running and still costing tokens, until something else ends the
delegation. The escape is not a timer: leave Settings (the gate becomes
renderable and answerable again) or Stop the parent (a `SubagentCancel` →
`Failed { reason: Cancelled }`, carrying the partial output). This is the
intended trade for ADR 0055 — the question is no longer silently killed after 30
minutes and reported as a dead child, it waits as long as the user takes — and
`App.test.tsx`'s `KNOWN HOLE (accepted, documented)` pin still records the hole
rather than closing it. The old design held this
by mounting EVERY child's `SubagentTranscript` and keeping the unselected
ones hidden; that host is deleted, because the guarantee now comes from the
partition instead: the overlay is mounted at the `App` root as a SIBLING of
the whole `view === "settings" ? … : …` ternary — so it is up whenever the
workspace is not — and covers every parent that is not the active Session (the
active parent's own cards are the transcript's half), so
a child of a Session you navigated away from is still on screen — and
`SubagentTranscript` renders no gate at all, so a gate appearing inside the
sheet would be a THIRD site (`App.test.tsx`: `opening the gate-holding child's
OWN sheet still renders the card EXACTLY ONCE (the sheet is not a third site)`).
Closing the sheet (X / Esc) still only clears the selection; the entry
stays in `useSubagents`.

**Escape.** The sheet's `onKeyDown` Esc handler is a React handler on the
sheet (NOT a window-level handler), so it stops the native event before
`ChatStream`'s window-level Escape-cancel fires: closing a child's transcript
never cancels the PARENT's turn (accepted limitation: it fires only while
focus is inside the sheet). The two gate wrappers stop `Escape` the same way,
non-dismissibly, because `ChatStream`'s listener would otherwise kill the
parent's turn. What used to be pinned in the sheet — an Esc consumed by a
nested `AskQuestionCard` staying with that card — cannot happen there any
more, since the sheet renders no cards; that guarantee now lives in
`src/components/ChatStreamChildGates.test.tsx` (`an Escape INSIDE the inline child card
answers the CHILD and does NOT cancel the parent`), with the overlay's half
pinned in `src/components/SubagentModals.test.tsx`.

**Accepted geometry and stacking** (deliberate, and each pinned where it is
named):

- The overlay panel is `z-40` and the sheet is `fixed … z-50` and one width
  wide, so a
  right-anchored panel sits entirely UNDER an open child sheet — including the
  card the attention alert just pointed at. The panel therefore shifts to the
  sheet's left edge, but only from a viewport width where that leaves a usable
  card: the dodge is the breakpoint variant of 760 applied to a 480 offset and a
  viewport-minus-480 cap, with the corner geometry as the unconditional base
  (760 = the sheet's 480 +
  the 280px floor a card needs — `src/lib/subagentSheetLayout.ts`). Below it the
  dodge is the WORSE option: `min(480, 100vw − 480)` is a 120px strip at 600px
  and, at ≤ 480px, a zero-width box placed off-viewport — a gate that is mounted
  and UNREACHABLE, which since ADR 0055 strands the child FOREVER (a
  gate-parked child is an **Active Subagent**, so no clock ends the delegation):
  worse
  than buried-behind-the-sheet, which is at least recoverable (close the sheet,
  the card is
  there). Those classes live as literals in `src/lib/subagentSheetLayout.ts`
  alone — the sheet's width class and the dodge pair — and both surfaces
  interpolate them, so the two cannot be widened independently; each literal is
  type-annotated against the number it names (widening `SUBAGENT_SHEET_WIDTH`
  without it is a `tsc` error), `src/lib/subagentSheetLayout.test.ts` pins that
  no other file spells a geometry class, and
  `src/components/SubagentModals.test.tsx` re-pins the rendered pair along with
  the variant and the fallback, since jsdom runs no layout. The panel is also
  `pointer-events-none` with `pointer-events-auto` per card, so it is
  click-transparent outside its cards and its rect steals no clicks from the
  panes underneath it — at the cost of the frame's own scrollbar not being
  draggable and a text drag not starting in a gap, both named and accepted on the
  component. Opening Settings UNMOUNTS the sheet (`SubagentDetailHost` is inside
  the view ternary, this host is not) but keeps the SELECTION, and tells the
  overlay which view is mounted (`sheetMounted`): the panel stops dodging a sheet
  that is not painted, and Back from Settings re-opens the transcript the user
  had open. `App.test.tsx` pins both halves; clearing the selection instead was
  the earlier fix and threw the user's sheet away to repair a geometry the
  overlay could simply be told about.
- While a sudo `Dialog` is open, Radix's `hideOthers` +
  `disableOutsidePointerEvents` make everything outside it inert — so an
  `ask` / Permission prompt is NOT answerable then, in the overlay panel AND
  inline in the parent's transcript (pre-existing for the parent's own cards).
  The gate stays mounted and pending and is answerable again the moment the
  modal settles; `App.test.tsx` pins the overlay half.
- Opening the **Settings** view unmounts the workspace (`ChatStream`
  included), so an ACTIVE parent's inline `ask` / Permission prompt has no
  transcript to render into, and the overlay stands down for it rather than
  hosting the active session's own cards. Accepted: it is the pre-existing
  main-session hole, reachable by the same two clicks and escaped the same
  way — leave Settings, which re-mounts the transcript. Nothing closes the gate
  in the meantime: since ADR 0055 there is NO bound on an unanswered one at all
  (a gate-parked child is an **Active Subagent**, so the **Dead bound** is not
  armed), and the delegation simply waits. The card finally disappears only at
  teardown, where `finish_subagent` drains `open_gates` into a child-id-keyed
  `interactive-request-close`. The overlay's
  own half — every NON-active parent's gates — is pinned answerable with
  Settings open, which is why it lives outside that ternary.
- Navigating away from the active parent moves its child's `ask` to a
  different component instance, so a typed-but-unsubmitted draft is lost
  (`AskQuestionCard` keeps drafts in component state). The price of one site
  per gate.

## Known gaps

Two facts about the collapsed header's aggregate that are recorded here rather
than fixed, with the reason each is NOT fixed on this surface — plus the third,
which is not a gap but a GATE a reader would otherwise trip over:

- **`formatDuration` never emits hours, so the header's clock segment is
  UNBOUNDED.** `formatDuration` (`src/lib/toolOutput.ts`) answers `<0.1s`, `Ns`,
  then `Nm{Ns}` and STOPS — a child that runs 3,724 s reads `62m4s` and one that
  runs ten hours reads `600m0s`. Its own doc comment claims "`<60s` → `Ns`,
  `<60m` → `Nm`, else `Nh`", and the `Nh` arm is not in the code. The card
  recomputes the segment every second, so it is the one segment that grows while
  you watch it. Accepted for the collapsed header because the slot is
  `min-w-0 truncate` (an over-long aggregate degrades by ellipsis, never by
  layout) and the agent name is the FIRST segment, so it is what survives a long
  tail. Adding an hours arm to the shared helper would repaint EVERY consumer of
  it — the expanded activity line, the row's metadata strip, the sheet — which is
  a wider blast radius than one card owns. If a report ever shows the tail
  actually hurting, the header-local fix is to render `≥3600s` as
  `${Math.floor(h)}h${m}m` inside `SubagentDelegatingCard`'s `headerSummary`
  alone; do NOT touch the shared helper for it, and fix the doc comment either
  way.
- **A stranded per-tool clock is unfixable frontend-side.** `currentToolTitle`
  returns a tool NAME precisely because the per-tool CLOCK `getActivityDisplay`'s
  in-flight arm also computes cannot be trusted in a collapsed row: an orphaned
  tool row (the settle frame never arrived) strands it, and the transcript alone
  cannot tell an orphan from a genuine mid-batch wait — expanded, a frozen clock
  is detectable because it sits beside a climbing tool count and cost; collapsed,
  it is indistinguishable from a long-running tool. The durable fix is
  ENGINE-SIDE: settle the tool row when an attempt is abandoned. No frontend
  change can make the name-only read more informative than the data allows, and
  the CHILD's own elapsed time (segment 2) is the clock that is always safe.
- **A row that resolved no Session gets the TASK TEXT back, not the aggregate.**
  The override is gated on `soleRow?.sessionId` — the row's `key` IS its resolved
  session id, so an absent one means the row came from a `task` string with no
  store entry and no result behind it. In that state all three remaining segments
  are unreachable (the board and the transcript are keyed on the session id, the
  clock needs the entry's `startedAt`), so an ungated override would render
  segment 1 alone: the literal `subagent`, which is the tool's own TITLE. Every
  such row would then read identically and say nothing. Measured on the
  operator's corpus (`SELECT COUNT(*) … json_extract(payload_json,'$.rawInput.task')`
  over `title='subagent'`): `task` is present on **100%** of frames and empty on
  **none**, so the text this hands back to `summarizeToolCall` is never blank.
  NOT a claim that the gate is about identity quality: a child that resolved a
  Session and has said nothing yet DOES get the aggregate, because a clock is on
  its way. Both directions are pinned in
  `SubagentDelegatingCard.headerSummary.test.tsx`
  (`falls back to the TASK TEXT when the only row is a task no child resolved`
  and `renders the aggregate for a row that resolved NO identity data`).

## Follow-ups

- **`source` is one value on today's transport: two `AskQuestionCard` branches
  are unreachable.** Every
  `interactive-request` the desktop builds carries `"native"`:
  `ask_flow` (the `fulcrum-harness` crate's `harness/ask.rs`) emits it
  verbatim, and the `sudo_run_flow` core
  (`src-tauri/src/agent/interactive/mod.rs`) is handed it as its `source`
  argument by the `AgentLoop`'s tool dispatch
  (the crate's `harness/loop/tools.rs`, `dispatch_tool`) — which passes the same literal to
  `todo_apply` — for a MAIN session and a Subagent session alike. So the card's
  `source === "main"` anchoring path never fires: nothing anchors, a main `ask`
  included, since `ask_flow` sends `toolCallId: null` too — and that is why the
  two lifted child sites pass `autoFocus={false}` (an unanchored card takes
  focus on mount). Its `subagent:` label never renders either — and since
  Task A4 the card renders no `source` string at all: the label resolves the
  child's `agentName` from `useSubagents`. `"main"` and
  `"sudo"` exist only in Rust fixtures, `bin/fake_worker.rs` and
  the frontend's own test seeds.
  **The todo-board half of this follow-up is RESOLVED by ADR 0041** (boards are
  keyed by SESSION id and `source` is not read at all). It used to be the worse
  half because it was not dead code: `todo_apply` pushed `todos_update` with
  that same `"native"`, so `useInteractive.applyTodoUpdate` took its `else` arm
  and filed a MAIN session's board in `todos[sessionId].subagents["native"]`
  while `column.main` stayed `[]`; `useMainTodoItems`'s
  `column?.main ?? rawTodos` fallback could not fire on an EMPTY array (only
  `undefined` reaches the `??`), so the `rawInput` seed never rescued it,
  `useMainOpenTodoCount` read 0, and the `SidePane` — whose auto open/close was
  that count THEN (the count is `useBoardOpenCount` today, and ADR 0042 made
  the auto behaviour OPEN-only) — never opened for a session that had an open
  todo list.
  `applyTodoClear` mirrored the same branch (it deleted
  `subagents["native"]`, leaving `main`), though nothing in `src-tauri/src`
  emits a `todos_clear` frame at all today. Both writes now land on
  `todos[sessionId]`; `applyTodoClear` takes ONE argument (a clear names a
  Session, never a label) and drops that session's whole board; and the
  `subagent-closed` handler frees a child's slice — todos only, so that handler
  still never touches a gate card; the card itself is now closed by
  `finish_subagent`'s child-id-keyed `interactive-request-close` (ADR 0055)
  rather than lingering until the entry is evicted, as ADR 0040 used to record.
  Rendering followed, so the half this entry left as
  remaining work is closed: a child's board lands in the CHILD's own slice
  while `TodoBoardPanel` draws only the session it is handed, and the pane's
  child blocks come from `useChecklists` (see **Side pane todo boards**
  above).
  The label branch is now RESOLVED (Task A4): the card's "who is asking"
  label no longer reads `source` at all — it resolves the child's
  `agentName` from `useSubagents` (keyed by the CHILD session id the card is
  mounted with), so a child's gate names the child instead of falling back to
  the generic copy. `isSubagent` remains only as the `queued` placeholder's
  gate, and the `subagent:` fixtures stay (they exercise that path, which a
  future emitter would use). The remaining open half is the anchoring path:
  either make the emitter name the child (and give a main `ask` a real
  `toolCallId` so it can anchor), or delete that branch and its seeds.
- **A child's `interactive-request-close` frames are mis-keyed.** **RESOLVED by
  ADR 0055.** The defect was real: the pump relays a Subagent's frames under the
  PARENT's delivery id (`delivery_id` in the crate's `worker/manager/pump.rs` —
  the pump moved out of the desktop with S8.3 and `src-tauri/src/agent/worker/`
  is now a pure re-export shell with no `manager.rs` in it; routed
  into `route_event`, which is
  what `track_modal` records), so any close frame emitted that way carried
  `sessionId = parent` and reached `App`'s `interactive-request-close`
  listener as `removeRequest(parent, <the child's request id>)` — a no-op on the
  child's slice, leaving the card mounted with nothing behind it. ADR 0040
  recorded it as a known upstream defect with the 30-minute bound as the
  backstop; ADR 0055 removed the backstop, so the emitter had to be fixed.
  `finish_subagent` now drains the drive's `open_gates` and emits
  `interactive-request-close` keyed to the CHILD id for every gate still
  unanswered, and `App.tsx`'s one listener clears BOTH stores
  (`useInteractive.removeRequest` + `usePermissions.removePrompt` — the
  permission store previously had NO listener for this event at all, so a
  Permission card was unclosable by every emitter, including
  `cleanup_pending_modals`). `track_modal` / `cleanup_pending_modals` stay out of
  it: a child's `Exited` never reaches them. `SudoPromptCleanup`
  (the `fulcrum-harness` crate's `interactive/sudo_exec.rs`) still keys its own closes for
  a DROPPED sudo flow correctly.
- **A tool deadlocked INSIDE a tool call is Active forever — a hung MCP tool
  call needs its own bound in the tool layer (ADR 0055 non-goal).** Such a child
  holds an outstanding `tool_call_id`, so the **Dead bound** is never armed and
  no Supervisor-side value can end it; `bash` already bounds itself (300 s) and
  the MCP call does not. The fix belongs where the hang is — re-arming any
  ceiling in the drive would recreate the defect ADR 0055 removed. Stop on the
  parent (`SubagentCancel` → `cancel_drive` → reap) is the escape hatch today.
  **Amended 2026-11-23 — the board seam now has its OWN bound, and this non-goal
  still stands for every other tool.** The one internal seam the Supervisor answers
  itself is the board: `TASK_BOARD_CALL_TIMEOUT` (30 s) bounds each board verb via
  `with_board_deadline`, and the arm's own comment scopes its FOUR `record` sites, in its own words,
  to **"every path below that fails to answer"** — the scope this entry now uses — each one recording
  an always-on `diagnostics` line (ADR 0117): an unroutable child
  frame, a missing `WorkerManager`, a `handle_for` miss, and a `send_inbound_frame`
  `Err`. Two modes stay silent, and the deadline covers NEITHER of them: a panic inside
  the spawned answering task (the `JoinHandle` is dropped and tokio swallows it) and a
  `tokio::spawn` on a shutting-down runtime (the task never runs). The bound is armed
  INSIDE the spawned future (`tokio::spawn` → `run_task_call` → `spawn_board` →
  `with_board_deadline`), so a task that panics or never runs never reaches it — and the
  **Dead bound** does not rescue them either, because it is disarmed while a
  `tool_call_id` is outstanding, which is precisely the state of a child parked on one.
  These two are the residual this seam does NOT close, and they are part of why this
  non-goal still stands.
  That is not a ceiling over the delegation and does
  not re-arm what ADR 0055 removed — it bounds ONE Supervisor-side call whose own
  contract is request/answer, and the child stays an **Active Subagent** throughout;
  the deadline answers the model, the drive still never reaps. MCP and every other
  tool the Worker runs OUTSIDE that seam remain exactly where this entry put them:
  unbounded, Active forever, needing a bound in the tool layer. A board call that
  hits the 30 s is a **wedged `Db`**, not a misroute — the misroute is fixed by the
  addressing rule above, and the deadline is the backstop beside it, never the cure.
- 2026-09-15 hang (two concurrent sessions on one tokio runtime):
  **no longer reproduces** on current versions (resolved 2026-09-22 — root
  cause never confirmed, likely version/environment-specific); the one-live
  cap is lifted (subagents run on the main runtime alongside the parent). If
  it reappears, root-cause before re-tightening.
