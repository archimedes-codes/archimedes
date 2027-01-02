import { describe, expect, it } from "vitest";
import { createSourceSweep } from "./sourceSweep";

/**
 * THE `lib/tauri` BARREL GUARD (finding 12a, Task D1) — a source scanner, not a
 * linter, in the shape this repo already runs (`classNameConvention.test.ts`,
 * `themeTokens.test.ts`, `chromeButton.test.ts`).
 *
 * ---------------------------------------------------------------------------
 * WHY THIS FILE IS THE ACCEPTANCE CRITERION, NOT A FORMALITY
 * ---------------------------------------------------------------------------
 *
 * `src/lib/tauri.ts` was split by domain into `src/lib/tauri/*.ts`. It survives
 * as a RE-EXPORT BARREL for one reason: **many test files `vi.mock`
 * `@/lib/tauri` BY MODULE PATH** (most spreading `vi.importActual` — both counts
 * are pinned by the assertion below rather than carried by hand; the header used
 * to also state how many mockers there were and how many named `vi.fn()`
 * overrides sit inside those factories, and both had gone stale, so it no longer
 * does). A `vi.mock` on a module path intercepts only the calls
 * that travel THROUGH that path. So the moment any consumer imports a
 * moved function from `lib/tauri/sessions.ts` directly, every test that mocked
 * it through `@/lib/tauri` **silently stops intercepting — and still passes,
 * against real IPC.** That is the worst possible failure mode of this refactor:
 * green, and lying.
 *
 * A reviewer cannot catch that by reading a diff, and the test suite cannot
 * catch it by running. Only a scanner over the import graph can, and only one
 * that ALSO covers the test files (a test that imports a domain module bypasses
 * its own mock — the exact bug, from the other side). So unlike
 * `classNameConvention.test.ts`, which deliberately excludes tests, THIS scanner
 * includes them.
 *
 * ---------------------------------------------------------------------------
 * THE RULE
 * ---------------------------------------------------------------------------
 *
 * The only files allowed to import from inside `src/lib/tauri/` are:
 *   - the barrel itself (`src/lib/tauri.ts`), and
 *   - the domain modules inside `src/lib/tauri/`.
 *
 * Everything else in `src/` — component, hook, store, or test — imports
 * `@/lib/tauri` (or a relative path that resolves to it). The barrel is not an
 * organizational nicety; it is the mock seam the suite rests on.
 */

// Node's `fs` through a COMPUTED specifier — this app ships no `@types/node`, so
// a bare `import "node:fs"` does not typecheck. The idiom `cssSource.ts`,
// `themeTokens.test.ts` and `classNameConvention.test.ts` use.
const NODE_FS = "node:" + "fs";
const { readdirSync, existsSync } = (await import(NODE_FS)) as {
  readdirSync: (
    path: string,
    options: { recursive: true; encoding: string },
  ) => string[];
  existsSync: (path: string) => boolean;
};
// Reads go through the SWEEP READER, not `readFileSync`: this file lists `src/`
// and then opens every path in a later loop, and vitest runs test files
// concurrently, so a path can be deleted between the two. See `sourceSweep.ts`
// for why skipping a vanished path is the true answer and what stays loud.
const sweep = createSourceSweep();

/** The module, for the non-vacuity probe below — it CREATES and DELETES a scratch
 *  file so the skip branch can be driven on purpose instead of waited for.
 *  Reached through the same COMPUTED specifier (no `@types/node` in this app). */
const NODE_FS_MODULE = (await import(NODE_FS)) as unknown as {
  writeFileSync: (path: string, data: string) => void;
  rmSync: (path: string, options?: { force?: boolean; recursive?: boolean }) => void;
  mkdirSync: (path: string, options?: { recursive?: boolean }) => void;
};

const BARREL = "src/lib/tauri.ts";
const DIR = "src/lib/tauri";

/** Normalise a `readdirSync` result to the `/`-spelled repo-relative paths every
 *  path this file compares is written in. On Windows `readdirSync` returns
 *  BACKSLASH paths, so the bare `src/${p}` mapping produced
 *  `src\lib\tauri.ts` and the vacuity guard's `toContain(BARREL)` reddened on a
 *  tree nothing had changed; `resolve()` also splits importers on `/`, so a
 *  backslash importer resolved to the wrong module and would have made the
 *  bypass guard itself blind. POSIX never emits `\` in a path, so this is a
 *  no-op there. CI caught it; every local run is POSIX. */
const relPath = (dir: string, p: string): string => `${dir}/${p.replace(/\\/g, "/")}`;

/** EVERY `.ts`/`.tsx` under `src/` — tests INCLUDED, see the header. */
const SOURCES = readdirSync("src", { recursive: true, encoding: "utf8" })
  .filter((p) => /\.tsx?$/.test(p))
  .map((p) => relPath("src", p))
  .sort();

/** Strip comments before scanning: a doc-comment that MENTIONS
 *  `lib/tauri/sessions` is prose, not an import — the
 *  `themeTokens.test.ts:697` lesson. */
