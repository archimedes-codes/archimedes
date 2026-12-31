import { create } from "zustand";
import {
  listSessions,
  listSpaces,
  sessionRecency,
} from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import { useInteractive } from "./interactive";
import { clearPendingLiveHistory, markLiveSessionNeedsHistory } from "./sessionHistory";
import { useSessions } from "./sessions";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "./targetGeneration";

// A boot read can outlive the target it was started for. The generation is
// module-scoped deliberately: resetting the Zustand store cannot reach it, and
// a late response must not write sessions after a target reset.
let bootGeneration = 0;
interface BootRun {
  generation: number;
  targetGeneration: number;
  promise: Promise<boolean | null>;
  pending: boolean;
  autoOpen: boolean;
}
let bootInFlight: BootRun | null = null;

function supersededBootResult(
  generation: number,
  targetGeneration: number,
): Promise<boolean | null> | null {
  if (!isCurrentTargetGeneration(targetGeneration)) return null;
  const latest = bootInFlight;
  if (
    latest !== null &&
    latest.targetGeneration === targetGeneration &&
    latest.generation !== generation
  ) {
    return latest.promise;
  }
  return null;
}

/** Invalidate every boot read that started before this call. */
export function invalidateAppBoot(): void {
  bootGeneration += 1;
  bootInFlight = null;
  clearPendingLiveHistory();
}

/**
 * THE BOOT FETCH, AND THE ONE FIELD THAT SAYS WHEN IT FAILED.
 *
 * WHY THIS IS A STORE OF ITS OWN and not a field on `useSessions`. `sessions.ts`
 * is 1,370 code lines against a 1,370 ledger entry — zero headroom, so every line
 * added there reddens `scripts/check-file-size.sh` and has to be argued for in a
 * PR body. It is also the wrong home on the merits: `useSessions` holds the
 * SESSIONS, and "the boot read failed" is a fact about the read, not about a
 * session. `appMode.ts` is the in-repo precedent for a small app store with its
 * helpers beside its `create`, and this file follows it.
 *
 * WHY `error` IS `string | null` and not a `Record`. A `Record` field on
 * `SessionsState` would have to be added to `SESSION_KEYED_FIELDS`, whose
 * docblock warns that omission "fails the type-level completeness pin in
 * `src/store/sessions.test.ts` (`pnpm build`, not merely a runtime test)". A
 * `string | null` on its own store avoids the whole mechanism, and a boot failure
 * has no per-key shape to key by anyway.
 *
 * WHY THE MESSAGE IS `describeIpcError(err)` VERBATIM. That function is total
 * (never throws, never returns `[object Object]`), it is what every other
 * `catch`-that-shows-a-rejection in this repo calls, and its header forbids
 * building prose from `kind`, translating it, or pattern-matching its values — so
 * this file wraps it in nothing. `sessions.ts:35` imports the same function for
 * the same reason; `tasks.ts` writes `set({ error: describeIpcError(err) })` at
 * ~19 sites on the same rule.
 *
 * THE BARREL ONLY (ADR 0074). Every IPC name arrives through `../lib/tauri` — a
 * direct `lib/tauri/commands/sessions` import bypasses the `vi.mock("../lib/tauri")`
 * seam every test here stands on, and `tauriBarrel.test.ts` / `tauriBoundary.test.ts`
 * redden on it. **`pnpm build` will NOT catch that** — a bypass is a runtime
 * failure, not a type one — which is why it is stated as a rule and not left to
 * the compiler.
 *
 * WHY THE THREE FETCHES LIVE HERE rather than at the call site. `App.tsx` has the
 * headroom to keep them (696 code lines against an 800 gate, unledgered), but a
 * retry that lives in a component can only be driven by mounting that component —
 * and `App` mounts the entire window. The fetch and the rule that governs it
 * belong in one file; `tasks.ts` makes the same argument for the board read.
 */
