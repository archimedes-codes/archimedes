import type { AppView } from "../lib/appView";
import { useNavigationMemory } from "./navigationMemory";
import { useRemoteTarget } from "./remoteTarget";
import { useSessions } from "./sessions";

/** Views backed by this installation's local database, not the active target. */
export function viewAvailableForTarget(
  view: AppView,
  isRemoteTarget: boolean,
): boolean {
  return (
    !isRemoteTarget ||
    (view !== "board" && view !== "workflows" && view !== "scratchpad")
  );
}

/** Clamp a remembered view to the workspace when the current target cannot show it. */
export function viewForTarget(
  view: AppView,
  isRemoteTarget: boolean,
): AppView {
  return viewAvailableForTarget(view, isRemoteTarget) ? view : "workspace";
}

/** Restore the view saved before Settings, clamped for the active target. */
export function viewAfterSettings(): AppView {
  const isRemoteTarget =
    useRemoteTarget.getState().activeTarget.kind === "remote";
  return viewForTarget(
    useNavigationMemory.getState().viewBeforeSettings,
    isRemoteTarget,
  );
}

/**
 * Start a normal Session through the target-backed store command.
 *
 * Local keeps the Scratchpad view; Remote must call `startSession`, whose Rust
 * command proxies to the target. Opening `ScratchpadWorkspace` on Remote would
 * call the refused local-only `scratchpad_ensure_session` command instead.
 */
export function startNewSession(onOpenScratchpad: () => void): void {
  if (
    useRemoteTarget.getState().activeTarget.kind === "remote" ||
    !useSessions.getState().activeSpacePath
  ) {
    void useSessions.getState().startSessionInActiveSpace();
    return;
  }
  onOpenScratchpad();
}
