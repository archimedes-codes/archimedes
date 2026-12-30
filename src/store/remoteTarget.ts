import { create } from "zustand";
import {
  listSessions as listSessionsCommand,
  remoteConnect,
  remoteDisconnect,
  remoteGetActiveTarget,
  remoteListTargets,
  type RemoteTargetSummary,
} from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import { resetSessionAsyncState, useSessions } from "./sessions";
import { usePermissions } from "./permissions";
import { useInteractive, raiseReadyFence } from "./interactive";
import { useSubagents } from "./subagents";
import { useSubagentSelection } from "./subagentSelection";
import { useQueuedPrompts } from "./queuedPrompts";
import { useUnseenFinished } from "./unseenFinished";
import { useDrafts } from "./drafts";
import { useTasks } from "./tasks";
import { useWorkflows } from "./workflows";
import { resetWorkflowGraphAsyncState, useWorkflowGraph } from "./workflowGraph";
import { useTaskAssistant } from "./taskAssistant";
import { resetChatAsyncState, useChat } from "./chat";
import { useChatMemories } from "./chatMemories";
import { resetScratchpadAsyncState, useScratchpad } from "./scratchpad";
import { resetModelCatalogAsyncState, useModelCatalog } from "./modelCatalog";
import { useAppBoot, invalidateAppBoot } from "./appBoot";
import { resetRemoteTasks, useRemoteTasks } from "./remoteTasks";
import { resetTaskLaunchInFlight } from "./taskLaunch";
import type { StoreApi } from "zustand";
import {
  currentTargetGeneration,
  currentTargetIdentity,
  currentTargetOperation,
  advanceTargetGeneration,
  isCurrentTargetGeneration,
  isCurrentTargetOperation,
  nextTargetOperation,
  setTargetIdentity,
} from "./targetGeneration";

export { currentTargetGeneration, currentTargetOperation } from "./targetGeneration";

/** Mirror a remote target's `interactive-event` state into `useSessions.inTurn`
 *  so pre-existing or target-initiated turns clear/set their spinner and
 *  composer lock even when this controller did not invoke `sendPrompt`. */
export function syncRemoteInteractiveState(sessionId: string): void {
  if (useRemoteTarget.getState().activeTarget.kind !== "remote") return;
  const nextState = useInteractive.getState().agentState[sessionId];
  const sessionsState = useSessions.getState();
  if (nextState === "idle" && sessionsState.inTurn[sessionId]) {
    sessionsState.turnCompleted(sessionId, "end_turn");
  } else if (
    nextState === "working" &&
    !sessionsState.inTurn[sessionId] &&
    sessionsState.sessions.some((x) => x.sessionId === sessionId)
  ) {
    sessionsState.beginTurn(sessionId);
  }
}

/**
 * THE ACTIVE TARGET, and the orchestration that moves between Local and a
 * paired remote.
 *
 * WHY THIS STORE EXISTS. The Rust side owns the ActiveTarget state
 * (`lever/remote/controller.rs`), and the four controller commands
 * (`remote_list_targets` / `remote_get_active_target` / `remote_connect` /
 * `remote_disconnect`) are its wire surface. The RENDERER needs one place that
 * answers "which target am I talking to" and that can perform a switch: every
 * other store in `src/store/` is target-scoped (sessions, spaces, tasks,
 * workflows, the chat tenant, …) and every one of them holds state that is
 * meaningless once the target changes. This store is the switch's owner; the
 * stores it resets are the switch's consequence.
 *
 * WHY `activeTarget` IS A DISCRIMINATED UNION. `{kind: "local"}` and
 * `{kind: "remote", deviceId, name}` cannot be confused, and a reader can
 * narrow on `kind` without a second flag that could disagree with it. The
 * shape is derived from `remote_get_active_target`'s `ActiveTargetInfo`
 * (`isRemote` + `target`), not stored twice.
 *
 * WHY THE RESET IS `setState(store.getInitialState(), true)` AND NOT A
 * HAND-WRITTEN KEY LIST. zustand's `setState` SHALLOW-MERGES by default, so a
 * partial reset leaves every other dirty key standing — the exact leak
 * `src/test/resetStores.ts` exists to end, and the reason that helper passes
 * `replace = true` for every store it owns. A target switch must install the
 * WHOLE captured initial state, actions included, or a reader sees a half-fresh
 * store. The list below is the census of target-scoped stores; it is asserted
 * by `TargetSwitcher.test.tsx`, which dirties each one and asserts the reset.
 *
 * THE BARREL ONLY (ADR 0074). Every IPC name arrives through `../lib/tauri` —
 * a direct `lib/tauri/commands/remote` import bypasses the
 * `vi.mock("../lib/tauri")` seam every test here stands on, and
 * `tauriBarrel.test.ts` / `tauriBoundary.test.ts` redden on it.
 *
 * NO LINES ARE ADDED TO `src/store/sessions.ts`: that file is baselined at its
 * ledger row with zero headroom (`scripts/file-size-baseline.txt`), so the
 * orchestration lives here instead.
 */

