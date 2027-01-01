/**
 * Typed wrappers over the Tauri IPC surface (commands + events) implemented
 * in Rust (Tasks 2–3).
 *
 * Case conventions on the wire:
 * - command arguments: camelCase here (Tauri maps them to snake_case Rust
 *   parameters),
 * - `SessionInfo` (the `start_session` return value): camelCase
 *   (`sessionId`, `cwd`),
 * - event payloads: camelCase (`sessionId`, `requestId`),
 * - ACP update discriminators: snake_case (`agent_message_chunk`, …).
 *
 * ---------------------------------------------------------------------------
 * THIS FILE IS A RE-EXPORT BARREL. IT IS LOAD-BEARING — DO NOT "SIMPLIFY" IT.
 * ---------------------------------------------------------------------------
 *
 * The implementation is split by domain under `./tauri/` (the wire shapes, the
 * `invoke` commands, the `listen` events). This module re-exports all of it, and
 * it is the ONLY path anything outside `src/lib/tauri/` may import:
 *
 *     import { startSession } from "@/lib/tauri";                    // correct
 *     import { startSession } from "@/lib/tauri/commands/sessions";  // WRONG
 *
 * The reason is a TEST SEAM, not taste. Many test files `vi.mock` `@/lib/tauri`
 * BY MODULE PATH (the exact count is pinned in `src/lib/tauriBarrel.test.ts` and
 * deliberately stated nowhere else — every prose copy of it has gone stale at
 * least once), and `vi.mock` intercepts only the calls that travel THROUGH the
 * path it was given. So a single direct import of a domain module makes the tests
 * that mocked that function stop intercepting it.
 *
 * HOW BADLY THAT SHOWS UP, measured rather than assumed, because the claim this
 * comment used to make ("invisible in a green suite") was too strong: importing
 * `saveSettings` from `tauri/commands/settings.ts` reddened **37 tests**, and
 * bypassing `shellSandboxAvailable` — a function no test asserts on directly —
 * still reddened one, through a render dependency. So when the bypassed function
 * is mocked, the suite usually does catch it. The case the suite CANNOT see is a
 * hand-rolled `invoke("…")` in a component, which touches no mock at all: that
 * passed the whole suite and `tsc`. Both are gated mechanically anyway, because
 * "usually caught" is not a property to build on —
 * `src/lib/tauriBarrel.test.ts` scans the import graph (test files included,
 * because a test that imports a domain module bypasses its own mock) and reddens
 * on the first direct import, and `src/lib/tauriBoundary.test.ts` reddens on any
 * Tauri wire import outside the IPC modules. The first file also pins this
 * module's export set to the names measured before the split, so a forgotten
 * re-export cannot hide either.
 *
 * It is a PURE surface — no logic lives here. A function the split failed to
 * place belongs in a domain module, not back in this file.
 */

export type { FontSettings } from "./tauri/settingsTypes";

