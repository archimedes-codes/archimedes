import { RefreshCw } from "lucide-react";
import { useAppBoot } from "../store/appBoot";
import { IpcErrorLine } from "./IpcErrorLine";
import { Button } from "./ui/button";

/**
 * WHY THE BOOT FAILURE HAS A SURFACE OF ITS OWN.
 *
 * Before this, `App`'s boot `useEffect` ended in
 * `.catch((err) => console.error(…))`, so a rejected `listSessions` / `listSpaces`
 * / `sessionRecency` produced three consequences and no message: the four store
 * writes never ran (`Promise.all` is all-or-nothing, and two arms that resolved
 * perfectly well were discarded), `SpacesList` rendered its EMPTY arm over a
 * database that had Spaces in it (`No spaces yet. Open a folder to get started.`
 * — an expression with no loading and no error term in it), and the first-run
 * onboarding effect never fired because `bootSpacesLoaded` stayed `false`.
 *
 * `TasksBoard.tsx` already draws the distinction this closes: an `IpcErrorLine`
 * above, and a third arm beside the empty one that refuses to claim emptiness
 * ("Loaded-but-empty is NOT the same state as never-loaded"). This banner is the
 * first half of that shape at app level, and the sidebar's own arm is the second.
 *
 * WHY IT MOUNTS AT `App`'S ROOT and not inside `SpacesList`. `App.tsx` carries
 * that argument already, at the `<NewSessionErrorBanner />` site: the surface that
 * used to be the ONLY reader of `newSessionError` unmounted on the Settings page,
 * so a chord that works there could fail there in total silence. Boot is worse —
 * the failure is present in EVERY view, and a banner inside the sidebar would be
 * the one surface that can be swapped out from under it (`SettingsSidebar` replaces
 * `SpacesList` inside `LeftSidebarShell`). A strip in the column, not inside the
 * content row, so it spans the window instead of squeezing a pane.
 *
 * THE RETRY IS NOT OPTIONAL. A lockout is the failure this whole change exists to
 * remove, and an error line with no way out is a smaller lockout: the sidebar would
 * be empty, onboarding would never fire, and the only recovery would be to quit and
 * relaunch.
 *
 * `onRetry` IS A PROP WITH A DEFAULT, and the default is the store's own
 * `retryBoot` — a retry that only hid the sentence would leave the store
 * unpopulated and the sidebar still lying by omission, so the fallback calls the
 * action rather than a local `set({ error: null })`.
 *
 * WHY `App` PASSES ITS OWN, which is a measurement rather than a preference. The
 * store action owns the FETCH and its own failure, but `App` owns the local flag
 * that gates first-run onboarding, and a store action cannot raise another
 * component's state — so wiring the button to the action alone would leave a
 * successful retry populating the store while onboarding stayed disarmed. The
 * obvious alternative, an effect in `App` keyed on `useAppBoot.error`, MEASURED
 * 11,157 boot round trips (three IPC commands each) from ONE mount before it was
 * killed: `retryBoot` clears `error` and writes a message back across two tasks, so
 * the store publishes an intermediate value and the effect re-arms itself. `App`
 * raises a nonce instead, which no run can re-trigger.
 *
 * NO `{error && …}` GUARD HERE, because `IpcErrorLine` returns `null` for a falsy
 * error itself (its own header: "no error → no element at all, which also keeps
 * every site's `{error && …}` guard meaningful rather than doubled"). The retry
 * button rides the same store field, so the whole strip is absent while boot is
 * healthy and a launch that resolves gains no permanent element.
 */
export default function BootErrorBanner({
  onRetry = () => void useAppBoot.getState().retryBoot(true),
}: {
  /** Re-run the boot fetch. Defaults to the store's own `retryBoot`; `App` passes
   *  one that ALSO re-arms its mount effect. */
  onRetry?: () => void;
} = {}) {
  const error = useAppBoot((s) => s.error);
  if (error === null) return null;
  return (
    <div
      data-testid="boot-error"
      className="mx-2 my-1 flex shrink-0 items-start gap-3 rounded-lg border border-destructive/40 bg-destructive/10 px-3 py-2"
    >
      {/* The `role="alert"` — the reason is ANNOUNCED, not only painted, which is
          the whole point of `IpcErrorLine`. The message is `describeIpcError`'s
          string verbatim, so this adds no prose of its own to translate. */}
      <IpcErrorLine error={error} className="min-w-0 flex-1" as="p" />
      <Button
        type="button"
        variant="ghost"
        size="icon-sm"
        data-testid="boot-retry"
        aria-label="Retry loading sessions and spaces"
        title="Retry"
        onClick={onRetry}
      >
        <RefreshCw className="size-3.5" />
      </Button>
    </div>
  );
}