/** The target this install is talking to: Local, or one paired remote. */
export type ActiveTarget =
  | { kind: "local" }
  | { kind: "remote"; deviceId: string; name: string };

export interface RemoteTargetState {
  /** The connected target. Starts Local; `remoteGetActiveTarget` re-hydrates it. */
  activeTarget: ActiveTarget;
  /** The discoverable targets, self filtered out (Rust's discovery filter). */
  targets: RemoteTargetSummary[];
  /** True while a connect/disconnect is in flight; the dropdown disables its
   *  actions so a double click cannot race two switches. */
  switching: boolean;
  /** Which switch owns the in-flight operation, if any. */
  switchKind: "remote" | "local" | null;
  /** Device whose replacement connect is in flight, if any. */
  connectingDeviceId: string | null;
  /** Monotonic nonce for user-initiated switches; forced disconnect fallbacks
   *  leave it unchanged so their own notice can be recorded. */
  switchNonce: number;
  /** `describeIpcError(err)` for the last failed switch or fetch, or `null`. */
  error: string | null;

  /** Replace the discoverable target list (used by the picker's fresh fetch). */
  setTargets: (targets: RemoteTargetSummary[]) => void;

  /** Re-read the active target and the discoverable list from Rust.
   *  Resolves to the target generation that completed hydration, or `null`
   *  when hydration failed or was superseded. App uses the generation to
   *  prevent a stale hydration from starting a boot against a newer switch. */
  hydrate: () => Promise<number | null>;
  /** Connect to a paired target, then reset every target-scoped store. */
  switchToRemote: (target: RemoteTargetSummary) => Promise<void>;
  /** Connect to the link's device and select its live Session. Returns false when
   *  the target could not be connected; the store's error explains why. */
  switchToRemoteAndSelectSession: (
    deviceId: string,
    sessionId: string,
  ) => Promise<boolean>;
  /** Disconnect back to Local, then reset every target-scoped store.
   *  `force` is used by a disconnect event: Rust has already left the remote,
   *  so the renderer must reset even if a replacement connect is in flight. */
  switchToLocal: (force?: boolean) => Promise<void>;
  /** Handle a disconnect event for the currently active remote device.
   *  Returns true only when this call performed the Local reset. */
  handleDisconnected: (deviceId: string) => Promise<boolean>;
}

/** Every target-scoped Zustand store, reset wholesale on a target switch.
 *
 *  Typed as `StoreApi<unknown>[]` rather than left to inference: the state
 *  types differ, so an inferred array has a UNION element type, and calling
 *  `setState` on a union of differently-typed signatures is a `tsc` error
 *  ("Each member of the union type has signatures, but none of those
 *  signatures are compatible") — the same reason `src/test/resetStores.ts`
 *  types its list this way. `unknown` is sound here because the value passed
 *  to `setState` is that same store's own `getInitialState()` result. */
const TARGET_SCOPED_STORES: readonly StoreApi<unknown>[] = [
  useSessions,
  usePermissions,
  useInteractive,
  useSubagents,
  useSubagentSelection,
  useQueuedPrompts,
  useUnseenFinished,
  useDrafts,
  useTasks,
  useWorkflows,
  useWorkflowGraph,
  useTaskAssistant,
  useChat,
  useChatMemories,
  useScratchpad,
  useModelCatalog,
  useAppBoot,
  useRemoteTasks,
];