export type {
  SessionConfigSelectOption,
  SessionConfigSelectGroup,
  SessionConfigOption,
  SessionInfo,
  SpaceRow,
  SpaceCheck,
  // (Task 4) The composer's `#` Task Mention catalog row — a CLIENT-side shape
  // (no Rust struct mirrors it; `get_board` answers `StageWithTasks`), so it is
  // TYPE-ONLY like every entry in this list and does not enter
  // `TAURI_RUNTIME_API`. It sits beside `SpaceCheck`/`TaskBadge` on the
  // "a TS-only type lives in `types.ts`" precedent.
  TaskMentionEntry,
  CloseReasonStr,
  // (task07a / finding 4) The compaction trigger vocabulary. TYPE-ONLY — it
  // vanishes at runtime, so `TAURI_RUNTIME_API` does NOT gain it (the
  // `AccessRule`/`AccessDirection` precedent). The `compaction_update` frame's
  // `reason` field and the store's `compacting` value are both this union.
  CompactionReason,
  StopReason,
  PermissionOutcome,
  PermissionOption,
  PermissionRequest,
  AcpToolCallStatus,
  ContentBlock,
  ToolCallContent,
  AcpSessionUpdate,
  SessionUpdatePayload,
  SessionClosedPayload,
  StalledPayload,
  PermissionRequestPayload,
  AskQuestionDto,
  AskResponsePayload,
  InteractiveRequestPayload,
  InteractiveEventPayload,
  InteractiveResponseDto,
  AgentNameResolution,
  SubagentMetrics,
  SubagentSessionStartedPayload,
  SubagentClosedPayload,
  SubagentFailureReason,
  MessageRow,
  WireApi,
  ProviderConfig,
  KnownProvider,
  McpServerEntry,
  AccessPolicy,
  AccessDirection,
  AccessRule,
  FilePolicy,
  ChatFilePolicy,
  ChatSettings,
  ExternalHarnessConfig,
  ExternalHarnessUsageDto,
  ExternalUsageBucketDto,
  ExternalUsageGroupDto,
  LinuxSettings,
  WebSettings,
  AppSettings,
  ModelDto,
  AgentDefinitionDto,
  AgentOverride,
  AgentOverrides,
  OverrideSource,
  AgentOverrideFields,
  AgentOverrideSources,
  AgentDefinitionReportDto,
  // (issue #101) The declared-`permission:` wire types. TYPE-ONLY — they vanish
  // at runtime, so `TAURI_RUNTIME_API` does NOT gain them (the
  // `AccessRule`/`AccessDirection` precedent).
  AgentFrontmatterNote,
  AgentPermissionAction,
  AgentPermissionBlock,
  AgentPermissionRule,
  AgentPermissionRules,
  AgentToolKey,
  AgentUnsupportedReason,
  ShadowedSkill,
  ShadowedAgent,
  SkillInfo,
  SkillRemoteDto,
  ListingDto,
  CompletionEntryDto,
  CompletionDirDto,
  HistoryPage,
  SessionRecency,
  SessionTitledPayload,
  SessionExecutionDirectoryResult,
  SessionExecutionDirectoryPayload,
  SessionContextDirectoryPayload,
  SessionSavedPayload,
  InteractiveRequestClosePayload,
  WindowFrameState,
  // (attention-alert click route, T2) The `attention-alert-clicked` payload.
  // TYPE-ONLY — it vanishes at runtime, so `TAURI_RUNTIME_API` does NOT gain it
  // (the `AccessRule`/`AccessDirection` precedent); its wrapper
  // `listenAttentionAlertClicked` below DOES.
  AttentionAlertClickedPayload,
  // (attention-alert cue, ADR 0133) The `attention-alert-sound` payload.
  // TYPE-ONLY — it vanishes at runtime, so `TAURI_RUNTIME_API` does NOT gain it
  // (the same precedent as the line above); its wrapper
  // `listenAttentionAlertSound` below DOES.
  AttentionAlertSoundPayload,
  // (issue #126 / #127 / #132) The provider-auth wire types. TYPE-ONLY — they
  // vanish at runtime, so `TAURI_RUNTIME_API` does NOT gain them (the
  // `AccessRule`/`AccessDirection` precedent); they enter `TAURI_PUBLIC_API`
  // only. `ProviderLoginStep`/`TeamDto` are the landed Rust `Serialize` DTOs,
  // `ProviderBudgetRowDto`/`ProviderBudgetDto` the landed budget ledger rows,
  // and `ProviderAuthMode`/`ProviderOidcConfig` the settings-document types the
  // provider row's editors name.
  ProviderAuthMode,
  ProviderOidcConfig,
  ProviderLoginStep,
  TeamDto,
  ProviderBudgetRowDto,
  ProviderBudgetDto,
  // (ADR 0121, Task 5) The desktop-owned Search-provider key's STATE — the shape
  // `getSearchProviderKeys` answers. TYPE-ONLY — it vanishes at runtime, so
  // `TAURI_RUNTIME_API` does NOT gain it (the `AccessRule`/`AccessDirection`
  // precedent) while its two wrappers enter BOTH lists. Named for the Rust
  // `Serialize` DTO it mirrors, on the `SpaceRow` rule the board block below states.
  // It is NOT an `AppSettings` field: the value is queried from SQLite, not carried in
  // the settings document, so no settings fixture gains a copy of it.
  SearchProviderKeyDto,
  // The Task board wire shapes (spec §2, ADR 0090). TYPE-ONLY — they vanish at
  // runtime, so `TAURI_RUNTIME_API` does NOT gain them (the
  // `AccessRule`/`AccessDirection` precedent); the board's command wrappers do
  // enter it, each in the commit that added its wrapper. Named to match the Rust
  // `Serialize` types one-for-one rather than with a `Dto` suffix, because
  // `SpaceRow` and `MessageRow` — the two storage-row types already on this list —
  // carry no suffix either, and the board's consumers (the task store, the board
  // components) were planned against `TaskRow`/`StageDto`/`StageWithTasks`.
  StageDto,
  StageWithTasks,
  TaskCardView,
  TaskRow,
  TaskSessionRow,
  // (spec D3/D12) The **Task badge** pair. TYPE-ONLY — they vanish at runtime, so
  // `TAURI_RUNTIME_API` does NOT gain them (the `AccessRule`/`AccessDirection`
  // precedent, and the `SessionRecency` precedent for a boot-map row type); the
  // `taskNumbers` wrapper below enters BOTH lists. `TaskNumberRow` is the wire
  // shape; `TaskBadge` is the frontend view type the store map holds — it lives
  // HERE because it leaves through this barrel, so the pin and the import site
  // agree about where the name lives.
  TaskNumberRow,
  TaskBadge,
  TaskAssistantSessionRecord,
  // (ADR 0135) The Chat tenant's marker row. TYPE-ONLY — it vanishes at runtime, so
  // `TAURI_RUNTIME_API` does NOT gain it (the `AccessRule`/`AccessDirection`
  // precedent, and the `TaskAssistantSessionRecord` line immediately above it, whose
  // shape this one copies MINUS `spacePath` for the reason the type's own doc gives).
  // Its three wrappers enter BOTH lists below.
  ChatSessionRecord,
  // (ADR 0148) The Chat tenant's MEMORY row — the shape the Settings panel lists,
  // edits and deletes. TYPE-ONLY: it vanishes at runtime, so `TAURI_RUNTIME_API`
  // does NOT gain it (the `AccessRule`/`AccessDirection` precedent, and
  // `ChatSessionRecord` immediately above, whose subject neighbour this one is — the
  // lifecycle row and the table row). Its FOUR wrappers enter BOTH lists below, in
  // `./tauri/commands/chatMemories.ts`.
  //
  // It carries no `Dto` suffix and no workspace key, for the reasons the type's own
  // doc gives: it is the landed Rust `Serialize` struct one-for-one, and the scope is
  // resolved in `commands/chat_memories.rs` rather than sent by the webview.
  ChatMemoryRow,
  MoveTaskOutcome,
  // (issue #180 D1, spec §1, ADR 0100) The two Task-artifact wire shapes.
  // TYPE-ONLY — they vanish at runtime, so `TAURI_RUNTIME_API` does NOT gain them
  // (the `AccessRule`/`AccessDirection` precedent), while the two command wrappers
  // below DO enter both lists. `Artifact` is the only shape that carries artifact
  // CONTENT; `ArtifactMeta` is what a write answers with, deliberately without it.
  Artifact,
  ArtifactMeta,
  // (the workflow graph) The per-Space auto-chain guard row — the shape
  // `getAutoGuards` answers and `setAutoGuards` writes. TYPE-ONLY: it vanishes at
  // runtime, so `TAURI_RUNTIME_API` does NOT gain it (the
  // `AccessRule`/`AccessDirection` precedent, and `Artifact`/`ArtifactMeta`
  // immediately above) while its two wrappers enter both lists. Named for the Rust
  // `Serialize` type it mirrors rather than as `AutoGuardsDto`, on the `SpaceRow` /
  // `StageDto`-adjacent rule the block above states.
  AutoGuards,
  // The auto-advance chain's record — the shape nested inside the `AdvanceVerdict`
  // that `workflowRunStep` returns.
  // TYPE-ONLY: it vanishes at runtime, so
  // `TAURI_RUNTIME_API` does NOT gain it (the `AccessRule`/`AccessDirection`
  // precedent, and `AutoGuards` immediately above) while its two wrappers enter
  // both lists. Named for the Rust `Serialize` type it mirrors rather than as
  // `WorkflowRunRowDto`, on the `SpaceRow` rule the block above states.
  WorkflowRunRow,
  // (T6a) The chain's GUARD VERDICT — what `workflowRunStep` answers with now, and
  // the reason-vocabulary it carries. TYPE-ONLY like the two above (they vanish at
  // runtime, so `TAURI_RUNTIME_API` does NOT gain them), and named for the Rust
  // types they mirror rather than as `…Dto`s, on the same rule.
  //
  // WHY THE VERDICT CROSSES THE WIRE AT ALL: its two bounds fall back to shipped
  // defaults that live in Rust and are deliberately NOT mirrored in `types.ts` (the
  // `AutoGuards` block above gives the reason — a policy number copied across the
  // wire is one that drifts), so TypeScript cannot decide "is this chain over
  // budget" for itself. The decision is made in `storage/db/workflow_runs.rs` beside
  // the constants it reads (declared in `auto_guards.rs`, imported by the file that
  // judges against them), and the settle-handler obeys it. `maxSteps` / `ceilingUsd`
  // ride along because the handler must be able to NAME the bound it hit, and it
  // cannot derive either one.
  AdvanceAdvice,
  AdvanceVerdict,
  ChainStop,
  // (card #115, plan D6) What `leverNotify` answers with — lever's two success
  // statuses as two booleans plus the word saying why. TYPE-ONLY: it vanishes at
  // runtime, so `TAURI_RUNTIME_API` does NOT gain it (the
  // `AccessRule`/`AccessDirection` precedent, and `AutoGuards` immediately
  // above) while its wrapper `leverNotify` enters BOTH lists. Named for the Rust
  // `Serialize` type it mirrors rather than as `LeverNotifyOutcomeDto`, on the
  // `SpaceRow` rule the board block states.
  LeverNotifyOutcome,
} from "./tauri/types";

