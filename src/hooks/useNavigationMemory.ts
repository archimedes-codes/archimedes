import { useEffect, useRef, type Dispatch, type SetStateAction } from "react";
import type { AppView } from "../lib/appView";
import { useNavigationMemory } from "../store/navigationMemory";
import { useSessions } from "../store/sessions";
import { startNewSession, viewForTarget } from "../store/targetNavigation";

export interface UseNavigationMemorySyncArgs {
  view: AppView;
  setView: Dispatch<SetStateAction<AppView>>;
  isRemoteTarget: boolean;
}

/**
 * Keeps per-Space view memory synchronized with `App`'s local `view` state:
 * - records each Space's last non-settings view (`workspace` / `board` /
 *   `workflows` / `scratchpad`) and `viewBeforeSettings`;
 * - restores the destination Space's remembered view whenever `selectSpace`
 *   switches Spaces (clamping local-only views to `workspace` on Remote);
 * - switches `workspace` → `scratchpad` (New Session) when archiving the last
 *   non-archived session in the active Space so Archived never pops open.
 */
export function useNavigationMemorySync({
  view,
  setView,
  isRemoteTarget,
}: UseNavigationMemorySyncArgs): void {
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const spaceSwitchRequest = useNavigationMemory((s) => s.spaceSwitchRequest);
  const openScratchpadNonce = useNavigationMemory((s) => s.openScratchpadNonce);

  const lastSwitchNonceRef = useRef(spaceSwitchRequest?.nonce ?? 0);
  const lastScratchpadNonceRef = useRef(openScratchpadNonce);

  useEffect(() => {
    const nav = useNavigationMemory.getState();

    // Handle a Space-tab switch BEFORE recording `view` so the outgoing Space's
    // view is never stamped onto the destination Space.
    if (
      spaceSwitchRequest &&
      spaceSwitchRequest.nonce !== lastSwitchNonceRef.current
    ) {
      lastSwitchNonceRef.current = spaceSwitchRequest.nonce;
      if (view !== "settings") {
        let target = viewForTarget(
          nav.bySpace[spaceSwitchRequest.spacePath]?.view ?? "workspace",
          isRemoteTarget,
        );
        if (target !== view) {
          setView(target);
        }
      }
      return;
    }

    if (view !== "settings") {
      nav.setViewBeforeSettings(view);
      if (activeSpacePath !== null) {
        nav.rememberSpaceView(activeSpacePath, view);
      }
    }
  }, [activeSpacePath, view, spaceSwitchRequest, isRemoteTarget, setView]);

  useEffect(() => {
    if (openScratchpadNonce === lastScratchpadNonceRef.current) return;
    lastScratchpadNonceRef.current = openScratchpadNonce;
    if (isRemoteTarget) {
      startNewSession(() =>
        setView((current) => (current === "workspace" ? "scratchpad" : current)),
      );
      return;
    }
    setView((current) => (current === "workspace" ? "scratchpad" : current));
  }, [openScratchpadNonce, setView, isRemoteTarget]);
}