const stripJsComments = (source: string): string =>
  source
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .filter((line) => !/^\s*\/\//.test(line))
    .join("\n");

/** Any module specifier: `from "…"`, `import("…")`, `import type … from "…"`. */
const SPECIFIER =
  /(?:\bfrom|\bimport)\s*\(?\s*(["'])((?:[^"'\\]|\\.)+)\1/g;

/** Resolve a specifier the way the bundler's `@` alias + Node resolution do.
 *  Returns the repo-relative path it points at, or `null` for a bare package. */
const resolve = (importer: string, spec: string): string | null => {
  let base: string;
  if (spec.startsWith("@/")) base = `src/${spec.slice(2)}`;
  else if (spec.startsWith("./") || spec.startsWith("../")) {
    const parts = importer.split("/").slice(0, -1);
    for (const seg of spec.split("/")) {
      if (seg === ".") continue;
      else if (seg === "..") parts.pop();
      else parts.push(seg);
    }
    base = parts.join("/");
  } else return null;
  // Extension candidates BEFORE the bare path, and before a directory: that is
  // Vite/`bundler` resolution order, and it matters here — once the split
  // lands, BOTH `src/lib/tauri.ts` and the directory `src/lib/tauri/` exist, and
  // resolving `./tauri` to the directory would hide every real edge.
  for (const cand of [`${base}.ts`, `${base}.tsx`, `${base}/index.ts`, base]) {
    if (existsSync(cand)) return cand;
  }
  return `${base} (unresolved)`;
};

/** Every edge that reaches INTO `src/lib/tauri/` from outside the allowed set.
 *  A path that vanished between the `SOURCES` listing and this read is skipped
 *  and recorded (see `sourceSweep.ts`); it is not an offender, it is gone.
 *
 *  `files` is a parameter rather than a read of `SOURCES` inside the loop, so the
 *  non-vacuity test below can drive THIS predicate — the one the guard runs, not
 *  a copy of it — over a listing it controls. Defaulting to `SOURCES` keeps every
 *  real call site unchanged. */
const directDomainImports = (files: readonly string[] = SOURCES): string[] => {
  const offenders: string[] = [];
  for (const file of files) {
    if (file === BARREL || file.startsWith(`${DIR}/`)) continue;
    const text = sweep.listed(file);
    if (text === null) continue;
    const src = stripJsComments(text);
    for (const match of src.matchAll(SPECIFIER)) {
      const resolved = resolve(file, match[2]!);
      if (resolved && resolved.startsWith(`${DIR}/`)) {
        const line = src.slice(0, match.index ?? 0).split("\n").length;
        offenders.push(`${file}:${line} → ${resolved}`);
      }
    }
  }
  return offenders.sort();
};

/** How a name-scan helper reads: `sweep.named` for a path a literal names,
 *  `sweep.listed` for one that came out of `domainModules()`. */
type SweepRead = (file: string) => string | null;

/** The names a file declares as exports (the scanner's view of a module's API).
 *  Returns `[]` for a listed file that vanished — see `sourceSweep.ts`. */
const exportedNames = (file: string, read: SweepRead = (f) => sweep.named(f)): string[] => {
  const text = read(file);
  if (text === null) return [];
  return text
    .split("\n")
    .flatMap((line) => {
      const m = line.match(
        /^export (?:declare )?(?:async function|function|interface|type|const|let|class) ([A-Za-z0-9_]+)/,
      );
      return m ? [m[1]!] : [];
    });
};

/** The names a file RE-EXPORTS: `export { a, b as c } from "…"` and
 *  `export type { a } from "…"` and `export * from "…"`. */
const reexportedNames = (
  file: string,
  read: SweepRead = (f) => sweep.named(f),
): string[] => {
  const text = read(file);
  if (text === null) return [];
  const src = stripJsComments(text);
  const names: string[] = [];
  for (const m of src.matchAll(
    /\bexport\s+(?:type\s+)?\{([^}]*)\}\s*from/g,
  )) {
    for (const part of m[1]!.split(",")) {
      const token = part.trim();
      if (!token) continue;
      const as = token.split(/\s+as\s+/);
      names.push((as[1] ?? as[0]!).trim());
    }
  }
  return names.sort();
};

/** The domain modules that exist right now (tests excluded — they declare
 *  nothing the barrel forwards). */
const domainModules = (): string[] =>
  existsSync(DIR)
    ? readdirSync(DIR, { recursive: true, encoding: "utf8" })
        .filter((p) => /\.tsx?$/.test(p) && !/\.test\.tsx?$/.test(p))
        .map((p) => relPath(DIR, p))
        .sort()
    : [];

/** --------------------------------------------------------------------------
 * THE PINNED PUBLIC API.
 *
 * The list below is the export set of `src/lib/tauri.ts` — a LITERAL on
 * purpose, for the same reason `tauri.test.ts` pins command names as literals
 * and `ipc/events.test.ts` refuses to read `IPC_EVENTS` back: recomputing the
 * expectation from the file under test makes the guard green on any change. A
 * name may only enter or leave this list on purpose, in a commit that says so.
 *
 * It measures **298** names, re-measured by COUNTING the array below at this commit
 * — 294 at the previous stamp plus FOUR that the confirmed Replace command adds:
 * `leverReplaceCorpus` (the runtime wrapper), `LeverReplaceOutcome`,
 * `LeverReplaceErrorKind`, and `LeverReplaceError`. The figures are re-measured,
 * not incremented, because prose counts go stale; the array is the expectation.
 *
 * It was re-measured by RUNNING the sweep at the email strip, before that: 215 then,
 * once the mail half left — 36 wire types and 42 `mail*`/`listenMail*` wrappers left
 * `TAURI_PUBLIC_API`, and the 42 wrappers left `TAURI_RUNTIME_API` too (which
 * measured **110** on the same tree, and now measures **118**), because a TYPE is not
 * a runtime value and none of the 36 enters it.
 *
 * An earlier version of this sentence said "178 names", one before that "133 names as
 * of issue #126/#127/#132", and one before that "107 names: 58 types + 49 functions";
 * all were prose no assertion reads and all went stale. THE ARRAY IS THE
 * EXPECTATION. The two figures above are stamped once, at this commit, for the reader
 * who wants to know how big the surface is without running the file.
 * -------------------------------------------------------------------------- */
const TAURI_PUBLIC_API = [
  "AccessPolicy",
  // (permissions-section T05) The two rule-model type names, added ON PURPOSE
  // per the header above: `FilePolicy.rules` is `AccessRule[]` and a rule's
  // `direction` is `AccessDirection`. Type-only — they vanish at runtime, so
  // `TAURI_RUNTIME_API` does NOT gain them.
  "AccessDirection",
  "AccessRule",
  "AcpSessionUpdate",
  "AcpToolCallStatus",
  "AgentDefinitionDto",
  "AgentDefinitionReportDto",
  // (issue #101) The declared-`permission:` wire types, added ON PURPOSE per the
  // header above. `AgentDefinitionReportDto.filePermission` is `AgentPermissionBlock | null`
  // and `.frontmatterNotes` is `AgentFrontmatterNote[]`; the block is an ordered
  // array of `[AgentToolKey, AgentPermissionRules]` pairs whose rules are
  // `AgentPermissionRule`s carrying an `AgentPermissionAction`, and a note's
  // unsupported arm carries an `AgentUnsupportedReason`. All SEVEN are type-only —
  // they vanish at runtime, so `TAURI_RUNTIME_API` does NOT gain them, exactly as
  // `AccessDirection`/`AccessRule` above.
  "AgentFrontmatterNote",
  "AgentNameResolution",
  "AgentOverride",
  "AgentOverrideFields",
  "AgentOverrides",
  "AgentOverrideSources",
  "AgentPermissionAction",
  "AgentPermissionBlock",
  "AgentPermissionRule",
  "AgentPermissionRules",
  "AgentToolKey",
  "AgentUnsupportedReason",
  "AppSettings",
  "AskQuestionDto",
  "AskResponsePayload",
  // (attention-alert click route, T2) The `attention-alert-clicked` payload —
  // the session id an alert's body click navigates to. TYPE-ONLY: it vanishes at
  // runtime, so `TAURI_RUNTIME_API` does NOT gain it (the
  // `AccessRule`/`AccessDirection` precedent); its wrapper
  // `listenAttentionAlertClicked` DOES, among the `listen*` entries below.
  "AttentionAlertClickedPayload",
  // (attention-alert cue, ADR 0133) The `attention-alert-sound` payload — the
  // logical preset id Rust hands the renderer. TYPE-ONLY: it vanishes at
  // runtime, so `TAURI_RUNTIME_API` does NOT gain it; its wrapper
  // `listenAttentionAlertSound` DOES, among the `listen*` entries below.
  "AttentionAlertSoundPayload",
  // (Task 5, remote switcher) The `remote-target-disconnected` payload — the
  // SSE stream to the connected target dropped. TYPE-ONLY: it vanishes at
  // runtime, so `TAURI_RUNTIME_API` does NOT gain it (the
  // `AccessRule`/`AccessDirection` precedent); its wrapper
  // `listenRemoteTargetDisconnected` DOES, among the `listen*` entries below.
  // Declared in `tauri/commands/remote.ts`, NOT in `types.ts` (at its ledger
  // row with zero headroom — the `leverPair` deviation).
  "RemoteTargetDisconnectedPayload",
  "RemoteTaskSession",
  "RemoteTaskDispatchErrorKind",
  "RemoteTaskDispatchError",
  // (Task 5, remote switcher) The three DTO types the four remote controller
  // commands traffics in — `RemoteTargetSummary` (one discoverable target),
  // `RemoteTargetList` (the `remote_list_targets` answer) and `ActiveTargetInfo`
  // (the `remote_get_active_target` answer). ALL THREE are TYPE-ONLY: they
  // vanish at runtime, so `TAURI_RUNTIME_API` does NOT gain them (the
  // `AccessRule`/`AccessDirection` precedent), while the four wrappers below
  // enter BOTH lists. Declared in `tauri/commands/remote.ts`, not in
  // `types.ts` (at its ledger row with zero headroom — the `leverPair`
  // deviation recorded above).
  "RemoteTargetSummary",
  "RemoteTargetList",
  "ActiveTargetInfo",
  // (issue #180 D1, spec §1, ADR 0100) The two Task-artifact wire shapes, added ON
  // PURPOSE per the header above. TYPE-ONLY — they vanish at runtime, so
  // `TAURI_RUNTIME_API` does NOT gain them (the `AccessRule`/`AccessDirection`
  // precedent). `Artifact` is the ONLY shape that carries artifact CONTENT and it
  // arrives from the single-artifact read alone; `ArtifactMeta` is what a write
  // answers with, deliberately without the content. The two command wrappers
  // (`writeArtifact`, `getArtifact`) are runtime values and enter BOTH lists, below.
  "Artifact",
  "ArtifactMeta",
  // (the workflow graph) The per-Space auto-chain guard ROW — the shape
  // `getAutoGuards` answers and `setAutoGuards` writes. TYPE-ONLY: it vanishes at
  // runtime, so `TAURI_RUNTIME_API` does NOT gain it (the
  // `AccessRule`/`AccessDirection` precedent, `Artifact`/`ArtifactMeta` immediately
  // above), while its two wrappers enter BOTH lists. Named for the Rust `Serialize`
  // type it mirrors rather than `AutoGuardsDto`, on the `SpaceRow` rule the board
  // block below states.
  "AutoGuards",
  // (T6a — the auto-advance chain's GUARD VERDICT) The two names
  // `workflowRunStep` trades in beyond the row it already carried: `AdvanceVerdict`
  // is what the command answers now (the row, plus whether the chain may take
  // another step and the EFFECTIVE bounds that decision was measured against), and
  // `ChainStop` is the reason-vocabulary it carries. BOTH are TYPE-ONLY — they
  // vanish at runtime, so `TAURI_RUNTIME_API` does NOT gain them (the
  // `AccessRule`/`AccessDirection` precedent, `AutoGuards` immediately above) while
  // the wrapper that returns them, `workflowRunStep`, is already in BOTH lists
  // below. Both are named for the Rust types they mirror rather than as
  // `AdvanceVerdictDto` / `ChainStopDto`, on the `SpaceRow` / `AutoGuards` rule.
  //
  // WHY THEY ENTER AT ALL rather than living inside `types.ts` unexported: the
  // runtime that consumes the verdict is a settle-handler in `src/`, and this
  // barrel is the only sanctioned path to a wire shape (the header of this file is
  // about exactly that). A type the runtime needs that is not reachable through the
  // barrel is a type the runtime will re-declare by hand — and a hand-copied
  // `maxSteps`/`ceilingUsd` pair is the duplicated guard policy the verdict exists
  // to remove.
  //
  // (mark-done node signal) `AdvanceAdvice` enters on the SAME precedent and for the
  // SAME reason: it is what `workflowAdvanceAdvice` answers with (whether the
  // Session's card advances, WHERE, and the EFFECTIVE bounds the decision was
  // measured against), and it is TYPE-ONLY — it vanishes at runtime, so
  // `TAURI_RUNTIME_API` does NOT gain it, while the wrapper that returns it enters
  // BOTH lists below. Named for the Rust `Serialize` type it mirrors
  // (`src-tauri/src/storage/db/advise.rs`) rather than as `AdvanceAdviceDto`, on the
  // `SpaceRow` / `AutoGuards` rule.
  "AdvanceAdvice",
  "AdvanceVerdict",
  "ChainStop",
  "attentionArm",
  "attentionDisarm",
  "LinuxSettings",
  "playAlertSound",
  "authMcpServer",
  "cancelSession",
  // (ADR 0135) The Chat Client Mode — the third narrowed session tenant. The three
  // command wrappers are RUNTIME values and enter BOTH lists; the one TYPE name they
  // traffic in, `ChatSessionRecord`, is TYPE-ONLY and lives HERE alone (the
  // `AccessRule`/`AccessDirection` precedent, and the `TaskAssistantSessionRecord`
  // whose shape it mirrors). They land in the SAME commit as their
  // `generate_handler!` entries and their `src/lib/tauri.ts` re-export lines, because
  // `scripts/check-commands.sh` reddens a registration with no wrapper and a wrapper
  // with no registration — and it has no allowlist arm in either direction.
  "ChatFilePolicy",
  "ChatSessionRecord",
  "ChatSettings",
  "chatStartSession",
  "chatResumeSession",
  "chatListSessions",
  "chatEnsureScratchpadSession",
  "chatPromoteScratchpadSession",
  // (ADR 0148) The Chat tenant's MEMORY panel: the row TYPE and its FOUR wrappers.
  //
  // `ChatMemoryRow` is TYPE-ONLY — it vanishes at runtime, so `TAURI_RUNTIME_API`
  // does NOT gain it (the `AccessRule`/`AccessDirection` precedent, and
  // `ChatSessionRecord` immediately above: the lifecycle row beside the table row of
  // the same tenant). Its FOUR wrappers are RUNTIME values, so all four are here AND
  // in `TAURI_RUNTIME_API`, in the commit that re-exports them from
  // `src/lib/tauri.ts` — this file's own rule that the wrapper, the re-export and the
  // registration are one change and not three.
  //
  // The registration half ALREADY EXISTS: `commands::chat_memories::*` is in
  // `src-tauri/src/lib.rs`'s `generate_handler!` and landed a wave before the
  // frontend did, so `scripts/check-commands.sh` was RED naming exactly these four
  // (`chat_list_memories`, `chat_update_memory`, `chat_delete_memory`,
  // `chat_clear_memories`) as registered with no consumer anywhere in `src/`. These
  // four wrappers are the consumer evidence that closes it, and they are the ONLY
  // consumer — there is deliberately no fifth wrapper, because a memory is written by
  // the model through the `remember` host verb and never by a hand-typed IPC call.
  //
  // Named for the landed Rust `Serialize` struct one-for-one (`ChatMemoryRow`,
  // `storage/db/chat_memories.rs`) rather than as `ChatMemoryRowDto`, on the
  // `SpaceRow` rule the board block states.
  "ChatMemoryRow",
  "chatListMemories",
  "chatUpdateMemory",
  "chatDeleteMemory",
  "chatClearMemories",
  "CloseReasonStr",
  "closeSession",
  "compactSession",
  // (task07a / finding 4) The compaction trigger vocabulary, added ON PURPOSE
  // per the header above: the `compaction_update` frame's `reason` field and
  // the store's `compacting` value are both this union, so the frame type
  // forces its return-type presence in the public surface. TYPE-ONLY — it
  // vanishes at runtime, so `TAURI_RUNTIME_API` does NOT gain it, exactly as
  // `AccessDirection`/`AccessRule` and the issue #101 seven above.
  "CompactionReason",
  "CompletionDirDto",
  "CompletionEntryDto",
  "ContentBlock",
  // (Task board, ADR 0090) The board command wrappers enter BOTH lists (they are
  // runtime values) and the FIVE wire shapes enter THIS list only (type-only,
  // the `AccessRule`/`AccessDirection` precedent). They land in the same commit as
  // the `src/lib/tauri.ts` re-export lines, per this file's own rule that a name
  // may only enter on purpose, in a commit that says so — `reorderTasks` entered
  // both in the commit that added its wrapper, and `startTaskSession` (A4, spec
  // §3) entered both in the commit that added its wrapper and its re-export.
  //
  // (issue #179, ADRs 0098 + 0099) The eight Stage/board-strict wrappers join it
  // here: six Stage verbs returning the already-pinned `StageDto`, plus the
  // Strict-workflow pair returning `void`/`boolean`. NO new TYPE name enters —
  // `StageDto` gains two FIELDS in the same commit, and widening an existing
  // interface moves neither list.
  "createStage",
  "createTask",
  "deleteSession",
  "deleteSpace",
  // (issue #179) Deletes a column; `deleteStage` refuses rather than stranding
  // cards, and the refusal sentence is the UI (see the wrapper's doc).
  "deleteStage",
  "editTask",
  "ensureAgentsDir",
  "ExternalHarnessConfig",
  "ExternalHarnessUsageDto",
  "ExternalUsageBucketDto",
  "ExternalUsageGroupDto",
  "externalOpen",
  "FilePolicy",
  "FontSettings",
  "GitDiffStat",
  "GitSummary",
  "SessionReceivedPayload",
  "SessionContextDirectoryPayload",
  "SessionSavedPayload",
  "SessionHandoffMode",
  "WorkflowEndpointKind",
  "WorkflowActionKind",
  "WorkflowEdgeDto",
  "WorkflowActionDto",
  "WorkflowLoopRunDto",
  "WorkflowGraphDto",
  "PullNextConfig",
  "LoopStepVerdict",
  "WorkflowActionInput",
  "WorkflowEdgeInput",
  "WorkflowFileScope",
  "WorkflowFileEntryDto",
  // (issue #180 D1, spec §1) The artifact READ — the one call that brings artifact
  // content over the wire. Returns `Artifact | null`: a missing artifact and a
  // missing Task both answer `null` (absence is an answer, not an error).
  "getArtifact",
  "getBoard",
  // (the workflow graph) The auto-chain guard READ — the seed for the editor's two
  // numeric fields, and the only thing that can tell "unset" from "set to the same
  // number". A RUNTIME value; its row type `AutoGuards` is TYPE-ONLY and lives above,
  // so this name enters `TAURI_PUBLIC_API` AND `TAURI_RUNTIME_API` while the type
  // enters this list alone (the `writeArtifact`/`Artifact` precedent two entries up).
  "getAutoGuards",
  // (issue #179) The Strict-workflow READ — the Switch seed that must agree with
  // the flag `move_task` enforces. Returns a primitive `boolean`, so no type name.
  "getBoardStrict",
  "getExternalHarnessUsage",
  "prepareCodex",
  "getProviderBudget",
  // (ADR 0121, Task 5) The desktop-owned Search-provider key's STATE read — a RUNTIME
  // wrapper, so it is here AND in `TAURI_RUNTIME_API`. The one TYPE name it answers
  // with, `SearchProviderKeyDto`, is declared below and stays out of the runtime list
  // (the `getAutoGuards`/`AutoGuards` precedent). It is registered in
  // `src-tauri/src/lib.rs` in THIS commit, and `scripts/check-commands.sh` counts the
  // wrapper's literal `invoke("get_search_provider_keys")` as that command's consumer
  // — a registration without an entry here reddens the gate and an entry without a
  // registration reddens this file.
  "getSearchProviderKeys",
  "getSettings",
  "getTask",
  "getWindowState",
  // (attention-alert click route, T2) The window raise the alert's body click
  // asks for. A RUNTIME value (a command wrapper, no payload), so it enters BOTH
  // lists; no TYPE name enters with it.
  "raiseAttentionWindow",
  "HistoryPage",
  "InteractiveEventPayload",
  "InteractiveRequestClosePayload",
  "InteractiveRequestPayload",
  "InteractiveResponseDto",
  "KnownProvider",
  // (card #115, plan D6) The lever notification signal's OUTCOME — what
  // `leverNotify` answers with — and the two-value KIND it takes. Both added ON
  // PURPOSE per this list's own header ("a name may only enter or leave this list
  // on purpose, in a commit that says so"): the commit that registers
  // `commands::lever::lever_notify` in `src-tauri/src/lib.rs` and re-exports its
  // wrapper from `src/lib/tauri.ts`.
  //
  // TYPE-ONLY, so BOTH enter THIS list ALONE and NOT `TAURI_RUNTIME_API`: a type
  // has no runtime key, and adding either there would fail that list's
  // `Object.keys(mod)` assertion. The RUNTIME wrapper `leverNotify` enters BOTH
  // lists, one entry below (the `getAutoGuards`/`AutoGuards` precedent). Both are
  // named for the Rust side they mirror rather than with a `Dto` suffix, on the
  // `SpaceRow` rule the board block states — `LeverNotifyOutcome` is the landed
  // `Serialize` struct, and `LeverNotifyKind` is lever's own `notify.Kind`
  // (`internal/notify/notifier.go`).
  // (total sync — the pairing entry point) The TWO type names `leverPair`
  // traffics in. TYPE-ONLY, so both enter THIS list ALONE and not
  // `TAURI_RUNTIME_API`: a type has no runtime key, and adding either there would
  // fail that list's `Object.keys(mod)` assertion.
  //
  // ⚠ AND THEY ARE DECLARED IN `tauri/commands/lever.ts` AND NOT IN
  // `src/lib/tauri/types.ts`, which is a DELIBERATE DEVIATION from the house
  // pattern rather than an oversight: `types.ts` sits at its ledger row with ZERO
  // headroom (`scripts/file-size-baseline.txt`), and the ratchet refuses
  // `measured_count > baseline_count` — so an interface added there would redden
  // `check-file-size.sh` and the repair would be a ledger edit outside this
  // feature's ownership. The reason is recorded at the declaration too.
  "LeverPairErrorKind",
  "LeverPairOutcome",
  // (total sync — THE TRIGGER) The TWO type names `leverSyncNow` traffics in. TYPE-ONLY, so
  // both enter THIS list ALONE and not `TAURI_RUNTIME_API`: a type has no runtime key, and
  // adding either there would fail that list's `Object.keys(mod)` assertion. Declared in
  // `tauri/commands/lever.ts` and NOT in `src/lib/tauri/types.ts`, on the same
  // zero-headroom deviation the two above record.
  "LeverSyncErrorKind",
  "LeverSyncOutcome",
  // (total sync — the destructive Replace command) Replace has its own outcome and
  // error vocabulary; it does not reuse Pull's five-key `leverSyncNow` contract.
  "LeverReplaceError",
  "LeverReplaceErrorKind",
  "LeverReplaceOutcome",
  "LeverNotifyKind",
  "LeverNotifyOutcome",
  // (total sync — the vault enrolment) The TWO type names `leverEnrol` traffics in.
  // TYPE-ONLY, so both enter THIS list ALONE and not `TAURI_RUNTIME_API`: a type has no
  // runtime key, and adding either there would fail that list's `Object.keys(mod)`
  // assertion. Declared in `tauri/commands/lever.ts` and NOT in
  // `src/lib/tauri/types.ts`, on the same zero-headroom deviation the two above record.
  "LeverEnrolErrorKind",
  "LeverEnrolOutcome",
  "LeverStatus",
  "LeverUnlockOutcome",
  "LeverUnlockErrorKind",
  "LeverLockOutcome",
  "LeverSyncAppliedPayload",
  "listAgentDefinitionReports",
  "listAgentDefinitionsForSpace",
  "listCompletionEntries",
  // (attention-alert click route, T2) The `attention-alert-clicked` listener —
  // a RUNTIME value (a function), so it enters BOTH lists; the payload type it
  // traffics in, `AttentionAlertClickedPayload`, is TYPE-ONLY and lives in
  // `TAURI_PUBLIC_API` only (the `AccessRule`/`AccessDirection` precedent).
  "listenAttentionAlertClicked",
  // (attention-alert cue, ADR 0133) The `attention-alert-sound` listener — a
  // RUNTIME value (a function), so it enters BOTH lists; the payload type it
  // traffics in, `AttentionAlertSoundPayload`, is TYPE-ONLY and lives in
  // `TAURI_PUBLIC_API` only (the `AccessRule`/`AccessDirection` precedent).
  "listenAttentionAlertSound",
  "listenLeverSyncApplied",
  "listenInteractiveEvent",
  "listenInteractiveRequest",
  "listenInteractiveRequestClose",
  "listenPermissionRequest",
  "listenSessionClosed",
  "listenSessionReceived",
  "listenSessionStalled",
  "listenSessionTitled",
  "listenSessionContextDirectory",
  "listenSessionSaved",
  "listenSessionUpdate",
  "listenSubagentClosed",
  "listenSubagentSessionStarted",
  "listenWindowState",
  "ListingDto",
  // (card #115, plan D6) The lever notification wrapper — a RUNTIME value, so it
  // enters `TAURI_RUNTIME_API` AND `TAURI_PUBLIC_API` in the commit that registers
  // `commands::lever::lever_notify` and re-exports it from `src/lib/tauri.ts`
  // (the `writeArtifact`/`Artifact` precedent). It adds exactly ONE TYPE name,
  // `LeverNotifyOutcome`, and that one stays in `TAURI_PUBLIC_API` ALONE — a type
  // has no runtime key, so adding it to THIS list would fail the
  // `Object.keys(mod)` assertion below. The literal `invoke("lever_notify")` inside
  // it is what `scripts/check-commands.sh` counts as the command's consumer.
  // (total sync — the pairing entry point) The RUNTIME wrapper. It enters BOTH
  // lists, and the TWO type names above are the only names that enter
  // `TAURI_PUBLIC_API` alone. The literal `invoke("lever_pair")` inside it is what
  // `scripts/check-commands.sh` counts as that command's consumer.
  // (total sync — the vault enrolment) The RUNTIME wrapper for `lever_enrol`, so it
  // enters this list AND `TAURI_RUNTIME_API`. Its TWO type names
  // (`LeverEnrolOutcome`, `LeverEnrolErrorKind`) are TYPE-ONLY and live in
  // `TAURI_PUBLIC_API` alone. The literal `invoke("lever_enrol")` inside it is what
  // `scripts/check-commands.sh` counts as that command's consumer.
  "leverEnrol",
  "leverPair",
  "leverNotify",
  "leverStatus",
  "leverUnlock",
  "leverLock",
  // (total sync — THE TRIGGER) The RUNTIME wrapper for `lever_sync_now`, so it enters this
  // list AND `TAURI_RUNTIME_API`. Its TWO type names (`LeverSyncOutcome`,
  // `LeverSyncErrorKind`) are TYPE-ONLY and live in `TAURI_PUBLIC_API` alone. The literal
  // `invoke("lever_sync_now")` inside it is what `scripts/check-commands.sh` counts as that
  // command's consumer.
  "leverSyncNow",
  "leverReplaceCorpus",
  "leverListSpaceLinks",
  "leverSetSpaceSyncKey",
  "SpaceSyncLink",
  "listKnownProviders",
  "listModels",
  "listProviderStatuses",
  "listSessions",
  "listSkills",
  "listSpaceListing",
  "listSpaces",
  "linkSession",
  "listTools",
  "loadHistory",
  "McpServerEntry",
  "MessageRow",
  "ModelDto",
  "MoveTaskOutcome",
  "OverrideSource",
  "moveTask",
  "PermissionOption",
  "PermissionOutcome",
  "PermissionRequest",
  "PermissionRequestPayload",
  "ProviderConfig",
  // (issue #126 / #127 / #132) The provider-auth suite: SIX RUNTIME names (the
  // five interactive-login wrappers + the spend/budget read) and the SIX
  // TYPE-ONLY wire names the provider row's editors name (`ProviderAuthMode`,
  // `ProviderOidcConfig`, `ProviderLoginStep`, `TeamDto`,
  // `ProviderBudgetRowDto`, `ProviderBudgetDto`). The type names vanish at
  // runtime, so `TAURI_RUNTIME_API` gains ONLY the six wrappers — the
  // `AccessRule`/`AccessDirection` precedent. This moves the pin 121 → 133
  // (the plan's §0c arithmetic said 131, having counted FOUR type names, while
  // its own §2.3 instruction re-exports SIX; the assertion compares the sorted
  // sets, so the tree wins — recorded as a deviation in the commit message).
  "ProviderAuthMode",
  "ProviderBudgetDto",
  "ProviderBudgetRowDto",
  "ProviderLoginStep",
  "ProviderOidcConfig",
  "providerLoginOauth",
  "providerLoginOidc",
  "providerLoginPasteToken",
  "providerLoginSsoChooseTeam",
  "providerLoginSsoPoll",
  "AttachedFileInfo",
  "AttachedFileKind",
  "inspectAttachedFile",
  "readClipboardImage",
  "readFileBytes",
  // (issue #179) The remaining five Stage/strict wrappers; `createStage`,
  // `deleteStage` and `getBoardStrict` entered above among their board siblings.
  "renameStage",
  "reorderSessions",
  "reorderSpaces",
  // (issue #179) The fourth instance of the reorder verb — column ORDER only,
  // never the transition graph (ADR 0099 keeps the two questions separate).
  "reorderStages",
  "reorderTasks",
  "respondInteractiveRequest",
  "respondPermission",
  "resumeSession",
  "rewindSession",
  "saveSettings",
  "scratchpadClearSession",
  "scratchpadEnsureSession",
  "getGitSummary",
  "getSessionGitSummary",
  "getSessionContextDirectory",
  "getWorkflowGraph",
  "upsertWorkflowEdge",
  "updateWorkflowEdge",
  "deleteWorkflowEdge",
  "createWorkflowAction",
  "updateWorkflowAction",
  "deleteWorkflowAction",
  "setWorkflowActionPosition",
  "updateTaskSessionStage",
  "stepWorkflowLoop",
  "recordWorkflowLoopFailure",
  "workflowLoopRunForSession",
  "creditWorkflowLoopTaskForSession",
  "releaseWorkflowLoopPick",
  "closeWorkflowLoop",
  "replaceWorkflowGraph",
  "listWorkflowFiles",
  "saveWorkflowFile",
  "deleteWorkflowFile",
  "scratchpadPromoteSession",
  "sendPrompt",
  // (ADR 0121, Task 5) The desktop-owned Search-provider key's STATE — the shape
  // `getSearchProviderKeys` answers and the reason that row is write-only: NO key
  // field, so a stored secret cannot cross IPC. TYPE-ONLY — it vanishes at runtime, so
  // `TAURI_RUNTIME_API` does NOT gain it (the `AccessRule`/`AccessDirection`
  // precedent, and `AutoGuards`/`Artifact` earlier in this list) while its TWO wrappers
  // enter BOTH lists. Named for the Rust `Serialize` DTO it mirrors rather than as
  // `SearchProviderKeyRow`, on the `SpaceRow` rule the board block below states. It is
  // NOT an `AppSettings` field — the value is queried from SQLite rather than carried in
  // the settings document — so no settings fixture gains a copy of it.
  "SearchProviderKeyDto",
  "SessionClosedPayload",
  "SessionConfigOption",
  "SessionConfigSelectGroup",
  "SessionConfigSelectOption",
  "SessionInfo",
  "SessionRecency",
  "SessionTitledPayload",
  "SessionUpdatePayload",
  "sessionRecency",
  // (ADR 0121, Task 5) The desktop-owned Search-provider key WRITE — a RUNTIME value,
  // so it is here AND in `TAURI_RUNTIME_API` (the `getSearchProviderKeys` entry above
  // gives the reason the pair enters together, in one commit with the `generate_handler!`
  // registration). An empty `apiKey` CLEARS the stored key, and the wrapper answers
  // `void`, so no TYPE name enters with it beyond `SearchProviderKeyDto` on the read.
  "setSearchProviderKey",
  // The card's TAGS write (the tags column). A RUNTIME wrapper, so it is here AND in
  // `TAURI_RUNTIME_API`, entering in the same commit as its `src/lib/tauri.ts`
  // re-export line and its `commands/task_tags.rs` `generate_handler!` entry — this
  // file's own rule: the three are one change and not three. It is deliberately NOT a
  // fourth argument on `editTask`: a tag set is replaceable as a unit where a title
  // is not, and `src-tauri/src/commands/tasks.rs` sits at its 735-code-line size
  // baseline. It answers the already-pinned `TaskRow`, so NO TYPE name enters with it.
  "setTaskTags",
  // (issue #179) The Strict-workflow WRITE (ADR 0099's per-Space opt-in).
  "setBoardStrict",
  "setSessionArchived",
  "setSessionConfigOption",
  // (issue #179) The two Stage writes: the launch Skill (ADR 0098) and the
  // outgoing transition graph (ADR 0099). Both return the pinned `StageDto`.
  "setStageNext",
  "setStageSkill",
  // (the workflow graph) The two per-COLUMN auto-advance writes. Both return the
  // already-pinned `StageDto`, which GAINS `auto`/`promptPrefix` in the same commit —
  // widening an existing interface moves neither list, but leaving it narrow would
  // make the wired type a lie about columns the database already answers for.
  "setStageAuto",
  "setStagePromptPrefix",
  // (the Workflows canvas) The third per-COLUMN Stage write and the third of the
  // three that answer the already-pinned `StageDto`, which GAINS
  // `positionX`/`positionY` in the same commit — widening an existing interface
  // moves neither list, but leaving it narrow would make the wired type a lie about
  // columns the database already answers for.
  "setStagePosition",
  // (the workflow graph) The auto-chain guard WRITE — the `setBoardStrict` twin, one
  // call for the PAIR, `void` back. `null` clears a guard to the shipped fallback and
  // `0` binds it to zero; the wrapper passes both through and never collapses them.
  "setAutoGuards",
  "setSpaceTrusted",
  "ShadowedAgent",
  "ShadowedSkill",
  "shellSandboxAvailable",
  "SkillInfo",
  "SkillRemoteDto",
  "installSkillRemote",
  "listSkillRemotes",
  "removeSkillRemote",
  "updateSkillRemote",
  "SpaceCheck",
  "spaceForPath",
  "SpaceRow",
  "StalledPayload",
  "StageDto",
  "StageWithTasks",
  "startSession",
  "startTaskSession",
  "StopReason",
  "SubagentClosedPayload",
  "SubagentFailureReason",
  "SubagentMetrics",
  "SubagentSessionStartedPayload",
  "TaskCardView",
  "TaskRow",
  "TaskSessionRow",
  // (spec D3/D12) The **Task badge** pair — TYPE-ONLY, so neither enters
  // `TAURI_RUNTIME_API` (the `SessionRecency` precedent: a boot-map row type lives
  // in this list alone). `TaskNumberRow` is the wire shape; `TaskBadge` is the
  // view type the store map holds, and it lives in `lib/tauri/types.ts` because it
  // leaves through this barrel.
  "TaskNumberRow",
  "TaskBadge",
  // (Task 4) The composer's `#` **Task Mention** catalog row — TYPE-ONLY, so it
  // is here alone and NOT in `TAURI_RUNTIME_API` (the `TaskBadge` block above is
  // the precedent: a TS-only view type in `lib/tauri/types.ts` leaves through
  // this barrel and never crosses the wire).
  "TaskMentionEntry",
  "TaskAssistantSessionRecord",
  "TeamDto",
  "testMcpServer",
  "testSearchProvider",
  // (spec D3/D9/D12) The app-wide **Task badge** read — a RUNTIME value, so it is
  // here AND in `TAURI_RUNTIME_API` (the `writeArtifact`/`getArtifact` precedent).
  "taskNumbers",
  "taskAssistantStartSession",
  "taskAssistantResumeSession",
  "taskAssistantListSessions",
  // (issue #180 D1, spec §1, ADR 0100) The artifact WRITE wrapper — a RUNTIME
  // value (the two TYPE names it traffics in, `Artifact`/`ArtifactMeta`, are
  // declared above and stay out of the runtime list).
  "writeArtifact",
  // The auto-advance chain's RUN RECORD — the TWO wrappers the runtime counts a
  // chain's steps and spend against. Both are runtime values, so both are here AND
  // in `TAURI_RUNTIME_API`; the one TYPE name they traffic in,
  // `WorkflowRunRow`, is declared above and stays out of the runtime list (the
  // `writeArtifact`/`Artifact` precedent). They enter in the commit that registers
  // the two commands in `src-tauri/src/lib.rs` — a command and its consumer are
  // one change here, because `scripts/check-commands.sh` reddens either half alone.
  // A THIRD name, `workflowRunOpen`, was DELETED from both lists along with its
  // wrapper, its command and its `Db` verb: nothing called it, and the consumer
  // gate could not see that because the wrapper's own `invoke("workflow_run_open")`
  // literal counted as its consumer.
  //
  // (mark-done node signal) `workflowAdvanceAdvice` is the THIRD name in this family
  // and it enters for the reason the paragraph above states: it is a RUNTIME wrapper,
  // registered in `src-tauri/src/lib.rs` in the same commit that adds its re-export
  // line here, and `check-commands.sh` counts its literal `invoke("…")` call site as
  // that command's consumer — so a registration without an entry here reddens the
  // gate, and an entry without a registration reddens this file. The one TYPE name it
  // trades in, `AdvanceAdvice`, is declared above and stays out of the runtime list
  // (the `workflowRunStep`/`WorkflowRunRow` precedent).
  "workflowAdvanceAdvice",
  "workflowRunClose",
  "workflowRunStep",
  "ToolCallContent",
  "WebSettings",
  "WindowFrameState",
  "WireApi",
  // The auto-advance chain's record — the shape nested inside the `AdvanceVerdict`
  // that `workflowRunStep` returns, so the runtime can
  // compare a chain against the two per-Space guards. TYPE-ONLY: it vanishes at runtime, so `TAURI_RUNTIME_API`
  // does NOT gain it (the `AccessRule`/`AccessDirection` precedent, and `AutoGuards`
  // earlier in this list) while its TWO wrappers enter BOTH lists. Named for the
  // Rust `Serialize` type it mirrors rather than as `WorkflowRunRowDto`, on the
  // `SpaceRow` rule the board block states.
  "WorkflowRunRow",
  // The Discard path's DELETE wrapper (wave 4). RUNTIME value returning `void`, so
  // like every other `invoke` wrapper it enters BOTH pinned lists — the TYPE-only
  // exemption (`AccessRule`/`AccessDirection`) does not apply to a function.
  // (round 2, FIX-1) The draft READ-BACK wrapper: repairing a draft has to load the
  // saved body before the composer is editable, because seeding from the outbox row
  // alone opened an empty composer whose first autosave destroyed the real draft.
  // RUNTIME value returning `DraftInput`, so it enters BOTH lists like every other
  // wrapper. It adds no new TYPE name — `DraftInput` is already pinned above — but
  // `SavedDraft` gains a `cleanupWarning` MEMBER (FIX-5), which likewise does not
  // move a pinned name.
  // (Task 5, remote switcher) The `remote-target-disconnected` listener and the
  // four controller command wrappers — every one a RUNTIME value, so every one
  // enters BOTH lists in the same commit as its `src/lib/tauri.ts` re-export
  // line and its Rust registration. The TYPE names they traffics in
  // (`RemoteTargetDisconnectedPayload`, `RemoteTargetSummary`,
  // `RemoteTargetList`, `ActiveTargetInfo`) are in `TAURI_PUBLIC_API` ONLY —
  // they vanish at runtime, so they never enter `TAURI_RUNTIME_API` (the
  // `AccessRule`/`AccessDirection` precedent).
  "listenRemoteTargetDisconnected",
  "remoteListTargets",
  "remoteGetActiveTarget",
  "remoteConnect",
  "remoteDisconnect",
  "sendSessionToRemote",
  "RemoteSessionTransferResult",
  "listRemoteTaskSessions",
  "dispatchTaskToRemote",
];

/** The RUNTIME values of the surface above (the rest are type-only and vanish
 *  at runtime — `Object.keys` of the real module equals this list). It measures
 *  **154** names, re-measured by COUNTING this array at this commit: 153 at the
 *  previous stamp plus ONE, `leverReplaceCorpus`, the confirmed Replace command's
 *  runtime wrapper. Its type names (`LeverReplaceOutcome`, `LeverReplaceErrorKind`,
 *  and `LeverReplaceError`) never enter here — a TYPE is not a runtime value.
 *
 *  The 114 -> 115 is NOT a new wrapper: `closeSession` has been a runtime export of
 *  the barrel all along and `TAURI_PUBLIC_API` has always pinned it. This list simply
 *  never named it, so the array measured 114 against a module exposing 115. The
 *  array was corrected to the module rather than the module trimmed to the array —
 *  dropping a real wrapper from the barrel would have been the "green and lying"
 *  outcome this file exists to prevent, and `SpaceTabs` / `SpacesList` call it. */
const TAURI_RUNTIME_API = [
  "attentionArm",
  "attentionDisarm",
  "playAlertSound",
  "authMcpServer",
  "cancelSession",
  // (ADR 0135) The Chat Client Mode's FIVE session wrappers — every one a RUNTIME
  // value, so every one enters here alongside `TAURI_PUBLIC_API`, in the same commit
  // as its `generate_handler!` entry (the gate reddens either half alone). The TYPE
  // they answer with, `ChatSessionRecord`, stays in `TAURI_PUBLIC_API` alone.
  "chatStartSession",
  "chatResumeSession",
  "chatListSessions",
  "chatEnsureScratchpadSession",
  "chatPromoteScratchpadSession",
  // (ADR 0148) The Chat MEMORY panel's FOUR wrappers — every one a RUNTIME value, so
  // every one enters here AND in `TAURI_PUBLIC_API` in the commit that re-exports it.
  // The one TYPE name they traffic in, `ChatMemoryRow`, is TYPE-ONLY and lives in
  // `TAURI_PUBLIC_API` alone (the `ChatSessionRecord` precedent immediately above).
  // These four are also what CLOSES `scripts/check-commands.sh`: it was RED naming
  // `chat_list_memories`, `chat_update_memory`, `chat_delete_memory` and
  // `chat_clear_memories` as registered with no consumer anywhere in `src/`, because
  // the Rust half landed a wave before the frontend did. There is no fifth wrapper —
  // a memory is written by the model through the `remember` host verb, never by a
  // hand-typed IPC call.
  "chatListMemories",
  "chatUpdateMemory",
  "chatDeleteMemory",
  "chatClearMemories",
  // THE OMISSION THIS ENTRY CLOSES. `closeSession` is a runtime wrapper the barrel
  // has always re-exported (`src/lib/tauri.ts`'s session block, beside
  // `compactSession`) and `TAURI_PUBLIC_API` has always pinned, but this list never
  // named it — so `Object.keys(mod)` measured 115 against a pinned 114 and the
  // assertion reddened on a barrel that was correct. It is a RUNTIME value like every
  // other `invoke` wrapper, so the TYPE-only exemption
  // (`AccessRule`/`AccessDirection`) does not apply and it belongs HERE and in
  // `TAURI_PUBLIC_API`. Consumers: `components/SpaceTabs.tsx` and
  // `components/SpacesList.tsx`, both of which close a Session through it.
  "closeSession",
  "compactSession",
  // (Task board, ADR 0090) The board wrappers. The SIX companion type names
  // (`StageDto`/`StageWithTasks`/`TaskCardView`/`TaskRow`/`TaskSessionRow`
  // `/MoveTaskOutcome`) are
  // in `TAURI_PUBLIC_API` ONLY — they vanish at runtime, so they never enter this
  // list (the `AccessRule`/`AccessDirection` precedent). No count stated here on
  // purpose: this file's own header says the ARRAY is the expectation.
  //
  // (issue #179, ADRs 0098 + 0099) The eight Stage/strict wrappers enter HERE too
  // — all eight are runtime values. `StageDto` gains two FIELDS in the same commit
  // and no TYPE name moves, for the reason spelled on `TAURI_PUBLIC_API`.
  "createStage",
  "createTask",
  "deleteSession",
  "deleteSpace",
  "deleteStage",
  "editTask",
  "ensureAgentsDir",
  "externalOpen",
  // (issue #180 D1, spec §1) The artifact READ wrapper (see `TAURI_PUBLIC_API`).
  "getArtifact",
  "getAutoGuards",
  "getBoard",
  "getBoardStrict",
  "getExternalHarnessUsage",
  "prepareCodex",
  // (ADR 0121, Task 5) The desktop-owned Search-provider key STATE read — a RUNTIME
  // value, so it enters BOTH lists in the same commit as its `generate_handler!` entry
  // and its `src/lib/tauri.ts` re-export line. The one TYPE name it answers with,
  // `SearchProviderKeyDto`, is TYPE-ONLY and lives in `TAURI_PUBLIC_API` alone (the
  // `getAutoGuards`/`AutoGuards` precedent immediately above).
  "getSearchProviderKeys",
  "getSettings",
  "getTask",
  "getWindowState",
  // (attention-alert click route, T2) The window raise the alert's body click
  // asks for. A RUNTIME value (a command wrapper, no payload), so it enters BOTH
  // lists; no TYPE name enters with it.
  "raiseAttentionWindow",
  // (card #115, plan D6) The lever notification wrapper — a RUNTIME value, so it
  // enters this list AND `TAURI_PUBLIC_API` in the commit that registers
  // `commands::lever::lever_notify` in `src-tauri/src/lib.rs` and re-exports it
  // from `src/lib/tauri.ts` (the `writeArtifact`/`Artifact` precedent: the ONE type
  // name it traffics in, `LeverNotifyOutcome`, is TYPE-ONLY and lives in
  // `TAURI_PUBLIC_API` alone, because a type has no runtime key).
  // (total sync — the pairing entry point) The RUNTIME wrapper for `lever_pair`,
  // so it enters this list AND `TAURI_PUBLIC_API`. No type name enters this list
  // with it: `LeverPairOutcome` and `LeverPairErrorKind` are TYPE-ONLY and live in
  // `TAURI_PUBLIC_API` alone (the `leverNotify`/`LeverNotifyOutcome` precedent two
  // blocks above).
  // (total sync — the vault enrolment) The RUNTIME wrapper for `lever_enrol`, so it
  // enters this list AND `TAURI_PUBLIC_API`. No type name enters this list with it:
  // `LeverEnrolOutcome` and `LeverEnrolErrorKind` are TYPE-ONLY and live in
  // `TAURI_PUBLIC_API` alone.
  "leverEnrol",
  "leverPair",
  "leverNotify",
  "leverStatus",
  "leverUnlock",
  "leverLock",
  // (total sync — THE TRIGGER) The RUNTIME wrapper for `lever_sync_now`, so it enters this
  // list AND `TAURI_PUBLIC_API`. No type name enters this list with it: `LeverSyncOutcome`
  // and `LeverSyncErrorKind` are TYPE-ONLY and live in `TAURI_PUBLIC_API` alone.
  "leverSyncNow",
  "leverReplaceCorpus",
  "leverListSpaceLinks",
  "leverSetSpaceSyncKey",
  "linkSession",
  "listAgentDefinitionReports",
  "listAgentDefinitionsForSpace",
  "listCompletionEntries",
  // (attention-alert click route, T2) The `attention-alert-clicked` listener —
  // a RUNTIME value (a function), so it enters BOTH lists; the payload type it
  // traffics in, `AttentionAlertClickedPayload`, is TYPE-ONLY and lives in
  // `TAURI_PUBLIC_API` only (the `AccessRule`/`AccessDirection` precedent).
  "listenAttentionAlertClicked",
  // (attention-alert cue, ADR 0133) The `attention-alert-sound` listener — a
  // RUNTIME value (a function), so it enters BOTH lists; the payload type it
  // traffics in, `AttentionAlertSoundPayload`, is TYPE-ONLY and lives in
  // `TAURI_PUBLIC_API` only (the `AccessRule`/`AccessDirection` precedent).
  "listenAttentionAlertSound",
  "listenLeverSyncApplied",
  "listenInteractiveEvent",
  "listenInteractiveRequest",
  "listenInteractiveRequestClose",
  "listenPermissionRequest",
  "listenSessionClosed",
  "listenSessionReceived",
  "listenSessionStalled",
  "listenSessionTitled",
  "listenSessionContextDirectory",
  "listenSessionSaved",
  "listenSessionUpdate",
  "listenSubagentClosed",
  "listenSubagentSessionStarted",
  "listenWindowState",
  "listKnownProviders",
  "listModels",
  "listProviderStatuses",
  "listSessions",
  "listSkills",
  "listSpaceListing",
  "listSpaces",
  "listTools",
  "loadHistory",
  // (issue #126 / #127 / #132) The provider-auth suite: the five interactive
  // login wrappers + the spend/budget read — SIX new RUNTIME values, landing in
  // the same commit as the `src/lib/tauri.ts` re-export lines (this file's own
  // header: a name may only enter the list on purpose, in a commit that says
  // so). The companion TYPE-ONLY names (ProviderAuthMode / ProviderOidcConfig /
  // ProviderLoginStep / TeamDto / ProviderBudgetRowDto / ProviderBudgetDto) are
  // in `TAURI_PUBLIC_API` ONLY — they vanish at runtime, so they never enter
  // this list (the `AccessRule`/`AccessDirection` precedent). 52 → 58.
  "getProviderBudget",
  "providerLoginOauth",
  "providerLoginOidc",
  "providerLoginPasteToken",
  "providerLoginSsoChooseTeam",
  "providerLoginSsoPoll",
  "moveTask",
  "inspectAttachedFile",
  "readClipboardImage",
  "readFileBytes",
  // (issue #179) The remaining five Stage/strict runtime wrappers; `createStage`,
  // `deleteStage` and `getBoardStrict` entered above among their board siblings.
  "renameStage",
  "reorderSessions",
  "reorderSpaces",
  "reorderStages",
  "reorderTasks",
  "respondInteractiveRequest",
  "respondPermission",
  "resumeSession",
  "rewindSession",
  "saveSettings",
  "scratchpadClearSession",
  "scratchpadEnsureSession",
  "getGitSummary",
  "getSessionGitSummary",
  "getSessionContextDirectory",
  "getWorkflowGraph",
  "upsertWorkflowEdge",
  "updateWorkflowEdge",
  "deleteWorkflowEdge",
  "createWorkflowAction",
  "updateWorkflowAction",
  "deleteWorkflowAction",
  "setWorkflowActionPosition",
  "updateTaskSessionStage",
  "stepWorkflowLoop",
  "recordWorkflowLoopFailure",
  "workflowLoopRunForSession",
  "creditWorkflowLoopTaskForSession",
  "releaseWorkflowLoopPick",
  "closeWorkflowLoop",
  "replaceWorkflowGraph",
  "listWorkflowFiles",
  "saveWorkflowFile",
  "deleteWorkflowFile",
  "scratchpadPromoteSession",
  "sendPrompt",
  "sessionRecency",
  // (ADR 0121, Task 5) The desktop-owned Search-provider key WRITE — the second of the
  // pair whose read entered above (`getSearchProviderKeys`). Both are RUNTIME values and
  // both land in this list in the same commit as their `src/lib/tauri.ts` re-export line
  // and their `generate_handler!` entry — this file's own rule: the three are one change
  // and not three.
  "setSearchProviderKey",
  // The card's TAGS write — a RUNTIME wrapper answering the already-pinned `TaskRow`,
  // so no TYPE name enters with it. It lands in this list in the same commit as its
  // `src/lib/tauri.ts` re-export line and its `commands/task_tags.rs` registration,
  // and it is a SEPARATE command rather than a fourth argument on `editTask` for the
  // two reasons that command's header states (a wholesale replace has no
  // KEEP/CLEAR/WRITE three-state, and `commands/tasks.rs` is at its size baseline).
  "setTaskTags",
  "setBoardStrict",
  // (the workflow graph) The FOUR workflow wrappers — the two per-Column writes
  // (`setStageAuto`, `setStagePromptPrefix`, both answering the already-pinned
  // `StageDto`) and the per-Space guard pair (`getAutoGuards` above, `setAutoGuards`
  // here). All FOUR are runtime values, so all four entered this list in the same
  // commit as their `src/lib/tauri.ts` re-export lines; exactly ONE TYPE name entered
  // with them (`AutoGuards`, `TAURI_PUBLIC_API` only). No count stated here — this
  // file's own header: the ARRAY is the expectation.
  "setAutoGuards",
  "setSessionArchived",
  "setSessionConfigOption",
  "setStageAuto",
  "setStageNext",
  // (the Workflows canvas) The node's hand-arranged position — a RUNTIME wrapper
  // (it answers the already-pinned `StageDto`, which gains `positionX`/`positionY`
  // in this commit, so no TYPE name enters with it). It enters this list in the same
  // commit as its `src/lib/tauri.ts` re-export line and its `generate_handler!`
  // registration, which is this file's own rule for entering a name: the three are
  // one change and not three. `scripts/check-commands.sh` counts THIS wrapper's
  // literal `invoke("set_stage_position")` as the command's only consumer until the
  // canvas's drag handler lands, and the header of that script says plainly why a
  // wrapper alone is the weak form of the evidence.
  "setStagePosition",
  "setStagePromptPrefix",
  "setStageSkill",
  "setSpaceTrusted",
  "shellSandboxAvailable",
  "installSkillRemote",
  "listSkillRemotes",
  "removeSkillRemote",
  "updateSkillRemote",
  "spaceForPath",
  "startSession",
  // (A4, spec §3) The Task board's Session starter — a RUNTIME wrapper (it
  // returns the already-pinned `SessionInfo`, so no TYPE name enters with it).
  "startTaskSession",
  "testMcpServer",
  "testSearchProvider",
  // The auto-advance chain's RUN RECORD — the TWO wrappers the runtime counts a
  // chain against. Both are runtime values (the `WorkflowRunRow` `workflowRunStep`
  // answers inside its verdict is TYPE-ONLY and lives in
  // `TAURI_PUBLIC_API` alone — the `Artifact`/`writeArtifact` precedent). They enter
  // in this commit, the same commit that adds their `src/lib/tauri.ts` re-export
  // lines, which is this file's own rule for entering a name. `check-commands.sh`
  // counts their literal `invoke("…")` call sites as the two commands' consumers,
  // so an entry here and a registration in `lib.rs` are one change and not two.
  // `workflowRunOpen` is DELETED from this list along with its wrapper, its command
  // and its `Db` verb — all dead IPC, and the consumer gate could not see that
  // because the wrapper's own `invoke("workflow_run_open")` literal counted as the
  // command's only consumer.
  //
  // (mark-done node signal) `workflowAdvanceAdvice` enters HERE TOO — it is a RUNTIME
  // value (a command wrapper), registered in `src-tauri/src/lib.rs` in this same
  // commit, and `check-commands.sh` counts its literal
  // `invoke("workflow_advance_advice")` call site as that command's consumer, which
  // is why a registration and an entry here are one change and not two. The one TYPE
  // name it trades in, `AdvanceAdvice`, is in `TAURI_PUBLIC_API` ONLY — it vanishes
  // at runtime (the `workflowRunStep`/`WorkflowRunRow` precedent one line above).
  "workflowAdvanceAdvice",
  "workflowRunClose",
  "workflowRunStep",
  // (spec D3/D9/D12) The app-wide **Task badge** read — a RUNTIME wrapper. It is
  // the ONLY name this commit adds to this list: the two TYPE names it traffics in
  // (`TaskNumberRow`, `TaskBadge`) are in `TAURI_PUBLIC_API` ONLY, the
  // `Artifact`/`ArtifactMeta` precedent.
  "taskNumbers",
  "taskAssistantStartSession",
  "taskAssistantResumeSession",
  "taskAssistantListSessions",
  // (issue #180 D1, spec §1, ADR 0100) The two Task-artifact command wrappers.
  // Both are RUNTIME values, so both enter this list AND `TAURI_PUBLIC_API`; the
  // two TYPE names they traffic in (`Artifact`, `ArtifactMeta`) are in
  // `TAURI_PUBLIC_API` ONLY, the `AccessRule`/`AccessDirection` precedent. Neither
  // wrapper is a model-facing tool — D1 is the human surface (see
  // `commands::tasks::tests::artifacts::d1_ships_no_model_facing_artifact_verb`).
  "writeArtifact",
  // The Discard path's DELETE wrapper (wave 4). RUNTIME value returning `void`, so
  // like every other `invoke` wrapper it enters BOTH pinned lists — the TYPE-only
  // exemption (`AccessRule`/`AccessDirection`) does not apply to a function.
  // (round 2, FIX-1) The draft READ-BACK wrapper: repairing a draft has to load the
  // saved body before the composer is editable, because seeding from the outbox row
  // alone opened an empty composer whose first autosave destroyed the real draft.
  // RUNTIME value returning `DraftInput`, so it enters BOTH lists like every other
  // wrapper. It adds no new TYPE name — `DraftInput` is already pinned above — but
  // `SavedDraft` gains a `cleanupWarning` MEMBER (FIX-5), which likewise does not
  // move a pinned name.
  // (Task 5, remote switcher) The `remote-target-disconnected` listener and the
  // four controller command wrappers — every one a RUNTIME value, so every one
  // enters BOTH lists in the same commit as its `src/lib/tauri.ts` re-export
  // line and its Rust registration. The TYPE names they traffics in
  // (`RemoteTargetDisconnectedPayload`, `RemoteTargetSummary`,
  // `RemoteTargetList`, `ActiveTargetInfo`) are in `TAURI_PUBLIC_API` ONLY —
  // they vanish at runtime, so they never enter this list (the
  // `AccessRule`/`AccessDirection` precedent). The literal `invoke("…")` call
  // sites inside `commands/remote.ts` are what `check-commands.sh` counts as
  // each command's consumer, so a registration and an entry here are one
  // change and not two.
  "listenRemoteTargetDisconnected",
  "remoteListTargets",
  "remoteGetActiveTarget",
  "remoteConnect",
  "remoteDisconnect",
  "sendSessionToRemote",
  "listRemoteTaskSessions",
  "dispatchTaskToRemote",
];

describe("the scanner actually reads the tree", () => {
  it("walks every source file including tests, and can resolve an import", () => {
    // Vacuity guard: a broken walk would leave every rule below green for the
    // wrong reason — the failure `themeTokens.test.ts` records being bitten by.
    expect(SOURCES.length).toBeGreaterThan(200);
    expect(SOURCES).toContain(BARREL);
    expect(SOURCES.some((f) => f.endsWith(".test.tsx"))).toBe(true);
    // Resolution is exercised on a REAL edge, not a synthetic one.
    expect(resolve("src/components/OpenAnchor.tsx", "../lib/tauri")).toBe(
      BARREL,
    );
    expect(resolve("src/components/OpenAnchor.tsx", "@tauri-apps/api/core")).toBe(
      null,
    );
    // And the alias form used across `src/components/settings/`.
    expect(resolve("src/components/settings/WebSearchSection.tsx", "@/lib/tauri")).toBe(
      BARREL,
    );
  });

  it("the scanner sees the mock seam it exists to protect", () => {
    // If this ever reads 0, the `vi.mock("@/lib/tauri")` factories were rewritten
    // and this whole file's premise is gone — a decision to record, not a silent
    // one. Comment-stripped, because THIS file names the idiom in prose and would
    // otherwise count itself: the first version of this assertion did exactly that
    // and reported 35 where the tree then had 33.
    const mockers = SOURCES.filter(
      (f) =>
        /\.test\.tsx?$/.test(f) &&
        /^\s*vi\.mock\(\s*["'][^"']*lib\/tauri["']/m.test(
          stripJsComments(sweep.listed(f) ?? ""),
        ),
    );
    // SET SIZE, pinned: 48 files mock the barrel by path. The number may only
    // move when a test file is added or removed, in a commit that says so — this
    // one moved 34 -> 35 when D2 wired `useAgentOverridesWrites` into `SpacesList`
    // and landed its test file, which mocks the barrel the documented way, and
    // 35 -> 36 when #85 added `store/modelCatalog.test.ts` (the catalog store the
    // subagent card's context % reads), and 36 -> 37 when the Permissions section
    // landed `components/settings/PermissionsSection.test.tsx`, which mocks the
    // barrel the documented way, and 37 -> 38 when task14b landed
    // `components/settings/McpSection.test.tsx` (the MCP badge's contract + the
    // parked needs-auth red), which mocks the barrel the documented way, and
    // 38 -> 39 when the chatstream decomposition moved `ChatStream`'s attachment
    // tests into `src/hooks/useChatAttachments.test.tsx`, which mocks the barrel
    // the documented way, and 39 -> 41 when the chatstream decomposition moved
    // the dispatch/queue/flush tests into `src/hooks/useChatPromptDispatch.test.tsx`
    // and `src/hooks/usePromptQueueFlusher.test.tsx`, which mock the barrel the
    // documented way, and 41 -> 43 when task06 (issue #135 §5) split the residual
    // `ChatStream.test.tsx` into `src/components/ChatStreamDirectoryCompletion.test.tsx`
    // and `src/components/ChatStreamChildGates.test.tsx`, which mock the barrel
    // the documented way, and 43 -> 44 when issue #126/#127/#132 landed
    // `components/settings/ProviderAuthSection.test.tsx` (the provider sign-in /
    // device-flow / paste-token surface), which mocks the barrel the documented
    // way, and 44 -> 45 when #143 added `hooks/useSessionTitleRecovery.test.ts`
    // (the focus-driven title re-read), which mocks the barrel the documented
    // way — it needs `listSessions` mocked, and this file's own rule is that a
    // mocker must spread, so an unlisted export still resolves — and 45 -> 46
    // when FE3 split `ChatStream.test.tsx`'s mention / file-completion picker
    // cluster into `src/components/ChatStreamMentionPicker.test.tsx`, which
    // mocks the barrel the documented way. The residual `ChatStream.test.tsx`
    // keeps its own barrel mock, so this is ONE new mocker and not two: the
    // other half of that split dissolved the residual `describe("ChatStream")`
    // into subject-named sibling describes inside the same file, and a
    // `describe` is not a module — dissolving a block costs no mocks at all.
    // The same arithmetic holds for 46 -> 47 when FE4 split `SpacesList.test.tsx`'s
    // Agents-modal cluster into `src/components/SpacesList.agents.test.tsx`, which
    // mocks the barrel the documented way (the Agents modal's own three catalog
    // sources plus the `saveSettings` write path, and the `getSettings` re-read its
    // read-modify-write pins); `SpacesList.test.tsx` keeps its mock for the 74 tests
    // that stayed (93 before the split, 19 moved out, none lost), so again ONE new
    // mocker and not two — and the dissolve half (the 2 Skills-button tests into a
    // sibling `describe` in the file that already mocks) costs nothing, exactly as
    // above: those 2 are inside the 74, because a `describe` that moves within its
    // own file changes no mock at all.

    //
    // And 47 -> 48 when FE2 moved
    // `src/lib/sessionLifecycle.ts` to `src/store/sessionLifecycle.ts`. That move
    // adds NO file — but the module had to re-spell its own mock from
    // `vi.mock("./tauri")` to `vi.mock("../lib/tauri")`, and it is the PATH this
    // assertion counts, so the file crossed from "not a barrel mocker by path" to
    // "one". This is the pin working, not drifting: from `store/` there is no
    // spelling of the barrel that does not name `lib/tauri`, and a barrel mocker
    // is exactly what the seam needs. It is NOT a new mock — the same factory,
    // the same `importActual` spread, one directory deeper.
    //
    // And 48 -> 50 when the task board's frontend surface (A3) landed
    // `src/store/tasks.test.ts` (the per-Space board store, driving
    // `getBoard`/`moveTask`/`reorderTasks`/`createTask`/`linkSession` — the
    // camelCase WRAPPER names, because the store imports the wrappers and mocking
    // the snake_case Rust command names would leave the real wrapper live and
    // rejecting in jsdom) and `src/components/TasksBoard.test.tsx` (the board
    // surface, which reaches the same wrappers THROUGH that store on mount). TWO new
    // mockers, not one: the store and the component each need the seam, and neither
    // can borrow the other's mock across a module boundary. The board's other two
    // test files are NOT mockers and do not move this count — `TaskCard.test.tsx`
    // renders a card from a `TaskRow` prop and `useDragCard.test.tsx` drives a hook
    // from a `stages` prop, so neither touches IPC at all, which is the shape the
    // seam prefers.
    // And 50 -> 52 when the New Task modal (A5) landed two test files, both of
    // which drive the barrel through the documented seam:
    // `components/NewTaskDialog.test.tsx` (the create-Task-then-Session send
    // path: `createTask` / `startTaskSession` / `sendPrompt` /
    // `setSessionConfigOption`, plus the composer's four catalog fetches) and
    // `components/SessionConfigBlock.test.tsx` (the new `sessionId` prop's write
    // path — `setSessionConfigOption`, which MUST be a mock or the isolation test
    // would be pinning a jsdom `invoke` rejection instead of WHICH SESSION ID was
    // written). Neither is a re-spelling of an existing mock: `SessionConfigBlock`
    // had NO test file before A5 (its behaviour was pinned from the outside,
    // through `SidePane.test.tsx`), and a prop no call site passes cannot be
    // pinned from a call-site test.
    //
    // THIS IS THE CENSUS MOVING FOR THE ONE REASON THE PIN ALLOWS — a test file
    // added, in a commit that says so. The barrel's OWN surface was NOT touched:
    // the two API pins below (`TAURI_PUBLIC_API`, `TAURI_RUNTIME_API`) are
    // untouched and green, because A5 adds no IPC wrapper — `startTaskSession`
    // and the four board commands shipped in A1/A4.
    // And 52 -> 54 when Task interaction (PR #178) landed TWO mockers, each
    // needing the seam for its own reason:
    //  - `src/store/taskLaunch.test.ts` — the launch orchestrator, which asserts on
    //    WHICH arguments reached the wire and in WHAT ORDER (create-before-start and
    //    move-before-start are load-bearing per ADR 0090's missing foreign key), and
    //    an assertion about an argument needs a spy rather than a real `invoke`.
    //  - `src/components/TaskDetailDialog.test.tsx` — the detail modal, which drives
    //    the same launch through its two buttons AND reads the skill catalog to decide
    //    whether those buttons are enabled at all. `listSkills` un-mocked would make
    //    every button permanently disabled in jsdom and the file would assert on a
    //    refusal rather than on the launch.
    // Neither re-spells an existing mock, and `src/lib/taskPrompt.test.ts` is NOT a
    // mocker — it asserts on a returned string and touches no IPC, which is the shape
    // the seam prefers.
    // And 54 -> 55 when T3 (issue #179 §8) landed ONE new mocker:
    // the board's stage dialog's own test file (since deleted, its cases re-homed to
    // the settings panel's suite), which mocked the barrel the
    // documented way (it drives the seven Stage verbs, the Strict pair and the
    // artifact pair through the store, and it counts `listSkills` calls to pin the
    // "the Skill Select shares the board's one catalog fetch" rule — an assertion
    // about a call count needs a spy rather than a real `invoke`). It spreads
    // `importActual` too, so the spread half moved 53 -> 54 and the one wholesale
    // replacement is still `hooks/useWindowMaximized.test.ts`.
    //
    // T3 touches NO other file of this one's: the barrel's OWN surface was already
    // widened by T1 (the eight Stage/Strict wrappers) and T4 (the two artifact
    // wrappers), so both pinned API lists below are untouched — this is the census
    // moving for the one reason the pin allows, a TS test file added, in a commit
    // that says so.
    //
    // (attention-alert click route, T2) This census did NOT move — 55 stayed 55 and
    // the `importActual` half stayed 54. The census counts test FILES that
    // `vi.mock` the barrel by path, and T2 adds none: its new wrapper lives in an
    // existing module (`tauri/events.ts`) and the `attention_arm` change only adds
    // an argument. A later reader must not "fix" this number — the census may only
    // move when a test file is added or removed, in a commit that says so.
    //
    // And 55 -> 56 for the SAME feature's other half (attention-alert click
    // NAVIGATION, T3), which is the addition this pin exists to record: ONE new
    // test file, `src/hooks/useAttentionAlertClick.ts`'s own, which mocks the
    // barrel the documented way because the listener's whole job is calling four
    // barrel exports in a fixed order and asserting an ORDER needs a spy rather
    // than a real `invoke`. It spreads `importActual` too, so the spread half moved
    // 54 -> 55 and the one wholesale replacement is STILL
    // `hooks/useWindowMaximized.test.ts`. The feature's other new test file,
    // `src/lib/attentionFocusSignal.test.ts`, is NOT a mocker — the signal module
    // holds no IPC, so that file imports it directly, which is the shape the seam
    // prefers. T2's paragraph above stays as written: it describes the commit that
    // left this number alone, and it was correct then.
    // And 56 -> 58 for the workflow-graph surface (T3's TypeScript half), which is the
    // addition this pin exists to record: TWO new test files, each mocking the barrel
    // the documented way because each asserts on something only a spy can show.
    //  - `src/store/tasks.workflows.test.ts` — the four new store actions, which assert
    //    WHICH arguments reached the wire and what the slice looks like before the
    //    command resolves (the optimistic half is only observable against a promise the
    //    case controls). It is a NEW FILE rather than more cases in
    //    `src/store/tasks.test.ts` because that file is BASELINED at its exact
    //    code-line count and the size ratchet refuses a baselined file growing by one
    //    line — the sibling file is the honest route, not a dodge.
    //  - that dialog's `.workflows` sibling test file — the row's Auto switch and
    //    extra-prompt field and the footer's guard fields, which drive the same four
    //    wrappers through the store from a real mount. `getAutoGuards` un-mocked would
    //    reject in jsdom and land its sentence in the store's `error` cell that the
    //    file's own error-line assertions read — the noisy-green case this file's
    //    premise is about, and the reason the dialog's shape file's own factory had to
    //    gain the same four names in this commit.
    // Neither re-spells an existing mock: the dialog's shape file pinned the dialog's
    // SHAPE and the Strict/add-field footers, and `tasks.test.ts` pins the board and
    // the #179/#180 actions. Both new files spread `vi.importActual` too, so the spread
    // half moved 55 -> 57 and the one wholesale replacement is STILL
    // `hooks/useWindowMaximized.test.ts`. The barrel's OWN surface moved in the same
    // commit (four runtime names + one type), which is a separate fact from this census
    // and is pinned by the two API lists below.
    // And 58 -> 59 for the auto-advance chain's runtime (T6b), which is the addition
    // this pin exists to record: ONE new test file,
    // `src/store/workflowChain.test.ts`, mocking the barrel the documented way because
    // the runtime's whole contract is WHICH arguments reach the three run-record
    // wrappers and what it does with the verdict — a `costDeltaUsd: null` versus `0`
    // assertion and a "the step that trips a bound does not move the card" assertion
    // both need a spy, not a real `invoke`. It spreads `vi.importActual` too, so the
    // spread half moved 57 -> 58 and the one wholesale replacement is STILL
    // `hooks/useWindowMaximized.test.ts`.
    // The feature's other new test file, `src/lib/workflowGraph.test.ts`, is NOT a
    // mocker: the extracted next-step derivation is a pure function over columns the
    // caller hands it and touches no IPC, so that file imports it directly — the shape
    // the seam prefers. The barrel's OWN surface is UNCHANGED by this commit: T6b adds
    // no wrapper and no type, it consumes the three `workflowRun*` verbs and the
    // `AdvanceVerdict` / `ChainStop` pair that T6a landed, so both pinned API lists
    // below are untouched.
    //
    // And 59 -> 62 for the Workflows canvas (the read-only graph view), which is the
    // addition this pin exists to record: THREE new test files, each mocking the barrel
    // the documented way because each mounts a surface that reaches the wire.
    //  - `src/components/workflows/WorkflowsCanvas.test.tsx` — the canvas itself, which
    //    LOADS `store/tasks` on mount (that store's `load` had exactly one call site
    //    before this view) and whose node click mounted the real stage dialog (the
    //    panel owns those fields now). An
    //    un-mocked `getAutoGuards` rejects in jsdom and writes its sentence into the
    //    store's `error` cell that this file's own error-line case reads — the exact
    //    noisy-green shape the seam exists to refuse.
    //  - `src/App.workflows.test.tsx` — `App`'s fourth view arm. It renders the whole
    //    `App` tree, so it needs the boot mocks, and it is a NEW FILE rather than cases
    //    in `App.test.tsx` because that file is BASELINED at its exact code-line count
    //    and the size ratchet refuses a baselined file growing by one line. The route
    //    `tasks.workflows.test.ts` took, for the reason stated there.
    //  - `src/components/SpacesList.workflows.test.tsx` — the third view door, for the
    //    same baselined-file reason (`SpacesList.test.tsx` is at its own recorded figure;
    //    the one assertion that change made STALE was rewritten in place there).
    // The feature's FOURTH new test file,
    // `src/components/workflows/workflowGraphLayout.test.ts`, is NOT a mocker: the
    // dagre layout is a pure function over the columns it is handed and imports
    // `StageDto` as a TYPE only, so it touches no IPC — the shape the seam prefers, and
    // the same reading `workflowGraph.test.ts` carries above. All THREE mockers spread
    // `vi.importActual` too, so the spread half moved 58 -> 61 and the one wholesale
    // replacement is STILL `hooks/useWindowMaximized.test.ts`. The barrel's OWN surface
    // is UNCHANGED by this commit: the canvas adds no IPC wrapper and no wire type, it
    // consumes the board read and the Stage verbs T1/T3/T4 landed, so both pinned API
    // lists below are untouched.
    // And 62 -> 65 for the workflow **settings panel** (the node-mode / workflow-mode
    // form the canvas will mount beside the graph), which is the addition this pin
    // exists to record: THREE new test files, each mocking the barrel the documented
    // way because each mounts a surface that reaches the wire through `store/tasks`.
    //  - `src/components/workflows/NodeSettingsBody.test.tsx` — the eight per-column
    //    fields, which are the dialog's `StageRow` controls re-homed. Every one of them
    //    is a Stage verb (`renameStage`, `setStageSkill`, `setStageNext`, `setStageAuto`,
    //    `setStagePromptPrefix`, `reorderStages`, `deleteStage`) and the file asserts on
    //    the ARGUMENTS that reach the wire — the "one keystroke is not one write" and
    //    "`[]` is not `null`" pins cannot be made against a real `invoke`.
    //  - `src/components/workflows/WorkflowSettingsBody.test.tsx` — the per-Space
    //    subjects (`getBoardStrict` / `setBoardStrict`, `getAutoGuards` /
    //    `setAutoGuards`, `createStage`). This is where the dialog's `.workflows` suite's
    //    guard and Strict cases live now, and they need the same in-flight / rejecting /
    //    echo-the-arguments control the dialog's suite had: `NULL` versus `0`, a failed
    //    read that leaves a control INERT, and a write that must be re-read.
    //  - `src/components/workflows/NodeSettingsPanel.test.tsx` — the shell, which pins
    //    that the per-Space reads fire in workflow mode and DO NOT fire in node mode.
    //    That assertion is only observable with the two readers spied.
    // The feature's FOURTH new test file,
    // `src/components/workflows/NodeDestinations.test.tsx`, is NOT a mocker: the
    // destination block takes its list and its two writes as props and reads no store,
    // so the file mounts it directly and touches no IPC — the shape the seam prefers, and
    // the same reading `workflowGraphLayout.test.ts` and `workflowGraph.test.ts` carry
    // above. All THREE mockers spread `vi.importActual` too, so the spread half moved
    // 61 -> 64 and the one wholesale replacement is STILL
    // `hooks/useWindowMaximized.test.ts`. The barrel's OWN surface is UNCHANGED by this
    // commit: the panel adds no IPC wrapper and no wire type, it consumes the Stage verbs
    // and the per-Space pairs that T1/T3/T4 and the workflow-graph work landed, so both
    // pinned API lists below are untouched.
    //
    // 65 -> 66 for `src/store/tasks.position.test.ts`, the store suite for the
    // canvas's `setStagePosition` action. It mocks the barrel the documented way
    // because the action it pins IS a barrel call — an un-mocked wrapper rejects in
    // jsdom and writes its sentence into the store's `error` cell that this file's
    // own revert cases read, which is the noisy-green shape the seam exists to
    // refuse. It spreads `vi.importActual` too, so the spread half moves 64 -> 65 and
    // the one wholesale replacement is STILL `hooks/useWindowMaximized.test.ts`.
    // THIS commit is the first of the two that also moves both pinned API lists
    // below: the canvas work adds one RUNTIME wrapper (`setStagePosition`), and the
    // already-pinned `StageDto` gains two FIELDS (`positionX`/`positionY`), which
    // widens an existing interface and so moves neither list on its own.
    //
    // And 66 -> 67 for the Workflows canvas EDITOR (drag-to-connect, drag-to-position,
    // Tidy up), which is the addition this pin exists to record: ONE new test file,
    // `src/components/workflows/WorkflowsCanvas.editor.test.tsx`, mocking the barrel the
    // documented way because the file's whole subject is WHICH arguments reach the wire
    // and what the slice looks like when they come back. Two things make the mock
    // load-bearing rather than convenient: `setStagePosition` and `setStageNext` are
    // stubbed to ANSWER THE STORED ROW built from their own arguments, because the
    // anti-snap-back round trip is a round trip only if the echo carries the pair (a
    // `mockResolvedValue([])` there would let the case assert on a fiction), and an
    // un-mocked `getAutoGuards` rejects in jsdom and writes its sentence into the store's
    // `error` cell that this file's own refused-write case reads — the noisy-green shape
    // the seam exists to refuse. It spreads `vi.importActual` too, so the spread half
    // moves 65 -> 66 and the one wholesale replacement is STILL
    // `hooks/useWindowMaximized.test.ts`.
    // The feature's OTHER new test file, `src/lib/workflowEdgeWrite.test.ts`, is NOT a
    // mocker: the edge-write rule is a pure function over the columns the caller hands it
    // and imports `StageWithTasks` as a TYPE only, so it touches no IPC — the shape the
    // seam prefers, and the same reading `workflowEdgeWrite.ts`'s own header and
    // `workflowGraphLayout.test.ts` and `workflowGraph.test.ts` carry above. The barrel's
    // OWN surface is UNCHANGED by this commit: the editor adds no IPC wrapper and no wire
    // type, it consumes the `setStagePosition` / `setStageNext` pair the previous two
    // commits landed, so both pinned API lists below are untouched.
    // 67 -> 65 for the RETIREMENT of the board's stage dialog, which is the removal
    // this pin exists to record: TWO test files deleted, both of them mockers, both of
    // them the dialog's own two suites, in `src/components/` — the dialog's shape file
    // (46 cases: the dialog's shape and its Strict/add-field footers) and its
    // `.workflows` sibling (29 cases: the row's Auto switch and extra-prompt field and
    // the footer's guard fields). Neither was deleted
    // before its cases moved: 49 of the 75 are re-pinned under the settings panel by
    // NAME (`NodeSettingsBody` / `NodeDestinations` / `NodeSettingsPanel` /
    // `WorkflowSettingsBody` test files, 97 cases between them), 16 more are the same
    // assertion under the panel's column vocabulary ("row" → "column", "Stage" →
    // "column"), and the remaining 10 are obsolete because the surface they pinned is
    // gone — the dialog's filter (2 cases), the dialog's Close button (1), the row's
    // `role="button"` nesting guards (4, the panel is a plain `<div>` with no row
    // affordance to bubble INTO), the dialog's footer Switch mount (1) and the dialog's
    // one-row-per-Stage title (1). The board's `Configure` door navigates to the canvas
    // now instead of mounting a dialog, so `TasksBoard.test.tsx` lost its three
    // dialog-mount cases and gained two navigation cases; it was already a mocker and
    // its count does not move, and neither does `App.workflows.test.tsx`'s, whose new
    // case pins the seam this commit wires.
    // Both DELETED files spread `vi.importActual`, so the spread half moves 66 -> 64
    // and the one wholesale replacement is STILL `hooks/useWindowMaximized.test.ts`.
    // The barrel's OWN surface is UNCHANGED by this commit: retiring a dialog removes no
    // IPC wrapper and no wire type — every verb the dialog drove is driven by the panel
    // instead — so both pinned API lists below are untouched. NO new test file is added
    // here either (the new cases go in the two existing files above, one of which is
    // baselined and one of which has room), so this is the census moving for the only
    // reason the pin allows: test files removed, in a commit that says so.
    // 65 -> 69 for the **session `ready` mark and the board's silent refresh**, FOUR
    // new mockers. All FOUR mock the barrel the documented way and all FOUR spread
    // `vi.importActual`, so the spread half moves 64 -> 68 and the one wholesale
    // replacement is STILL `hooks/useWindowMaximized.test.ts`.
    // WHY each one needs the seam rather than taking the cheaper no-mock shape:
    // `src/store/tasksRefresh.test.ts` pins `useTasks.refresh()`, whose entire subject
    // is that it re-runs the board read WITHOUT writing `loading` — the assertion is
    // about the call and about what the store does not do, so it needs a spy on the
    // wrapper, not a real `invoke`. `src/components/TasksBoardAutoRefresh.test.tsx`
    // pins the debounced settle-triggered refresh, which is unobservable unless the
    // board read is countable. `src/components/TasksBoardReady.test.tsx` mounts the
    // board, and an un-mocked `getBoard` rejects in jsdom and writes its sentence into
    // the store's `error` cell the render then paints — the noisy-green shape the seam
    // exists to refuse. `src/store/sessionReadyMark.test.ts` drives the history seed
    // that restores a `ready` mark after a restart, and that seed IS a barrel call.
    // The feature's FIFTH new test file, `src/components/TaskCardReady.test.tsx`, is
    // NOT a mocker: `TaskCard` is presentational and subscribes to no store, so the
    // glyph is pinned by handing the card a prop and mounting it directly — the shape
    // the seam prefers, and the same reading `workflowEdgeWrite.test.ts` and
    // `workflowGraphLayout.test.ts` carry above. That asymmetry is the point: the one
    // file testing the MARK itself needs no IPC at all, and the four testing the
    // plumbing around it do.
    // The barrel's OWN surface is UNCHANGED by this commit: the `ready` mark is a
    // convention read off todos that already cross the wire, and the refresh reuses the
    // existing `get_board` wrapper — so no IPC wrapper and no wire type is added or
    // removed, and both pinned API lists below are untouched. NO migration and NO
    // `src-tauri/` change: a model-facing verb would need one, which is exactly why the
    // mark is a convention (ADR 0102 / #183 is the real fix). See
    // `docs/features/session-ready-marker.md`.
    // 69 -> 70 for `src/store/tasks.edit.test.ts`, the store suite for the card-text
    // write `useTasks.editTask`: ONE new mocker, mocking the barrel the documented way
    // because the action it pins IS a barrel call and its whole subject is WHICH
    // positional arguments reach the wire (`undefined` keep / `null` clear / string
    // write). It spreads `vi.importActual`, so the spread half moves 68 -> 69 and the
    // one wholesale replacement is STILL `hooks/useWindowMaximized.test.ts`. The
    // barrel's OWN surface is UNCHANGED: `editTask` was already exported and is
    // already in both pinned API lists below.
    // 70 -> 71 for the Task detail modal redesign: `components/TaskDetailDialog.edit.test.tsx`, which mocks the barrel the documented way and spreads `vi.importActual` (the spread half moves 69 -> 70); the four `components/tasks/*` child tests are presentational and NOT mockers.
    // 71 -> 72 for the ready mark moving onto the board read: ONE new mocker,
    // `src/store/boardReadyMarks.test.ts`, the store suite for the board feed that
    // writes the `ready` slot from `TaskCardView.ready`. It needs the seam for the
    // same reason `tasksRefresh.test.ts` does — its subject IS the `get_board` call,
    // and a case that says "a `refresh` feeds the marks too, not only a `load`" or "a
    // failed read leaves the marks as they were" is unobservable without a spy on the
    // wrapper (a real `invoke` rejects in jsdom and lands its sentence in `error`).
    // It spreads `vi.importActual`, so the spread half moves 70 -> 71 and the one
    // wholesale replacement is STILL `hooks/useWindowMaximized.test.ts`.
    // NO mocker is REMOVED by this commit: `sessionReadyMark.test.ts`,
    // `TasksBoardReady.test.tsx` and `taskPrompt.test.ts` are all edited in place and
    // the first two keep mocking. The two `src/lib` files this commit DELETES (the
    // retired marker's vocabulary module and its test) are neither a mocker — the
    // module owned two STRINGS and read no store — so removing them cannot move this
    // count. The barrel's OWN surface is UNCHANGED: no
    // IPC wrapper and no wire type is added or removed (`TaskCardView.ready` landed in
    // an earlier commit of this line of work), so both pinned API lists below are
    // untouched.
    // 72 -> 73 for the move verb's own test sibling: `src/store/taskMove.test.ts`, the
    // mirror file ADR 0113 requires and `taskMove.ts`'s header already cited. It needs
    // the seam for the same reason every other store mocker does — its subject IS the
    // `move_task` wrapper, and the arm under test is the one that ANSWERS `null` when that
    // wrapper rejects, which is unobservable without a spy (a real `invoke` rejects in
    // jsdom for the wrong reason). It spreads `vi.importActual`, so the spread half moves
    // 71 -> 72 and the one wholesale replacement is STILL
    // `hooks/useWindowMaximized.test.ts`. The barrel's OWN surface is UNCHANGED: no IPC
    // wrapper and no wire type is added or removed by this commit, so both pinned API
    // lists below are untouched.
    // 73 -> 74 for the claim path's own test sibling: `src/store/taskLaunch.claim.test.ts`,
    // the ADR 0113 mirror file `taskLaunch.test.ts` needed once the parent reached 998
    // code lines against ADR 0112's 1,000-line test gate. It is a SPLIT, not an addition of
    // coverage: `consumeAdvanceAdvice — the claim path` moved out of the parent verbatim
    // (6 tests out, 6 tests in, leaf-name diff reports loss = 0), so the tree gained a FILE
    // and no test. It needs the seam for the same reason every other store mocker does — its
    // subject IS the `get_task` / `list_skills` / `move_task` / `start_task_session` wrappers,
    // and the arms under test are the ones that REJECT, which is unobservable without a spy
    // (a real `invoke` rejects in jsdom for the wrong reason). It spreads
    // `vi.importActual`, so the spread half moves 72 -> 73 and the one wholesale replacement
    // is STILL `hooks/useWindowMaximized.test.ts`. The parent `taskLaunch.test.ts` REMAINS a
    // mocker — it keeps mocking, so no mocker is removed by this commit. The barrel's OWN
    // surface is UNCHANGED: no IPC wrapper and no wire type is added or removed, so both
    // pinned API lists below are untouched.
    // 74 -> 78 for ProviderSection extraction (`components/settings/ProviderSection.test.tsx`)
    // and the **automatic update check and the update dot** (ADR 0121), FOUR
    // new mockers: `components/settings/ProviderSection.test.tsx`,
    // `components/settings/SettingsPage.updateDot.test.tsx`,
    // `components/SpacesList.updateDot.test.tsx` and `App.updateCheck.test.tsx`. Each one
    // mocks `@/lib/tauri` the documented way and SPREADS `vi.importActual`, so the spread
    // half moves 73 -> 77 and the one wholesale replacement is STILL
    // `hooks/useWindowMaximized.test.ts`. The updater's own wrappers are a separate seam
    // (`@/lib/update`, mocked wholesale, see `tauriBoundary.test.ts`'s `PARALLEL_IPC_MODULES`),
    // so none of the four adds a barrel IPC wrapper or a wire type: the barrel's public
    // surface is UNCHANGED and both pinned API lists below are untouched.
    // 78 -> 79 for the ink pin's own subject file: `components/TasksBoardNoteInk.test.tsx`,
    // added because `TasksBoard.test.tsx` sits at 998 code lines against the 1,000-line test
    // gate, so a case costing more than two lines has to live next door (the precedent is
    // `TasksBoardReady.test.tsx`, which split off the same production file for the same
    // ratchet). It needs the seam for the reason every other board mocker does — mounting the
    // real `TasksBoard` over the real stores fires the mount `get_board` read, and a real
    // `invoke` rejects in jsdom and would paint an error line over the surface under test. It
    // SPREADS `vi.importActual`, so the spread half moves 77 -> 78 and the one wholesale
    // replacement is STILL `hooks/useWindowMaximized.test.ts`. NO mocker is REMOVED. The
    // barrel's OWN surface is UNCHANGED: this commit adds no IPC wrapper and no wire type
    // (`MoveTaskOutcome.boostError` is Task 1's, already in the pinned lists), so both pinned
    // API lists below are untouched.
    // 79 -> 80 for `components/SpacesList.stageDividers.test.tsx` (stage
    // separators in the permanent sidebar, added as a sibling because
    // `SpacesList.test.tsx` is baselined against the 1,000-line test ratchet).
    // Spreads `vi.importActual`, so the spread half moves 78 -> 79.
    // 80 -> 79 after removing `SpacesList.agents.test.tsx` (the Agents editor
    // moved from the sidebar modal into Settings → Agents, tested by
    // `AgentsSection.test.tsx` without mocking the barrel).
    // 79 -> 80 for `store/workflows.test.ts` (workflow preset library & apply).
    // 80 -> 81 for `components/onboarding/OnboardingFlow.test.tsx`.
    // 81 -> 82 for `components/settings/SkillsSection.test.tsx`.
    // 82 -> 83 for `components/SubagentWorkspace.test.tsx`.
    // 83 -> 83 (net 0): added `App.mail.test.tsx` (+1/+1) and dropped the unused
    // barrel mock from `components/SpacesList.updateDot.test.tsx` (-1/-1) when the
    // update dot moved onto `ModeSwitcher`.
    // 83 -> 84 for `src/store/mail.test.ts` (+1/+1, spreads `vi.importActual`).
    // 84 -> 85 for `src/components/mail/MailWorkspace.test.tsx` (+1/+1, spreads `vi.importActual`).
    // 85 -> 86 for `src/store/mailAi.test.ts` (+1/+1, spreads `vi.importActual`).
    // 86 -> 87 for `src/store/mailLinks.test.ts` (+1/+1, spreads `vi.importActual`).
    // 87 -> 89 for `src/components/mail/MailComposer.test.tsx` and
    // `src/components/mail/MailThreadList.test.tsx` (+2/+2, both spread
    // `vi.importActual`). Both mount a real mail component over the real stores:
    // the composer to hold a debounced `mailSaveDraft` open past its timer, the
    // list to drive the paged `mailListThreads` fetch from a click. Neither adds
    // a barrel IPC wrapper or a wire type, so both pinned API lists below are
    // untouched. NO mocker is REMOVED.
    // 89 -> 90 for `src/components/mail/MailReadingPane.test.tsx` (+1/+1, spreads
    // `vi.importActual`): it mounts the reading pane to hold the Reply seed, which
    // is an IPC-shaped payload assertion and cannot be made against the store
    // alone. Unlike the two above, THIS commit does add a barrel IPC wrapper and
    // three fields on an already-pinned draft wire type, so both pinned API lists
    // below DO move — the wrapper is a RUNTIME value and enters both, and the
    // three fields are members of an already-pinned interface rather than new names,
    // so no TYPE name moves. NO mocker is REMOVED.
    // 90 -> 91 for `src/components/mail/UndoSendToast.test.tsx` (+1/+1, spreads
    // `vi.importActual`): the outbox toast had no test file at all — it was covered
    // only through `MailWorkspace.test.tsx`, which is exactly why its
    // `status === "queued"` filter could swallow a `failed` row unnoticed, since the
    // workspace test only ever queues. It mounts the toast to render a `failed` and
    // a `sending` entry, and it mocks the barrel because the toast's Retry reaches
    // the wire through the store's `mailQueueSend`. It adds NO barrel IPC wrapper
    // and NO wire type (`editDraft`, `draftSeedFromMessage` and
    // `draftSeedFromOutboxEntry` are `store/mail` exports, not barrel ones, and
    // `QueueSendParams` lives in the store too), so BOTH pinned API lists below are
    // untouched. NO mocker is REMOVED.
    // 91 -> 92 for `src/store/mailDraftRepair.test.ts` (+1/+1, spreads
    // `vi.importActual`): a NEW store test file, added because `store/mail.test.ts`
    // sits 56 code lines under the 1,000-line test ratchet and draft REPAIR is its own
    // subject. It mocks the barrel the documented way because repairing a draft is a
    // `mailGetDraft` read. THIS commit also adds a barrel IPC wrapper
    // (`mailGetDraft`, round-2 FIX-1), so BOTH pinned API lists above DO move — the
    // wrapper is a RUNTIME value and enters both. No new TYPE name moves:
    // `DraftInput` is already pinned, and `SavedDraft.cleanupWarning` (FIX-5) is a
    // MEMBER of an already-pinned interface. NO mocker is REMOVED.
    // 92 -> 93 for `src/store/mailComposerIdentity.test.ts` (+1/+1, spreads
    // `vi.importActual`): a NEW store test file for the composer identity invariant
    // (PR #245 wave 8b — `saveDraft` / `discardDraft` / `editDraft` / `queueSend`
    // each writing the composer they RESUMED into instead of the one they started
    // for). It is a separate file for the same reason `mailDraftRepair.test.ts` is:
    // `store/mail.test.ts` sits 37 code lines under the 1,000-line test gate and
    // composer identity is its own subject. It needs the seam because every case
    // DEFERS the awaited wrapper — `mailSaveDraft`, `mailDeleteDraft`,
    // `mailGetDraft`, `mailQueueSend` — opens a different composer while it is
    // pending, and resolves it; a test that cannot hold a wrapper open cannot
    // interleave, and a guard test that does not interleave proves nothing. THIS
    // commit adds NO barrel IPC wrapper and NO wire type (the guard lives in
    // `store/mailComposerIdentity.ts`, the third draft mapper moved to
    // `lib/mailDraftSeeds.ts`, and both are store/lib exports, not barrel ones), so
    // BOTH pinned API lists above are untouched. NO mocker is REMOVED.
    // 93 -> 95 for TWO new `src/store` test files (+2/+2, both spread
    // `vi.importActual`), PR #245 wave 9: `mailListPaging.test.ts` (the thread-list
    // request identity — a page may only append to the list it was fetched for, and a
    // refresh re-fetches the loaded range) and `mailAccountSwitch.test.ts` (account
    // loss has ONE owner, so the `disconnected` event and the disconnect command can
    // arrive in either order). Separate files for the standing reason:
    // `store/mail.test.ts` sits 37 code lines under the 1,000-line test gate, and
    // these are two subjects of their own. Both need the seam because every case
    // DEFERS the awaited wrapper — `mailListThreads`, `mailListMailboxes`,
    // `mailDisconnectAccount` — moves the view while it is pending, then resolves it;
    // a test that cannot hold a wrapper open cannot interleave, and a guard test that
    // does not interleave proves nothing. THIS commit adds NO barrel IPC wrapper and
    // NO wire type (the list token lives in `lib/mailPaging.ts` and the account-loss
    // decision in `store/mailAccountLoss.ts`, and `listVersion` / `settleAccountLoss`
    // are STORE fields, not barrel ones), so BOTH pinned API lists above are
    // untouched. NO mocker is REMOVED.
    // 96 -> 97 for `src/App.boardWrite.test.tsx` (+1/+1, spreads `vi.importActual`):
    // the mid-turn board-write raiser's wiring file. It mounts `App`, walks into the
    // Tasks view and pushes a real `tool_call` / `tool_call_update` pair through the
    // callback `App` handed `listenSessionUpdate`, because the seam that raises
    // `store/boardWriteSignal` is `App`'s own `createBatchedSessionUpdate` callback and
    // no component test can see it. It carries `App.workflows.test.tsx`'s WHOLE boot
    // mock list for the reason that file's header gives: this factory spreads
    // `importActual`, so an un-mocked boot fetch or `listen*` reaches the real
    // `invoke`/`listen()` and rejects in jsdom. It adds NO new `listen*` registration
    // to `App.tsx` and NO barrel IPC wrapper and NO wire type (the raiser is a
    // `store/boardWriteSignal` export, not a barrel one), so BOTH pinned API lists
    // above are untouched. NO mocker is REMOVED.
    // 97 -> 98 and 96 -> 97 for `src/hooks/useAttentionAlertSound.ts`'s test file
    // (+1/+1, spreads `vi.importActual`), ADR 0133 (2026-12-05): the new
    // app-scoped Attention-alert CUE listener (`useAttentionAlertSound`), which
    // registers `listenAttentionAlertSound` and hands the payload's preset id to
    // `lib/alertSound.ts`'s `playAlertCue`. It mocks the barrel the documented way
    // because its registration IS a barrel wrapper, and it spreads `importActual`
    // like every sibling hook test. BOTH census numbers move for the ONE reason
    // this pin allows — a new test file — and nothing else moves here: the wrapper
    // and the payload type this commit adds to the barrel are pinned in the two
    // API lists above (the wrapper is a RUNTIME value and enters both; the payload
    // is TYPE-ONLY and enters `TAURI_PUBLIC_API` alone), and `lib/alertSound.ts` is
    // deliberately NOT a barrel export (the `attentionFocusSignal.ts` precedent), so
    // it adds no name to either list. NO mocker is REMOVED.
    // (ADR 0135 — the Chat Client Mode's IPC surface) This commit lands the three
    // `chat_*` commands, their three wrappers and their `generate_handler!` entries,
    // and it adds NO test file at all: the wrappers' tests ARE the two pinned API
    // lists above plus `scripts/check-commands.sh`, so the census stays 96 and the
    // `vi.importActual` half stays 95. Both API lists DO move — the three wrappers are
    // RUNTIME values and enter both, while the one wire type, `ChatSessionRecord`, is
    // TYPE-ONLY and enters `TAURI_PUBLIC_API` alone.
    // 96 -> 98 for the Chat surface (the store and the workspace), TWO new mockers:
    // `src/store/chat.test.ts` and `src/components/chat/ChatWorkspace.test.tsx`. Each
    // needs the seam for its own reason and neither can borrow the other's mock
    // across a module boundary. The store's whole subject is WHICH wrapper is called
    // with WHAT (`chat_start_session` takes no argument at all, and the optimistic
    // `sendPrompt` must be observable while the command is STILL in flight), which is
    // an assertion about a call and needs a spy rather than a real `invoke`. The
    // workspace mounts the real surface over the real stores, so an un-mocked
    // `chat_list_sessions` rejects in jsdom and writes its sentence into the store's
    // `error` cell that the render then paints — the noisy-green shape the seam exists
    // to refuse. BOTH spread `vi.importActual`, so the spread half moves 95 -> 97 and
    // the one wholesale replacement is STILL `hooks/useWindowMaximized.test.ts`.
    // The feature's THIRD new test file, `src/components/chat/ChatSidebar.test.tsx`,
    // is NOT a mocker: the rail reads its list from `useChat` and dispatches two store
    // actions, so every case is a store/prop assertion and the actions are replaced
    // with `vi.fn()`s on the store instead — the shape `MailSessionSidecar.test.tsx`
    // uses for the same kind of component, and the same reading
    // `workflowEdgeWrite.test.ts` and `TaskCardReady.test.tsx` carry above. The
    // barrel's OWN surface is UNCHANGED by this commit: the surface adds no IPC
    // wrapper and no wire type, it consumes the three `chat_*` wrappers Task 3 landed,
    // so both pinned API lists below are untouched.
    // 98 -> 99 (2026-12-05, "feat: mount the Chat mode in App") for
    // `src/App.chat.test.tsx`, ONE new mocker: the file that pins `App`'s three
    // `mode === "chat"` arms. It needs the seam for the reason every `App*.test.tsx`
    // mocker does — its factory spreads `vi.importActual`, so a boot fetch or `listen*`
    // left un-mocked reaches the real `invoke`, and the boot `Promise.all` rejection is
    // swallowed by `App`'s own `.catch`, which reddens EVERY case in the file looking
    // unrelated (the trap that file's header records, and the reason its factory is
    // `App.mail.test.tsx`'s wholesale rather than a narrowed list). Its three `chat_*`
    // wrappers are the only additions to that list: `ChatWorkspace`'s mount effect calls
    // `chat_list_sessions`, and an un-mocked one rejects and paints its sentence over
    // the surface under test. It SPREADS `vi.importActual`. NO mocker is REMOVED.
    //
    // ---- merge with `main` (PRs #249 and #250), resolved at the merge ----
    // The clause block above this line and the one below it were written
    // INDEPENDENTLY off the same 96/95 base. `main`'s reasons "96 + 1 + 1 = 98",
    // which counted ONE mocker from this branch; this branch actually added THREE,
    // so that arithmetic is wrong here even though its reasoning was sound when
    // written. Taking either side's number would pin a false count — the exact
    // failure this pin exists to catch — so BOTH clause blocks are kept verbatim
    // (each is the record of a different file's reason to exist) and only the two
    // numbers below move. `main` added TWO mockers (`App.boardWrite.test.tsx`,
    // `hooks/useAttentionAlertSound.ts`'s test file); THIS branch added THREE
    // (`store/chat.test.ts`, `components/chat/ChatWorkspace.test.tsx`,
    // `App.chat.test.tsx`). All FIVE survive the merge, so the 96 base moves by
    // five — and all five SPREAD `vi.importActual`, so the spread half moves by
    // five too. The one wholesale replacement is STILL
    // `hooks/useWindowMaximized.test.ts`, and NO mocker is REMOVED.
    //
    // THE TWO NUMBERS ARE A MEASUREMENT, NOT ARITHMETIC: the walk was RUN after the
    // merge and these are what it reported. That is this pin's own rule — a census
    // computed from a clause rather than from the sweep is a green build asserting a
    // count nobody counted.
    // 100 → 101 for the optimistic-mutation store's own suite (deleted with the
    // email surface; the clause is kept because the merge note below reconciles
    // this run of counts and dropping a step would make the arithmetic lie).
    // And 102 → 103 for the Greptile #255 rewind fix: ONE new test file,
    // `src/components/ChatStream.rewind.test.tsx`, which mocks the barrel the
    // documented way because the Resend / Edit paths reach `rewindSession` and
    // `sendPrompt` through it, and the race and turn-settle assertions need to park
    // those calls on a deferred. It spreads `vi.importActual` too, so the spread half
    // moves with it.
    // And 104 → 105 (spread 102 → 103) for PR #256: `src/store/scratchpad.test.ts`,
    // which mocks the barrel with `vi.importActual` to test overlapping per-Space
    // starts and image-bearing sends directly through `useScratchpad`.
    // And 105 → 107 (spread 103 → 105) for "a failed boot renders a labelled error
    // and a retry": TWO new test files, both spreading `vi.importActual`, both
    // mocking the barrel because the SUBJECT IS THE BOOT FETCH ITSELF — the trio
    // moved out of `App`'s mount effect into `store/appBoot.retryBoot`, and a
    // `vi.mock` of a subpath would not reach it (ADR 0074, and the reason the store
    // imports `../lib/tauri` rather than `lib/tauri/commands/sessions`).
    // `src/store/appBoot.test.ts` needs the three wrappers to drive `retryBoot`
    // and to pin that a rejection leaves the four store writes un-run;
    // `src/components/BootErrorBanner.test.tsx` needs them to drive the Retry
    // button through the real action. NO mocker is REMOVED, and neither file adds a
    // name to the barrel's pinned API list — it consumes three wrappers that have
    // existed since the split.
    //
    // And 107 -> 93 (spread 105 -> 91) for the EMAIL STRIP, which is the removal
    // this pin exists to record: FOURTEEN test files deleted, ALL FOURTEEN of them
    // mockers and ALL FOURTEEN of them spreading `vi.importActual`, so both halves
    // move by the SAME fourteen and the delta is one shape — every mail surface
    // mocked the barrel because its whole subject was which `mail_*` wrapper reached
    // the wire. `App.mail.test.tsx`,
    // `components/mail/{MailComposer,MailReadingPane,MailThreadList,MailWorkspace,UndoSendToast}.test.tsx`
    // and `store/{mail,mailAccountSwitch,mailAi,mailComposerIdentity,mailDraftRepair,mailLinks,mailListPaging,mailOptimistic}.test.ts`.
    // THE FOURTEEN IS THE REASON; 93/91 IS THE MEASUREMENT — the walk above was run
    // after the deletion and these are what it reported, which is this pin's own
    // rule: a census computed from a deleted-file list instead of from the sweep is a
    // green build asserting a count nobody counted. NO mocker is ADDED. The barrel's
    // OWN surface loses the mail half of it, so BOTH pinned API lists DO move here —
    // 36 wire types and 42 wrappers leave `TAURI_PUBLIC_API`, and the 42 wrappers
    // leave `TAURI_RUNTIME_API` too (a type is not a runtime value, so none of the
    // 36 does).
    //
    // And 93 -> 95 (spread 91 -> 93) for ADR 0148, the Chat memory panel: TWO new test
    // files, both mocking the barrel the documented way and BOTH spreading
    // `vi.importActual`, so the two halves move together by the same two and the
    // shape is unchanged —
    //   - `src/components/settings/ChatMemoriesCard.test.tsx`, whose subject is a
    //     component reading three store slices and calling four wrappers, so the
    //     store stays REAL and the WRAPPERS are the spies (a real `invoke` rejects in
    //     jsdom for a reason unrelated to anything under test);
    //   - `src/store/chatMemories.test.ts`, which mocks the barrel for the same reason
    //     every other store test does.
    // Both are mockers of the barrel BY PATH, which is the seam this whole file exists
    // to protect, so the count moves and the guard keeps its meaning.
    //
    // And 95 -> 96 (spread 93 -> 94) for the TOTAL-SYNC SETTINGS PANEL (Task 4), which is
    // the addition this pin exists to record: ONE new test file,
    // `src/components/settings/SyncSection.test.tsx`, mocking the barrel the documented
    // way and spreading `vi.importActual`. Its subject is a component that calls TWO
    // wrappers — `leverPair` and `leverEnrol` — and the whole of what it asserts is
    // WHICH ARGUMENTS REACHED THEM and what happened to the password afterwards, which
    // needs a spy rather than a real `invoke`: an un-mocked wrapper rejects in jsdom and
    // every case in the file would land on the refusal instead of on the behaviour.
    // It is a NEW FILE rather than cases in `SettingsPage.test.tsx` because that file is
    // BASELINED at its exact code-line count with ZERO headroom
    // (`scripts/file-size-baseline-test.txt`), and the size ratchet refuses a baselined
    // file growing by one line — the route `tasks.workflows.test.ts` and
    // `App.workflows.test.tsx` took above, for the same reason.
    // ⚠ THE CENSUS IS THE MEASUREMENT AND NOT THE ARITHMETIC: the walk above was run
    // after this file landed and 96/94 is what it reported.
    //
    // ⚠ AND THE BARREL'S OWN SURFACE MOVES IN THIS COMMIT TOO — `leverEnrol` enters
    // `TAURI_RUNTIME_API` AND `TAURI_PUBLIC_API`, and `LeverEnrolOutcome` /
    // `LeverEnrolErrorKind` enter `TAURI_PUBLIC_API` alone — which is a SEPARATE fact
    // from this census and is pinned by the two API lists above rather than here. Two
    // entries above say "the barrel's OWN surface is UNCHANGED"; those were true of the
    // commits that wrote them and are not true of this one, so the two facts are kept
    // apart deliberately rather than folded into one sentence that goes stale.
    //
    // And 96 -> 96 (spread 94 -> 94) for the TOTAL-SYNC TRIGGER (Task 5), which adds NO
    // test file at all: the trigger's own claims are the two Rust suites
    // (`lever::sync::sync_trigger_tests`, `commands::lever::tests::sync`) plus the panel's
    // existing `SyncSection.test.tsx`, which gains cases rather than a file. ⚠ **AND THE
    // CENSUS IS THE MEASUREMENT, not the arithmetic**: the walk above was RUN after this
    // commit and 96/94 is what it reported, so the number is unchanged and that is a
    // finding rather than an oversight — a commit that lands a command and a wrapper does
    // not have to add a mocker, and pinning a rise here would be pinning a guess.
    //
    // ⚠ AND THE BARREL'S SURFACE MOVES AGAIN IN THIS COMMIT — `leverSyncNow` enters
    // `TAURI_RUNTIME_API` AND `TAURI_PUBLIC_API`, and `LeverSyncOutcome` /
    // `LeverSyncErrorKind` enter `TAURI_PUBLIC_API` alone — the same separate fact as two
    // entries above, pinned by the two API lists rather than here.
    // And 96 -> 98 for the Ralph loop's reservation work: TWO new test files, both
    // mocking the barrel the documented way and BOTH spreading `vi.importActual`, so
    // both halves move by the same two and the shape is unchanged —
    //   - `src/store/workflowGraph.test.ts`, whose subject is a store calling
    //     `getWorkflowGraph` (the read under test) and a real `invoke` rejects in jsdom
    //     for a reason unrelated to it;
    //   - `src/components/workflows/workflowQuickAddActions.test.ts`, which exercises
    //     the quick-add write path over the same wrappers.
    // ⚠ THE CENSUS IS THE MEASUREMENT, not the arithmetic: the walk was run after the
    // rebase onto the total-sync commit and 98/96 is what it reported.
    // And 98 -> 99 for `src/store/transcriptPins.test.ts` (mocking the barrel with
    // `vi.importActual` to verify live tenant sessions survive `releaseUnseenTranscripts`).
    // And 99 -> 100 for `src/components/settings/SpaceSyncLinksCard.test.tsx`, which
    // mocks the two space-link wrappers by path but deliberately uses a wholesale
    // replacement rather than spreading `vi.importActual`; the total therefore rises
    // while the spreading count stays at 97.
    // The remote-switcher tests add three barrel mockers; SpaceSyncLinksCard
    // adds one wholesale-replacement mock without spreading importActual.
    // The two remote dialog suites add two barrel mockers, both spreading importActual.
    // And 107 -> 108 for `src/components/RemoteTargetPicker.test.tsx`, which
    // mounts the picker and mocks the barrel with `vi.importActual` to verify
    // the mount-time discovery refresh replaces an expired cached target.
    // And 108 -> 109 for B5's new execution-directory dialog test, which
    // mocks the barrel with `vi.importActual` to drive the change wrapper.
    // And 109 -> 110 for the execution-directory lifecycle test, which also
    // drives a real store deletion through the mocked command boundary.
    // And 110 -> 111 for the Replace confirmation dialog suite, which mocks the
    // barrel with `vi.importActual` and drives `leverReplaceCorpus` as a spy.
    // And 111 -> 112 for `src/store/remoteTargetIsolation.test.ts`, which mocks the barrel with `vi.importActual`.
    // And 112 -> 114 for the two new worktree dialog suites, which mock the
    // barrel to pin creation/relocation and Remote refusal.
    // And 114 -> 115 for `ChatStream.fileAttachments.test.tsx`, which mocks the
    // barrel to test smart all-file attachments end-to-end.
    // And 115 -> 119 (spread 111 -> 112) for the four new regression suites:
    // the sidebar Remote suite plus the Chat delete, Scratchpad attachment-race,
    // and Task Assistant attachment-race suites. Each mocks the barrel to drive
    // its target-backed navigation, deletion, or post-await send assertions.
    // The spread count stays at 112 because these three use the factory's
    // `importOriginal` callback parameter rather than the literal `vi.importActual`
    // expression scanned by this assertion.
    // And 119 -> 121 (spread 112 -> 114) for `ProviderBudgetChip.test.tsx` and
    // `useAttentionAlert.backgroundSound.test.tsx`, both spreading `vi.importActual`.
    // And 121 -> 123 for `SessionContextMenu.test.tsx` and `GlobalContextMenu.test.tsx`.
    // And 123 -> 125 (spread 114 -> 116) for `SourcesSection.test.tsx` and
    // `SettingsSearch.test.tsx` (Settings overhaul: Git remotes extracted out of
    // Skills/Agents into Settings → Sources, plus global search integration tests,
    // both tested over the barrel with `vi.importActual`).
    // And 125 -> 126 for `useReceivedSessionRecovery.test.ts`, which mocks the
    // barrel to drive the received-session recovery event.
    // ExternalHarnessesPanel exercises managed Codex setup through the barrel.
    // And 129 -> 125 for the removal of the Enter-worktree / execution-directory
    // renderer flow: FOUR test files deleted, all of them mockers, all spreading
    // `vi.importActual`:
    //  - `src/components/EnterWorktreeDialog.test.tsx` (the Enter-worktree dialog's
    //    own suite),
    //  - `src/components/ChangeExecutionDirectoryDialog.test.tsx` (the generic
    //    execution-directory dialog's own suite),
    //  - `src/store/executionDirectoryCleanup.test.ts` (the accepted-directory
    //    retirement store's own suite),
    //  - `src/App.worktree.test.tsx` (the App-level hide pin for the temporary
    //    `WorktreeSidePaneAction` hidden state).
    // `WorktreeSidePaneAction.test.tsx` was NOT a mocker (it renders the button
    // from props and touches no IPC), so its deletion costs nothing.
    // The spread half moves 119 -> 115 and the one wholesale replacement is
    // STILL `hooks/useWindowMaximized.test.ts`.
    expect(mockers).toHaveLength(125);
    expect(
      mockers.filter((f) =>
        /vi\.importActual/.test(sweep.listed(f) ?? ""),
      ).length,
    ).toBe(115);
  });
});

describe("nothing bypasses the lib/tauri barrel (D1's mock seam)", () => {
  it("no file outside src/lib/tauri/ imports a domain module directly", () => {
    // THE guard. See the header for why a violation is green-but-broken.
    expect(directDomainImports()).toEqual([]);
  });

  it("the barrel re-exports the exact pinned public API", () => {
    const through = reexportedNames(BARREL);
    const declared = exportedNames(BARREL);
    // Before the split the names are DECLARED in the barrel; after, they are
    // re-exported. Either way the barrel's surface is the pinned set.
    const surface = [...new Set([...through, ...declared])].sort();
    expect(surface).toEqual([...TAURI_PUBLIC_API].sort());
  });

  it("the runtime export set of the barrel is exactly the pinned runtime list", async () => {
    // The strongest form: what the module ACTUALLY exposes at runtime, which is
    // what `vi.importActual` spreads into the barrel-mocking test factories (the
    // count is pinned by the assertion below rather than stated here — every
    // prose copy of it has gone stale at least once). A forgotten
    // `export { fn }` here is a `undefined is not a function` in the app and a
    // silently-unmocked IPC call in a test — this catches it at the seam.
    const mod = await import("./tauri");
    expect(Object.keys(mod).sort()).toEqual([...TAURI_RUNTIME_API].sort());
  });

  it("domain modules never export the same name twice (a duplicate would silently shadow)", () => {
    const seen = new Map<string, string>();
    const clashes: string[] = [];
    for (const mod of domainModules()) {
      // `domainModules()` is a LISTING, so these reads are `listed` reads.
      for (const name of [
        ...exportedNames(mod, (f) => sweep.listed(f)),
        ...reexportedNames(mod, (f) => sweep.listed(f)),
      ]) {
        if (seen.has(name)) clashes.push(`${name}: ${seen.get(name)} / ${mod}`);
        else seen.set(name, mod);
      }
    }
    expect(clashes).toEqual([]);
  });

  it("the barrel holds NO implementation — it is a pure re-export surface", () => {
    // This assertion was RED before the split (this file WAS the implementation)
    // and went green with the last module's move. It stays because a function the
    // split failed to place would otherwise drift back here silently, and because
    // a barrel holding logic is a barrel that can no longer be read as a list of
    // the domains it forwards.
    const src = stripJsComments(sweep.named(BARREL));
    expect(src).not.toMatch(/\binvoke\s*[<(]/);
    expect(src).not.toMatch(/\blisten\s*[<(]/);
    // A DECLARED function / interface / const. `export { … } from` and
    // `export type { … } from` are re-exports — the only thing that belongs here.
    expect(src).not.toMatch(/^export (async function|function|interface|const)\b/m);
    expect(src).not.toMatch(/^export type\s+[A-Za-z_]/m);
    // `export *` is banned outright: it would make the pinned-surface assertion
    // above blind, and the pinned list would stop being the contract.
    expect(src).not.toMatch(/^export \*/m);
  });

  it("no name is declared in the barrel AND re-exported from a domain module", () => {
    // The duplication guard, and it is migration-aware on purpose: while the
    // split is in progress the barrel legitimately still DECLARES the modules
    // that have not moved yet. What must never happen is a name living in BOTH
    // places — the barrel's own copy would be what `vi.importActual` spreads, so
    // the domain module (and any state or fix in it) would be dead code.
    const declared = new Set(exportedNames(BARREL));
    const dupes: string[] = [];
    for (const mod of domainModules()) {
      // `domainModules()` is a LISTING, so these reads are `listed` reads.
      for (const name of [
        ...exportedNames(mod, (f) => sweep.listed(f)),
        ...reexportedNames(mod, (f) => sweep.listed(f)),
      ]) {
        if (declared.has(name)) dupes.push(`${name} (also declared in ${BARREL})`);
      }
    }
    expect(dupes).toEqual([]);
  });
});

describe("the sweep survives a file that vanishes between listing and reading", () => {
  // THE SKIP BRANCH, PROVEN REACHABLE — not a race attempt. The full suite is the
  // only thing that reproduces the original ENOENT (the palette guard deletes
  // `src/lib/palettes/guardprobe.ts` from another worker), and a test that "hopes
  // for" a scheduling accident is not a test. So this drives the REAL predicate
  // over a listing this file controls: a path that is present when listed and
  // gone when read. `.tmp/` is gitignored and outside `src/`, so the probe cannot
  // become a fake source file in the tree the other sweeps grade.
  const probe = ".tmp/tauriBarrelSweep";
  const fs = NODE_FS_MODULE;

  /** THE PROBE'S IMPORT, BUILT BY CONCATENATION — and the one thing in this
   *  describe block that is not decoration. This file's own rule is that TESTS
   *  are in scope, so the moment a probe spells `from "@/lib/tauri/…"` as a
   *  literal, THIS FILE becomes an offender to its own guard and the header's
   *  documented trap (it once reported 35 mockers where the tree held 33, for
   *  exactly this reason) springs on the new test. Same remedy
   *  `themeTokens.test.ts` uses for the dead row-kind family it gates: split the
   *  word so the scanner cannot read prose as a consumer. `stripJsComments` drops
   *  the comment lines below, but NOT the string literals inside the planted
   *  source, so the split is what keeps the probe invisible here. */
  const PROBE_SPEC = "@/lib/" + "tauri/" + "events";
  const PROBE_TARGET = "src/lib/" + "tauri/" + "events.ts";
  const bypassSource = (): string =>
    `import { listSessions } from "${PROBE_SPEC}";\n`;

  it("skips a listed file that disappears mid-sweep, and says it did", () => {
    fs.mkdirSync(probe, { recursive: true });
    // A real bypass, planted so the predicate has something to convict, and a
    // second path that is deleted before the sweep reaches it. If the skip branch
    // were a plain `catch { continue }` this test could not tell the two apart —
    // so the offender is asserted to SURVIVE the skip.
    const real = `${probe}/bypass.ts`;
    const doomed = `${probe}/doomed.ts`;
    fs.writeFileSync(real, bypassSource());
    fs.writeFileSync(doomed, bypassSource());
    sweep.resetSkipped();
    try {
      // Pass 1 proves the listing sees both, and the predicate convicts both —
      // which is what makes pass 2 a measurement of the SKIP and not of a
      // predicate that never found anything.
      expect(directDomainImports([real, doomed])).toEqual([
        `${real}:1 → ${PROBE_TARGET}`,
        `${doomed}:1 → ${PROBE_TARGET}`,
      ]);
      expect(sweep.skipped(), "nothing has vanished yet").toEqual([]);

      // Pass 2: the file is deleted, then the SAME listing is swept again — the
      // exact sequence the guard produces from another worker.
      fs.rmSync(`${probe}/doomed.ts`, { force: true });
      const offenders = directDomainImports([real, doomed]);
      expect(offenders, "the vanished file is gone, the real one is still convicted").toEqual([
        `${real}:1 → ${PROBE_TARGET}`,
      ]);
      // And the skip is RECORDED, so the branch can never be silently
      // always-empty: this is the assertion that separates a correct skip from a
      // swallowed error.
      expect(sweep.skipped()).toEqual([{ file: doomed, code: "ENOENT" }]);
      expect(sweep.skipped()[0]!.code).toBe("ENOENT");
    } finally {
      fs.rmSync(probe, { force: true, recursive: true });
      sweep.resetSkipped();
    }
  });

  it("does NOT skip a listed file that is present (the leaked-artifact case)", () => {
    // The failure mode the guard exists for: a `guardprobe.ts` LEFT behind is
    // present, so it must be opened and graded. Tolerance for a vanishing file
    // must not become tolerance for a stray one.
    fs.mkdirSync(probe, { recursive: true });
    const leaked = `${probe}/leaked.ts`;
    fs.writeFileSync(leaked, bypassSource());
    sweep.resetSkipped();
    try {
      expect(directDomainImports([leaked])).toEqual([
        `${leaked}:1 → ${PROBE_TARGET}`,
      ]);
      expect(sweep.skipped(), "a present file is never skipped").toEqual([]);
    } finally {
      fs.rmSync(leaked, { force: true });
      fs.rmSync(probe, { force: true, recursive: true });
    }
  });

  it("still throws on a named path that is missing (tolerance does not leak to literals)", () => {
    // `src/lib/tauri.ts` and `src/lib/ipcError.ts` are named by literals. If the
    // sweep grew tolerant of THOSE, the pinned-API and ipcError-contract guards
    // below would go green while reading nothing.
    expect(() => sweep.named("src/lib/not-a-real-barrel.ts")).toThrow(/ENOENT|no such file/);
    expect(sweep.named(BARREL), "the real barrel still reads").toContain("export");
  });
});

describe("lib/ipcError.ts stays free of lib/tauri (its documented contract)", () => {
  it("ipcError imports nothing", () => {
    // `ipcError.ts:21` states the rule in prose: it is used by Settings
    // components that never touch `lib/tauri`, and a formatting helper must not
    // drag `@tauri-apps/api` in. The split must not become the reason it does.
    const src = stripJsComments(sweep.named("src/lib/ipcError.ts"));
    expect(src).not.toMatch(/\bfrom\s+["']/);
    expect(src).not.toMatch(/\bimport\s*\(/);
  });
});