export {
  startSession,
  sendPrompt,
  compactSession,
  closeSession,
  resumeSession,
  rewindSession,
  cancelSession,
  setSessionConfigOption,
  listSessions,
  loadHistory,
  deleteSession,
  setSessionArchived,
  sessionRecency,
  reorderSessions,
} from "./tauri/commands/sessions";

export {
  readClipboardImage,
  readFileBytes,
  inspectAttachedFile,
} from "./tauri/commands/files";
export type {
  AttachedFileInfo,
  AttachedFileKind,
} from "./tauri/commands/files";

export {
  getSettings,
  saveSettings,
  listModels,
  listTools,
  listKnownProviders,
  shellSandboxAvailable,
  testMcpServer,
  authMcpServer,
  testSearchProvider,
  // (issue #126 / #127 / #132) The provider-auth suite: the five interactive
  // login commands + the spend/budget read. SIX new RUNTIME names — they enter
  // `TAURI_RUNTIME_API` in the same commit as this line (the guard's
  // runtime-pin assertion imports the real barrel).
  providerLoginOauth,
  providerLoginOidc,
  providerLoginSsoPoll,
  providerLoginSsoChooseTeam,
  providerLoginPasteToken,
  getProviderBudget,
  getExternalHarnessUsage,
  prepareCodex,
} from "./tauri/commands/settings";