/**
 * Reset EVERY target-scoped store to the state zustand captured at creation,
 * then re-seed the reads the app shell owns.
 *
 * The order is load-bearing:
 *  1. `resetTaskLaunchInFlight()` clears the module-scope in-flight guard and
 *     pending-claim registries (`taskLaunch.ts`) — a module `Map`/`Set` is not
 *     store state, so the store reset cannot reach it.
 *  2. `raiseReadyFence()` bumps the interactive ready fence, so no read that
 *     started before the switch may paint a bell into the freshly reset
 *     stores. It is exported from `interactive.ts` precisely so this
 *     orchestration can raise it without requiring a `sessionId`.
 *  3. Each store is reset with `setState(store.getInitialState(), true)` —
 *     replace, not merge, for the reason the store's header states.
 *  4. `useAppBoot.retryBoot()` re-runs the boot trio (`listSessions` /
 *     `listSpaces` / `sessionRecency`) against the NEW target. It never
 *     rejects (it captures into `useAppBoot.error`), so the `await` cannot
 *     produce an unhandled rejection.
 *  5. In Local, `useSessions.refreshTaskNumbers()` and
 *     `useModelCatalog.loadModels()` are fire-and-forget: a late arrival paints
 *     a badge or a catalog a tick later, and neither has an ordering constraint
 *     against the boot trio. On Remote those commands are local-data IPC and
 *     are refused by the backend, so the stores stay reset instead of issuing
 *     knowingly invalid reads.
 */
/** Clear every target-scoped Zustand store AND every module-level async
 *  registry/epoch so pre-switch continuations cannot leak into the new target. */
function clearTargetScopedState(): void {
  invalidateAppBoot();
  resetTaskLaunchInFlight();
  resetRemoteTasks();
  resetSessionAsyncState();
  resetModelCatalogAsyncState();
  resetWorkflowGraphAsyncState();
  resetChatAsyncState();
  resetScratchpadAsyncState();
  raiseReadyFence();
  useTasks.getState().reset();
  for (const store of TARGET_SCOPED_STORES) {
    store.setState(store.getInitialState(), true);
  }
}

async function resetTargetScopedStores(
  generation: number,
): Promise<boolean | null> {
  clearTargetScopedState();
  const booted = await useAppBoot.getState().retryBoot();
  if (
    booted !== null &&
    isCurrentTargetGeneration(generation) &&
    useRemoteTarget.getState().activeTarget.kind === "local"
  ) {
    void useSessions.getState().refreshTaskNumbers();
    void useModelCatalog.getState().loadModels();
  }
  return booted;
}

function targetIdentity(target: ActiveTarget): string {
  return target.kind === "local"
    ? "local"
    : `remote:${target.deviceId}`;
}

function targetDeviceId(target: ActiveTarget): string | null {
  return target.kind === "remote" ? target.deviceId : null;
}

/** Install the target that owns subsequent IPC and advance stale-work guards. */
function installActiveTarget(
  set: (state: Partial<RemoteTargetState>) => void,
  target: ActiveTarget,
  invalidate = true,
): void {
  const identity = targetIdentity(target);
  if (identity !== currentTargetIdentity()) {
    setTargetIdentity(identity);
  }
  // A successful switch resets target-scoped state even when it reconnects to
  // the same target. Hydration only invalidates when it actually resets stores.
  if (invalidate) {
    advanceTargetGeneration();
  }
  set({ activeTarget: target });
}

/** Map the Rust `ActiveTargetInfo` onto the store's discriminated union. */
function activeTargetFromInfo(info: {
  isRemote: boolean;
  target: RemoteTargetSummary | null;
}): ActiveTarget {
  if (info.isRemote) {
    if (info.target === null) {
      throw new Error("remote target hydration returned isRemote=true with no target");
    }
    return {
      kind: "remote",
      deviceId: info.target.deviceId,
      name: info.target.name,
    };
  }
  return { kind: "local" };
}