export interface AppBootState {
  /**
   * `describeIpcError(err)` for the boot fetch's rejection, or `null` when it has
   * not failed.
   *
   * `null` is the INITIAL value and that is load-bearing, not a formality:
   * `SpacesList` gates its "loaded but empty" arm on this field, and its rail pin
   * (`SpacesList.test.tsx`'s "the empty-state sentence sits on the SAME rail")
   * sets `useSessions.setState({ spaces: [] })` with no boot error and asserts
   * `No spaces yet.` still renders. A different initial value reddens that, and
   * every genuinely-empty first run in the app with it.
   */
  error: string | null;
  /** The boot fetch's own retry entry point. Idempotent, and the ONLY way the
   *  trio is re-read.
   *
   *  Resolves `true` when the trio landed and `false` when a read was captured in
   *  `error` — and it NEVER rejects. Both halves are load-bearing, and the pair is
   *  the point: capturing the rejection is what keeps an `await` inside a mount
   *  `useEffect` from becoming an unhandled rejection, but it also means a
   *  caller cannot tell the two outcomes apart from the promise's own behaviour.
   *  `.then(onOk, onErr)` looks like it can and is not — an `async` function that
   *  caught everything always resolves, so `onErr` is unreachable. `App.tsx` was
   *  written against that shape, wrote `bootSpacesLoaded = true` after a FAILED
   *  boot, and let the first-run onboarding gate read an unread Space list as "a
   *  fresh install". **The resolved boolean is the outcome; `error` is the message.**
   *
   * Concurrent callers for the same target share an in-flight read by default.
   * Pass `force = true` for an explicit retry or a recovery that needs a fresh
   * snapshot after the shared read settles. `autoOpen: false` lets received-session
   * recovery own the session navigation and its single history reload.
   */
  retryBoot: (
    force?: boolean,
    options?: { autoOpen?: boolean },
  ) => Promise<boolean | null>;
}