export {
  // (ADR 0121, Task 5) The desktop-owned Search-provider key — the read that answers
  // its STATE and the write that stores or clears it. BOTH enter `TAURI_RUNTIME_API`
  // and `TAURI_PUBLIC_API` in this commit, and exactly ONE TYPE name enters with them
  // (`SearchProviderKeyDto`, `TAURI_PUBLIC_API` only — the `AutoGuards`/`Artifact`
  // precedent). They land in the same commit that registers the two commands in
  // `src-tauri/src/lib.rs`, because `scripts/check-commands.sh` reddens a registration
  // with no consumer and a consumer with no registration. The consumer evidence it counts
  // is the two literal `invoke("…")` calls in `./tauri/commands/searchProviders.ts` —
  // never anything here, since this barrel holds no `invoke` at all (the pure-surface
  // assertion in `tauriBarrel.test.ts` is what keeps that true).
  getSearchProviderKeys,
  setSearchProviderKey,
} from "./tauri/commands/searchProviders";

export {
  listSpaces,
  deleteSpace,
  setSpaceTrusted,
  spaceForPath,
  reorderSpaces,
  ensureAgentsDir,
} from "./tauri/commands/spaces";

export {
  getBoard,
  createTask,
  getTask,
  editTask,
  // The card's TAGS write, and it is a SEPARATE wrapper rather than a fourth
  // argument on `editTask` for the two reasons the Rust command's own header
  // states: a tag set is replaceable as a unit where a title is not (so `""` is a
  // write of the empty set and there is no KEEP/CLEAR/WRITE three-state for
  // `tauri::ipc::Request` to disambiguate), and `src-tauri/src/commands/tasks.rs`
  // sits at its 735-code-line size baseline. It answers the already-pinned
  // `TaskRow`, so no new TYPE name enters with it. The literal
  // `invoke("set_task_tags")` inside the wrapper is what `check-commands.sh`
  // counts as that command's consumer.
  setTaskTags,
  moveTask,
  reorderTasks,
  linkSession,
  // (A4, spec §3) Starts a Session for a card through the SAME path
  // `startSession` uses (no `system_prompt` seed — see the wrapper's doc) and
  // records the `task_sessions` link. It enters `TAURI_RUNTIME_API` and
  // `TAURI_PUBLIC_API` in this commit; it returns the already-pinned
  // `SessionInfo`, so no new TYPE name enters with it.
  startTaskSession,
  // (issue #179, spec §4, ADRs 0098 + 0099) The six Stage verbs and the
  // Strict-workflow pair. All EIGHT enter `TAURI_RUNTIME_API` and
  // `TAURI_PUBLIC_API` in this commit; none adds a TYPE name, because the six
  // Stage verbs return the already-pinned `StageDto` and the other four return
  // `void`/`boolean` primitives. `StageDto` itself gains `onEnterSkill` and
  // `nextSlugs` in the same commit — widening an existing interface does not move
  // either list, but leaving it narrow would make the wired type a lie.
  createStage,
  renameStage,
  setStageSkill,
  setStageNext,
  reorderStages,
  deleteStage,
  setBoardStrict,
  getBoardStrict,
  // (the workflow graph) The two per-COLUMN auto-advance fields. Both enter
  // `TAURI_RUNTIME_API` and `TAURI_PUBLIC_API` in this commit, and neither adds a
  // TYPE name: both answer the already-pinned `StageDto`, which GAINS `auto` and
  // `promptPrefix` in the same commit — widening an existing interface moves neither
  // list (the `onEnterSkill`/`nextSlugs` precedent one block above), but leaving it
  // narrow would make the wired type a lie about a column the database already
  // answers for.
  setStageAuto,
  setStagePromptPrefix,
  // (the Workflows canvas) The third per-COLUMN field and the third wrapper of the
  // same shape: the node's hand-arranged position. It enters `TAURI_RUNTIME_API`
  // AND `TAURI_PUBLIC_API` in this commit and adds no TYPE name — it answers the
  // already-pinned `StageDto`, which GAINS `positionX`/`positionY` here (the
  // `auto`/`promptPrefix` precedent immediately above). It takes BOTH coordinates
  // in one call and refuses a half pair, so the wrapper has no "move one axis" arm
  // and the canvas cannot paint half a node.
  setStagePosition,
  // (the workflow graph) The two per-SPACE auto-chain guards — the `Strict
  // workflow` pair's twin (a `void` write, and a read that seeds the editor).
  // `setAutoGuards` adds no TYPE name and `getAutoGuards` adds exactly ONE,
  // `AutoGuards` below: a `Serialize` row type like `Artifact`, so it enters
  // `TAURI_PUBLIC_API` and, being a TYPE, NOT `TAURI_RUNTIME_API`.
  setAutoGuards,
  getAutoGuards,
  // The auto-advance chain's RUN RECORD — the three the runtime counts its steps
  // and its spend against. All THREE enter `TAURI_RUNTIME_API` and
  // `TAURI_PUBLIC_API` in this commit, and exactly ONE TYPE name enters with them:
  // `WorkflowRunRow`, which is a `Serialize` row type and therefore lands in
  // `TAURI_PUBLIC_API` alone (the `AutoGuards` / `Artifact` precedent directly
  // above). They are registered because the runtime is TypeScript and reaches the
  // table over IPC: the verbs shipped with no command layer on the theory that an
  // in-process caller would use them, and the caller turned out to be on the other
  // side of the wire. NO store action accompanies either, and the wrapper
  // module's section header gives the reason (run bookkeeping is not board-slice
  // state) — an unexplained absence reads as an oversight, so it is stated there.
  // A THIRD wrapper, `workflowRunOpen`, was deleted as dead IPC along with its
  // command and its `Db` verb: nothing called it, and the consumer gate could not
  // see that because the wrapper's own `invoke("workflow_run_open")` literal
  // counted as its consumer.
  workflowRunStep,
  workflowRunClose,
  workflowAdvanceAdvice,
  // (issue #180 D1, spec §1) The two artifact commands — a HUMAN surface today,
  // and the verbs the crate seam's D2 step will build on. Both enter
  // `TAURI_RUNTIME_API` and `TAURI_PUBLIC_API` in this commit. Neither is a model
  // tool: D1 advertises nothing to a model, and
  // `commands::tasks::tests::artifacts::d1_ships_no_model_facing_artifact_verb`
  // pins that from the source text.
  writeArtifact,
  getArtifact,
  // (spec D3/D9/D12) The app-wide **Task badge** read — a RUNTIME wrapper, and it
  // is this `invoke("task_numbers")` literal that `scripts/check-commands.sh`
  // counts as the command's consumer. It enters `TAURI_RUNTIME_API` AND
  // `TAURI_PUBLIC_API`; the two TYPE names it traffics in stay in
  // `TAURI_PUBLIC_API` only (the `Artifact`/`ArtifactMeta` precedent).
  taskNumbers,
} from "./tauri/commands/tasks";