export const useRemoteTarget = create<RemoteTargetState>((set, get) => ({
  activeTarget: { kind: "local" },
  targets: [],
  switching: false,
  switchKind: null,
  connectingDeviceId: null,
  switchNonce: 0,
  error: null,

  setTargets: (targets) => set({ targets }),

  hydrate: async () => {
    // A switch owns the target and its boot re-seed. Starting hydration during
    // one must not invalidate that switch's generation and strand `switching`.
    if (get().switching) return null;
    const operation = nextTargetOperation();
    // The active target and the discoverable list are INDEPENDENT reads.
    // `remoteListTargets()` rejects when the install is unpaired or Lever is
    // unreachable; that must never block the active-target read, or a paired
    // install that cannot reach Lever would hydrate `null` and the app would
    // skip its local boot entirely. Read the active target first, then let
    // discovery fail on its own (the cached `targets` list stays as the
    // dropdown's backstop).
    let info;
    try {
      info = await remoteGetActiveTarget();
    } catch (err) {
      if (isCurrentTargetOperation(operation)) {
        set({ error: describeIpcError(err) });
      }
      return null;
    }
    if (!isCurrentTargetOperation(operation)) return null;
    let activeTarget: ActiveTarget;
    try {
      activeTarget = activeTargetFromInfo(info);
    } catch (err) {
      if (isCurrentTargetOperation(operation)) {
        set({ error: describeIpcError(err) });
      }
      return null;
    }
    if (get().switching) {
      return null;
    }
    let list: { targets: RemoteTargetSummary[] } = { targets: get().targets };
    try {
      list = await remoteListTargets();
    } catch {
      // Discovery failed (unpaired or Lever unreachable): keep the cached
      // list. This is a non-fatal degradation, not a hydration failure.
    }
    if (!isCurrentTargetOperation(operation)) return null;
    const previousIdentity = currentTargetIdentity();
    const shouldReset =
      activeTarget.kind === "remote" ||
      previousIdentity !== targetIdentity(activeTarget);
    installActiveTarget(set, activeTarget, shouldReset);
    set({ targets: list.targets, error: null });
    // App re-runs its ordinary boot fetch after hydration. Reset the
    // target-scoped stores here so the old target's rows cannot paint while
    // that fetch is in flight; do not persist Rust's state ourselves.
    if (shouldReset) {
      clearTargetScopedState();
    }
    return currentTargetGeneration();
  },

  handleDisconnected: async (deviceId) => {
    const state = get();
    const isActiveDevice =
      targetDeviceId(state.activeTarget) === deviceId ||
      state.connectingDeviceId === deviceId;
    if (!isActiveDevice) return false;
    if (state.switching && state.switchKind === "local") return false;
    // Rust has already flipped ActiveTarget to Local. A drop during a remote
    // switch must still force the renderer back to Local, but a stale event
    // for another device must never clear the newer target.
    await useRemoteTarget.getState().switchToLocal(true);
    return targetDeviceId(get().activeTarget) === null;
  },

  switchToRemote: async (target) => {
    if (get().switching) return;
    const operation = nextTargetOperation();
    set({
      switching: true,
      switchKind: "remote",
      connectingDeviceId: target.deviceId,
      switchNonce: get().switchNonce + 1,
      targets: [],
      error: null,
    });
    try {
      await remoteConnect(target.deviceId);
      if (!isCurrentTargetOperation(operation)) return;
      installActiveTarget(set, {
        kind: "remote",
        deviceId: target.deviceId,
        name: target.name,
      });
      const generation = currentTargetGeneration();
      const booted = await resetTargetScopedStores(generation);
      if (!isCurrentTargetOperation(operation) || booted === null) return;
      if (!booted) {
        throw new Error(useAppBoot.getState().error ?? "failed to load target data");
      }
      set({ error: null });
    } catch (err) {
      if (!isCurrentTargetOperation(operation)) return;
      const message = describeIpcError(err);
      set({ error: message });
    } finally {
      if (isCurrentTargetOperation(operation)) {
        set({
          switching: false,
          switchKind: null,
          connectingDeviceId: null,
          switchNonce: get().switchNonce + 1,
        });
      }
    }
  },

  switchToRemoteAndSelectSession: async (deviceId, sessionId) => {
    const state = get();
    if (state.switching) return false;
    const active = state.activeTarget;
    if (active.kind !== "remote" || active.deviceId !== deviceId) {
      let target = state.targets.find((candidate) => candidate.deviceId === deviceId);
      if (!target) {
        // Discovery before a switch is target-scoped too. Capture the current
        // generation before the await and do not let a late list install targets
        // or initiate a switch into a target selected by somebody else.
        const generation = currentTargetGeneration();
        try {
          const fresh = await remoteListTargets();
          if (!isCurrentTargetGeneration(generation)) return false;
          target = fresh.targets.find((candidate) => candidate.deviceId === deviceId);
          set({ targets: fresh.targets });
        } catch (error) {
          if (!isCurrentTargetGeneration(generation)) return false;
          set({ error: describeIpcError(error) });
          return false;
        }
      }
      if (!target) {
        set({ error: `Remote target ${deviceId} is not online.` });
        return false;
      }
      const preSwitchOperation = currentTargetOperation();
      try {
        await get().switchToRemote(target);
      } catch (error) {
        if (currentTargetOperation() === preSwitchOperation) {
          set({ error: describeIpcError(error) });
        }
        return false;
      }
      if (currentTargetOperation() > preSwitchOperation + 1) {
        return false;
      }
      const afterSwitch = get().activeTarget;
      if (
        afterSwitch.kind !== "remote" ||
        afterSwitch.deviceId !== deviceId
      ) {
        if (get().error === null) {
          set({ error: `Could not switch to remote target ${deviceId}.` });
        }
        return false;
      }
    }
    const postSwitchGeneration = currentTargetGeneration();
    const sessions = useSessions.getState();
    const known = [
      ...sessions.sessions,
      ...sessions.historySessions,
      ...sessions.archivedSessions,
    ];
    if (!known.some((session) => session.sessionId === sessionId)) {
      try {
        const rows = await listSessionsCommand(true);
        if (
          !isCurrentTargetGeneration(postSwitchGeneration) ||
          targetDeviceId(get().activeTarget) !== deviceId
        ) {
          return false;
        }
        useSessions.getState().setHistorySessions(rows);
      } catch (error) {
        if (
          !isCurrentTargetGeneration(postSwitchGeneration) ||
          targetDeviceId(get().activeTarget) !== deviceId
        ) {
          return false;
        }
        set({ error: describeIpcError(error) });
        return false;
      }
    }
    if (
      !isCurrentTargetGeneration(postSwitchGeneration) ||
      targetDeviceId(get().activeTarget) !== deviceId
    ) {
      return false;
    }
    useSessions.getState().openSession(sessionId);
    return true;
  },

  switchToLocal: async (force = false) => {
    const state = get();
    if ((state.switching && !force) || (state.activeTarget.kind === "local" && !state.switching)) return;
    const operation = nextTargetOperation();
    set({
      switching: true,
      switchKind: "local",
      connectingDeviceId: null,
      switchNonce: force ? get().switchNonce : get().switchNonce + 1,
      targets: [],
      error: null,
    });
    let disconnectError: unknown = null;
    try {
      try {
        // Rust has already left the remote for a forced event; avoid a duplicate
        // disconnect write while still performing the renderer reset.
        if (!force) await remoteDisconnect();
      } catch (err) {
        if (!force) throw err;
        disconnectError = err;
      }
      if (!isCurrentTargetOperation(operation)) return;
      installActiveTarget(set, { kind: "local" });
      const generation = currentTargetGeneration();
      const booted = await resetTargetScopedStores(generation);
      if (!isCurrentTargetOperation(operation) || booted === null) return;
      if (!booted) {
        throw new Error(useAppBoot.getState().error ?? "failed to load target data");
      }
      if (disconnectError !== null) throw disconnectError;
      set({ error: null });
    } catch (err) {
      if (!isCurrentTargetOperation(operation)) return;
      const message = describeIpcError(err);
      set({ error: message });
    } finally {
      if (isCurrentTargetOperation(operation)) {
        set({
          switching: false,
          switchKind: null,
          connectingDeviceId: null,
          switchNonce: force ? get().switchNonce : get().switchNonce + 1,
        });
      }
    }
  },
}));
