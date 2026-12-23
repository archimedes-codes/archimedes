import { create } from "zustand";
import {
  remoteConnect,
  remoteDisconnect,
  remoteGetActiveTarget,
  remoteListTargets,
  type RemoteTargetSummary,
} from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import { useSessions } from "./sessions";
import { usePermissions } from "./permissions";
import { useInteractive, raiseReadyFence } from "./interactive";
import { useSubagents } from "./subagents";
import { useSubagentSelection } from "./subagentSelection";
import { useQueuedPrompts } from "./queuedPrompts";
import { useUnseenFinished } from "./unseenFinished";
import { useDrafts } from "./drafts";
import { useTasks } from "./tasks";
import { useWorkflows } from "./workflows";
import { useWorkflowGraph } from "./workflowGraph";
import { useTaskAssistant } from "./taskAssistant";
import { useChat } from "./chat";
import { useChatMemories } from "./chatMemories";
import { useScratchpad } from "./scratchpad";
import { useModelCatalog } from "./modelCatalog";
import { useAppBoot } from "./appBoot";
import { resetTaskLaunchInFlight } from "./taskLaunch";
import type { StoreApi } from "zustand";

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
  /** `describeIpcError(err)` for the last failed switch or fetch, or `null`. */
  error: string | null;

  /** Re-read the active target and the discoverable list from Rust. */
  hydrate: () => Promise<void>;
  /** Connect to a paired target, then reset every target-scoped store. */
  switchToRemote: (target: RemoteTargetSummary) => Promise<void>;
  /** Disconnect back to Local, then reset every target-scoped store. */
  switchToLocal: () => Promise<void>;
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
 *  5. `useSessions.refreshTaskNumbers()` and `useModelCatalog.loadModels()`
 *     are fire-and-forget: a late arrival paints a badge or a catalog a tick
 *     later, and neither has an ordering constraint against the boot trio.
 */
async function resetTargetScopedStores(): Promise<void> {
  resetTaskLaunchInFlight();
  raiseReadyFence();
  for (const store of TARGET_SCOPED_STORES) {
    store.setState(store.getInitialState(), true);
  }
  await useAppBoot.getState().retryBoot();
  void useSessions.getState().refreshTaskNumbers();
  void useModelCatalog.getState().loadModels();
}

/** Map the Rust `ActiveTargetInfo` onto the store's discriminated union. */
function activeTargetFromInfo(info: {
  isRemote: boolean;
  target: RemoteTargetSummary | null;
}): ActiveTarget {
  if (info.isRemote && info.target !== null) {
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
  error: null,

  hydrate: async () => {
    try {
      const [info, list] = await Promise.all([
        remoteGetActiveTarget(),
        remoteListTargets(),
      ]);
      set({
        activeTarget: activeTargetFromInfo(info),
        targets: list.targets,
        error: null,
      });
    } catch (err) {
      set({ error: describeIpcError(err) });
    }
  },

  switchToRemote: async (target) => {
    if (get().switching) return;
    set({ switching: true, error: null });
    try {
      // The preferred LAN candidate: the first address the summary carries.
      // Rust re-resolves the full ordered candidate list itself, so an empty
      // `lanAddrs` is passed as an empty string and the dial still runs.
      const lanAddr = target.lanAddrs[0] ?? "";
      await remoteConnect(target.deviceId, lanAddr);
      await resetTargetScopedStores();
      set({
        activeTarget: {
          kind: "remote",
          deviceId: target.deviceId,
          name: target.name,
        },
        switching: false,
        error: null,
      });
    } catch (err) {
      set({ switching: false, error: describeIpcError(err) });
    }
  },

  switchToLocal: async () => {
    if (get().switching) return;
    set({ switching: true, error: null });
    try {
      await remoteDisconnect();
      await resetTargetScopedStores();
      set({
        activeTarget: { kind: "local" },
        switching: false,
        error: null,
      });
    } catch (err) {
      set({ switching: false, error: describeIpcError(err) });
    }
  },
}));