export {
  taskAssistantStartSession,
  taskAssistantResumeSession,
  taskAssistantListSessions,
} from "./tauri/commands/taskAssistant";

// (ADR 0135) The Chat Client Mode's three session commands. Each one is registered in
// `src-tauri/src/lib.rs`'s `generate_handler!` in THIS commit, and the literal
// `invoke("chat_…")` inside each wrapper is that registration's only consumer —
// `scripts/check-commands.sh` reddens either half alone.
export {
  chatStartSession,
  chatResumeSession,
  chatListSessions,
  chatEnsureScratchpadSession,
  chatPromoteScratchpadSession,
} from "./tauri/commands/chat";
// (ADR 0148) The Chat tenant's MEMORY panel — FOUR commands (see / edit / delete /
// clear), registered in `src-tauri/src/lib.rs`'s `generate_handler!` in the wave
// that landed them, and each one's literal `invoke("chat_…_memor*")` inside
// `./tauri/commands/chatMemories.ts` is that registration's consumer:
// `scripts/check-commands.sh` reddens EITHER half alone, and this barrel is the only
// path a store or component may take (its header explains the mock seam, and
// `src/lib/tauriBarrel.test.ts` convicts a consumer that bypasses it).
//
// There is deliberately NO add/create wrapper: a memory is written by the model
// through the `remember` host verb, never by a hand-typed IPC call. The one TYPE name
// these four traffic in, `ChatMemoryRow`, is TYPE-ONLY and lands in
// `TAURI_PUBLIC_API` alone above (the `ChatSessionRecord` precedent).
export {
  chatListMemories,
  chatUpdateMemory,
  chatDeleteMemory,
  chatClearMemories,
} from "./tauri/commands/chatMemories";
export {
  scratchpadEnsureSession,
  scratchpadClearSession,
  scratchpadPromoteSession,
} from "./tauri/commands/scratchpad";