export const useAppBoot = create<AppBootState>((set) => ({
  error: null,

  retryBoot: (
    force = false,
    options?: { autoOpen?: boolean },
  ): Promise<boolean | null> => {
    const targetGeneration = currentTargetGeneration();
    const requestedAutoOpen = options?.autoOpen !== false;
    const previousRun = bootInFlight;
    const preserveNoAutoOpen =
      previousRun?.pending === true &&
      previousRun.targetGeneration === targetGeneration &&
      previousRun.generation === bootGeneration &&
      !previousRun.autoOpen;
    const autoOpen = requestedAutoOpen && !preserveNoAutoOpen;
    if (
      !force &&
      bootInFlight !== null &&
      bootInFlight.pending &&
      bootInFlight.targetGeneration === targetGeneration &&
      bootInFlight.generation === bootGeneration
    ) {
      bootInFlight.autoOpen = bootInFlight.autoOpen && autoOpen;
      return bootInFlight.promise;
    }
    const generation = ++bootGeneration;
    const currentRun: BootRun = {
      generation,
      targetGeneration,
      promise: Promise.resolve(null),
      pending: true,
      autoOpen,
    };
    const run = async (): Promise<boolean | null> => {
    // Cleared at the TOP of every run, not only on success, and that is the
    // reason this is not `set({ error: null })` in the success path alone: a
    // second failure with the SAME message would otherwise leave the store
    // unchanged and the banner already on screen would look like it had stopped
    // working. `NewSessionErrorBanner`'s field is cleared by the same per-run
    // reset for the same reason.
    set({ error: null });
    try {
      // `Promise.all`, and deliberately NOT `Promise.allSettled`: a half-populated
      // store rendered as if boot had succeeded is the same class of lie as
      // `No spaces yet.` over a database that has Spaces in it. One rejection
      // therefore costs the other two arms' results as well, and the store is left
      // honestly unpopulated for the error arm to describe.
      const [rows, spaces, recency] = await Promise.all([
        listSessions(true),
        listSpaces(),
        sessionRecency(),
      ]);
      // A switch may have reset the stores while these reads were in flight.
      // Do not let that older target's response reseed the new target.
      if (
        generation !== bootGeneration ||
        !isCurrentTargetGeneration(targetGeneration)
      ) {
        return supersededBootResult(generation, targetGeneration);
      }
      // Hydrate any sessions that are ALREADY live on the target host (e.g. when
      // connecting to a remote Archimedes instance with active/running sessions)
      // BEFORE `setHistorySessions` runs `splitStoredRows`. Deliberately leave
      // `messages[id]` unset so `openSession` loads persisted history on open and
      // merges any live SSE frames instead of rendering a blank pane.
      const liveRows = rows.filter((r) => r.isLive === true);
      if (liveRows.length > 0) {
        useSessions.setState((state) => {
          const existingIds = new Set(state.sessions.map((s) => s.sessionId));
          const added = liveRows.filter((r) => !existingIds.has(r.sessionId));
          const inTurn = { ...state.inTurn };
          const configOptions = { ...state.configOptions };
          const contextUsage = { ...state.contextUsage };
          for (const row of liveRows) {
            if (row.inTurn) inTurn[row.sessionId] = true;
            if (row.configOptions) configOptions[row.sessionId] = row.configOptions;
            if (row.contextUsage) contextUsage[row.sessionId] = row.contextUsage;
          }
          return {
            sessions: added.length > 0 ? [...state.sessions, ...added] : state.sessions,
            inTurn,
            configOptions,
            contextUsage,
          };
        });
        const interactive = useInteractive.getState();
        for (const row of liveRows) {
          markLiveSessionNeedsHistory(row.sessionId);
          if (row.inTurn) {
            interactive.applyState(row.sessionId, { state: "working" });
          }
          if (row.costUsd != null) {
            interactive.seedCostFromRow(row.sessionId, row.costUsd);
          }
        }
      }
      // BEFORE setSpaces: setSpaces runs autoSelectActive, which decides the
      // Landing Session from these maps (ADR 0075). The three calls above have
      // already settled, so this ordering costs nothing and is the whole
      // contract — a swap lands boot on the map-less fallback. ONE call fills
      // BOTH the recency map and the order map: the order number rides this
      // payload precisely so boot costs no fourth IPC round-trip.
      useSessions.getState().setHistorySessions(rows);
      // Preserve sticky archived membership for any row that is BOTH live and
      // archived on the host (matching `resumeSession`'s sticky invariant).
      const liveArchived = liveRows.filter((r) => r.archived);
      if (liveArchived.length > 0) {
        useSessions.setState((state) => {
          const seen = new Set(state.archivedSessions.map((s) => s.sessionId));
          const extra = liveArchived.filter((r) => !seen.has(r.sessionId));
          return extra.length > 0
            ? { archivedSessions: [...state.archivedSessions, ...extra] }
            : state;
        });
      }
      useSessions.getState().setSessionRecency(recency);
      useSessions.getState().setSpaces(spaces, { autoOpen: currentRun.autoOpen });
      // The outcome, on the success path only. `true` here and `false` in the
      // `catch` below is the ENTIRE contract — see `retryBoot`'s own docblock for
      // why a resolved value and not a rejection carries it.
      return true;
    } catch (err) {
      // A superseded read has no business publishing an error for the new
      // target either; its caller may already have replaced that target.
      if (
        generation !== bootGeneration ||
        !isCurrentTargetGeneration(targetGeneration)
      ) {
        return supersededBootResult(generation, targetGeneration);
      }
      // Captured, never rethrown — the `sessions.ts` command-failure pattern and
      // `tasks.ts`'s board read both do this: an action that throws out of a mount
      // `useEffect` produces an unhandled rejection instead of an error line. The
      // four store writes above stay UN-RUN, which is what makes the store's
      // emptiness agree with the sentence on screen.
      console.error("failed to load stored sessions/spaces/recency", err);
      set({ error: describeIpcError(err) });
      return false;
    }
    };
    const promise = run();
    currentRun.promise = promise;
    bootInFlight = currentRun;
    const settle = () => {
      if (bootInFlight?.promise === promise) bootInFlight.pending = false;
    };
    void promise.then(settle, settle);
    return promise;
  },
}));