export {
  listSkills,
  listAgentDefinitionsForSpace,
  listAgentDefinitionReports,
  listSpaceListing,
  listCompletionEntries,
} from "./tauri/commands/catalogs";

export {
  listSkillRemotes,
  installSkillRemote,
  updateSkillRemote,
  removeSkillRemote,
} from "./tauri/commands/skillRemotes";

export {
  respondPermission,
  respondInteractiveRequest,
} from "./tauri/commands/gates";

export {
  attentionArm,
  attentionDisarm,
  playAlertSound,
} from "./tauri/commands/attention";

// (card #115, plan D6) The lever notification signals — ONE runtime wrapper and
// ONE type-only name. `leverNotify` enters `TAURI_RUNTIME_API` AND
// `TAURI_PUBLIC_API` in this commit (the `writeArtifact`/`Artifact` precedent);
// `LeverNotifyOutcome` enters `TAURI_PUBLIC_API` ALONE, because a type has no
// runtime key and adding it to the runtime list would fail that list's
// `Object.keys(mod)` assertion. It is registered in `src-tauri/src/lib.rs`'s
// `generate_handler!` in this same commit, and the literal `invoke("lever_notify")`
// inside this wrapper is what `scripts/check-commands.sh` counts as that command's
// consumer — a registration with no consumer, or a consumer with no registration,
// reddens that gate.
export { leverListSpaceLinks, leverSetSpaceSyncKey } from "./tauri/commands/spaceSync";
export type { SpaceSyncLink } from "./tauri/commands/spaceSync";

export { leverNotify } from "./tauri/commands/lever";
export type { LeverNotifyKind } from "./tauri/commands/lever";
// (total sync — the pairing entry point) `leverPair` enters `TAURI_RUNTIME_API`
// AND `TAURI_PUBLIC_API`; the TWO type names it traffics in,
// `LeverPairOutcome` and `LeverPairErrorKind`, enter `TAURI_PUBLIC_API` ALONE,
// because a type has no runtime key and adding either to the runtime list would
// fail that list's `Object.keys(mod)` assertion. Both types are declared in
// `tauri/commands/lever.ts` and NOT in `src/lib/tauri/types.ts`, which is at its
// ledger row with zero headroom — a deliberate deviation recorded at the
// declaration. The literal `invoke("lever_pair")` inside the wrapper is what
// `scripts/check-commands.sh` counts as that command's consumer.
export { leverPair } from "./tauri/commands/lever";
export type { LeverPairOutcome, LeverPairErrorKind } from "./tauri/commands/lever";
// (total sync — the vault enrolment) `leverEnrol` enters `TAURI_RUNTIME_API` AND
// `TAURI_PUBLIC_API`; the TWO type names it traffics in, `LeverEnrolOutcome` and
// `LeverEnrolErrorKind`, enter `TAURI_PUBLIC_API` ALONE, because a type has no runtime
// key and adding either to the runtime list would fail that list's `Object.keys(mod)`
// assertion. Both are declared in `tauri/commands/lever.ts` and NOT in
// `src/lib/tauri/types.ts`, which is at its ledger row with zero headroom — the same
// deviation recorded at the `leverPair` declaration above. The literal
// `invoke("lever_enrol")` inside the wrapper is what `scripts/check-commands.sh` counts
// as that command's consumer.
export { leverEnrol } from "./tauri/commands/lever";
export type { LeverEnrolOutcome, LeverEnrolErrorKind } from "./tauri/commands/lever";
// (total sync — THE TRIGGER) `leverSyncNow` enters `TAURI_RUNTIME_API` AND
// `TAURI_PUBLIC_API`; the TWO type names it traffics in, `LeverSyncOutcome` and
// `LeverSyncErrorKind`, enter `TAURI_PUBLIC_API` ALONE, because a type has no runtime key
// and adding either to the runtime list would fail that list's `Object.keys(mod)`
// assertion. Both are declared in `tauri/commands/lever.ts` and NOT in
// `src/lib/tauri/types.ts`, which is at its ledger row with zero headroom — the same
// deviation recorded at the `leverPair` declaration above. The literal
// `invoke("lever_sync_now")` inside the wrapper is what `scripts/check-commands.sh` counts
// as that command's consumer.
export { leverSyncNow } from "./tauri/commands/lever";
export type { LeverSyncOutcome, LeverSyncErrorKind } from "./tauri/commands/lever";
// (total sync — the destructive Replace command) The runtime wrapper and its
// Replace-specific outcome/error types. Replace is deliberately NOT a mode of
// `leverSyncNow`; its confirmation and error advice live in the Replace dialog.
export { leverReplaceCorpus } from "./tauri/commands/lever";
export type {
  LeverReplaceOutcome,
  LeverReplaceError,
  LeverReplaceErrorKind,
} from "./tauri/commands/lever";
// (total sync — persisted status, password-based vault unlock, and explicit lock)
// Runtime wrappers enter both pinned lists; their types enter `TAURI_PUBLIC_API` alone.
// The config/credential directories are Tauri managed state, so `leverUnlock` sends
// only `{ password }` and `leverLock` sends no payload.
export { leverStatus, leverUnlock, leverLock } from "./tauri/commands/lever";
export type {
  LeverStatus,
  LeverUnlockOutcome,
  LeverUnlockErrorKind,
  LeverLockOutcome,
} from "./tauri/commands/lever";

export {
  externalOpen,
} from "./tauri/commands/external";

export {
  getWindowState,
  // (attention-alert click route, T2) The window raise the alert's body click
  // asks for. No payload, so no arg-key contract to pin beyond the command NAME
  // — which `src/lib/tauri.test.ts` pins to the zero-arg `invoke` form.
  raiseAttentionWindow,
} from "./tauri/commands/window";

export { getGitSummary, getSessionGitSummary } from "./tauri/commands/git";
export type { GitDiffStat, GitSummary } from "./tauri/commands/git";

export {
  changeSessionExecutionDirectory,
  getSessionExecutionDirectory,
  getSessionContextDirectory,
} from "./tauri/commands/executionDirectory";

export { createSessionWorktree } from "./tauri/commands/worktree";
export type { SessionWorktreeResult } from "./tauri/commands/worktree";

export type {
  SessionHandoffMode,
  WorkflowEndpointKind,
  WorkflowActionKind,
  WorkflowEdgeDto,
  WorkflowActionDto,
  WorkflowLoopRunDto,
  WorkflowGraphDto,
  PullNextConfig,
  LoopStepVerdict,
  WorkflowActionInput,
  WorkflowEdgeInput,
  WorkflowFileScope,
  WorkflowFileEntryDto,
} from "./tauri/commands/workflowV2";

export {
  getWorkflowGraph,
  upsertWorkflowEdge,
  updateWorkflowEdge,
  deleteWorkflowEdge,
  createWorkflowAction,
  updateWorkflowAction,
  deleteWorkflowAction,
  setWorkflowActionPosition,
  updateTaskSessionStage,
  stepWorkflowLoop,
  recordWorkflowLoopFailure,
  releaseWorkflowLoopPick,
  workflowLoopRunForSession,
  creditWorkflowLoopTaskForSession,
  closeWorkflowLoop,
  replaceWorkflowGraph,
  listWorkflowFiles,
  saveWorkflowFile,
  deleteWorkflowFile,
} from "./tauri/commands/workflowV2";

export {
  listenLeverSyncApplied,
  listenSessionUpdate,
  listenSessionClosed,
  listenSessionReceived,
  listenSessionStalled,
  listenSessionTitled,
  listenSessionExecutionDirectory,
  listenSessionContextDirectory,
  listenSessionSaved,
  listenPermissionRequest,
  listenInteractiveRequest,
  listenInteractiveRequestClose,
  listenInteractiveEvent,
  listenSubagentSessionStarted,
  listenSubagentClosed,
  listenWindowState,
  // (attention-alert click route, T2) The alert's body click — the twelfth
  // wrapper in this file, and the reason `ipc/events.ts` now counts twelve
  // Tauri names from here rather than eleven.
  listenAttentionAlertClicked,
  // (attention-alert cue, ADR 0133) The alert's audible cue: Rust emits this
  // when the alert survived the focus drop, and the renderer plays the chosen
  // clip. A RUNTIME value, so it enters both pinned API lists in
  // `tauriBarrel.test.ts`, as the wrapper above does.
  listenAttentionAlertSound,
  // (Task 5, remote switcher) The SSE-drop notice: Rust emits
  // `remote-target-disconnected` when the stream to the connected target
  // closes, and the renderer returns cleanly to Local. A RUNTIME value, so it
  // enters both pinned API lists in `tauriBarrel.test.ts`.
  listenRemoteTargetDisconnected,
} from "./tauri/events";

export {
  // (Task 5, remote switcher) The four controller commands. Every one is a
  // RUNTIME value, so every one enters BOTH pinned API lists in
  // `tauriBarrel.test.ts` in the same commit as this re-export and the
  // `generate_handler!` registrations in `src-tauri/src/lib.rs`. The THREE
  // TYPE names they traffics in (`RemoteTargetSummary`, `RemoteTargetList`,
  // `ActiveTargetInfo`) are TYPE-ONLY and enter `TAURI_PUBLIC_API` alone above
  // (the `AccessRule`/`AccessDirection` precedent); `RemoteTargetDisconnectedPayload`
  // rides the listener block above. The literal `invoke("…")` calls inside
  // `./tauri/commands/remote.ts` are what `scripts/check-commands.sh` counts
  // as each command's consumer.
  remoteListTargets,
  remoteGetActiveTarget,
  remoteConnect,
  remoteDisconnect,
  sendSessionToRemote,
  listRemoteTaskSessions,
  dispatchTaskToRemote,
} from "./tauri/commands/remote";
export type {
  RemoteTargetSummary,
  RemoteTargetList,
  ActiveTargetInfo,
  RemoteTargetDisconnectedPayload,
  RemoteSessionTransferResult,
  RemoteTaskSession,
  RemoteTaskDispatchErrorKind,
  RemoteTaskDispatchError,
} from "./tauri/commands/remote";
export type {
  LeverSyncAppliedPayload,
  SessionReceivedPayload,
} from "./tauri/events";
