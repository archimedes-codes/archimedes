import { useEffect, useRef, useSyncExternalStore } from "react";
import { boardWriteTick, subscribeBoardWrite } from "../store/boardWriteSignal";
import { type SessionsState, useSessions } from "../store/sessions";
import { useTasks } from "../store/tasks";
import { useWorkflowGraph } from "../store/workflowGraph";
import { useRemoteTarget } from "../store/remoteTarget";
import { listenLeverSyncApplied } from "../lib/tauri";

/**
 * Re-read the **Task board** when this Space goes **stale** — the repaint gap §2 item 3
 * of `docs/features/task-board-known-gaps.md` records ("a card the model writes is
 * invisible until the board is remounted").
 *
 * ## Two triggers, one read
 *
 * Alongside the frontend signals below, `lever-sync-applied` reports corpus writes
 * from background and manual Lever syncs. The board-write tick and turn settle still
 * cover local edits; the sync event covers changes another device pulled into SQLite.
 * The two local triggers are:
 *
 *  1. **The board-write tick** (`store/boardWriteSignal`) — raised from the batched
 *     `session-update` seam when a board verb's TERMINAL frame lands, so a card the
 *     model just created repaints MID-TURN instead of waiting for the turn. This is
 *     the trigger that made the settle a COUNT (see below): with a mid-turn signal,
 *     "the burst is over" is no longer the only moment worth reading at, so there is
 *     nothing left to protect by holding out for zero.
 *  2. **The settle of a turn** — the FALL of the in-turn count, which catches every
 *     stale-board cause the tick cannot see: a write made by a tool the recogniser
 *     does not know, a write whose terminal frame never arrived (the batch was
 *     dropped, per `lib/batchSessionUpdates`), and the whole close/crash path.
 *
 * Both go through ONE per-Space debounce, so the extra trigger costs no extra reads
 * in the common case: a mid-turn raise and a settle inside the same beat coalesce
 * into one `get_board` (`a mid-turn raise and a settle inside one beat cause ONE
 * read` in `TasksBoardAutoRefresh.test.tsx`).
 *
 * ### Why the settle is listened to rather than an event
 *
 *  - **`agent_settled` is the engine's settle frame and the desktop deliberately does
 *    not forward it.** `router.rs`'s `WorkerInboundEvent::Event` arm states it:
 *    *"Internal bookkeeping ONLY (NOT the `TauriSink` — forwarding would
 *    DOUBLE-DELIVER every `session-update` the loop emits both as an `RpcEvent` and
 *    as a `session-update` `SinkFrame`)"*. So no renderer event carries a settle, and
 *    `AcpSessionUpdate` has no settle discriminant either.
 *  - **`session-closed` is too rare.** It fires when the WORKER exits (a pause, a
 *    close, a crash), not per turn — a long-lived Session would never repaint a board.
 *  - **`inTurn`'s falling edge is the renderer's OWN settle, and it provably fires.**
 *    `sendPrompt` resolves on `agent_settled` (the router's `resolve_turn`), and every
 *    dispatch path calls `turnCompleted` on the far side of that await —
 *    `useChatPromptDispatch`, `usePromptQueueFlusher`, `store/taskLaunch` — which
 *    writes `inTurn[sessionId] = false`. `store/taskLaunch`'s header names it:
 *    *"`turnCompleted` is the ONLY frontend path that clears `inTurn`"*.
 *    `handleSessionClosed` clears the same flag through the close contract's spread, so
 *    a close or a crash is a fall too — correct, since a dead Worker ended the turn and
 *    any card it wrote should show. It is the renderer's own settle, but it is no
 *    longer the ONLY thing this hook reads on: the tick above is the other.
 *
 * So the flag is read rather than an event listened for, and that is also why the hook
 * watches the FLAG and not the `turnCompleted` action: the action is not the only
 * writer, and a hook bound to one writer would miss the closes.
 *
 * ## Why ONE edge over ALL sessions, and why the hook lives on the surface
 *
 * A board shows one Space's cards, and a card's links can point at any Session, so the
 * question "did any turn just end?" is about the whole `inTurn` map, not one Session —
 * unlike `useSessionIdleEdge`, which is deliberately visible-Session-only because a
 * **Flush** must expand Mentions against the ACTIVE Session's Space. This hook has no
 * such constraint: a board re-read is per-SPACE and takes no Session at all, so a
 * background Session's settle is exactly as relevant as the visible one's.
 *
 * It is mounted by the surfaces that SHOW a board (`TasksBoard`, `WorkflowsCanvas`) and
 * not by `App`. That is a cost decision with a real reason behind it: `get_board` is not
 * a pure read — ADR 0090's lazy seed WRITES stage rows: the `DEFAULT_STAGES` defaults
 * for a Space that has none, plus ADR 0124's Archive fixture, which
 * `seed_archive_stage` inserts on EVERY board read and not only the first — so a hook at
 * `App` level would turn every prompt in the app into a stage-seeding write. Mounted on
 * the surface, an unmounted board fires nothing, and the
 * next mount reads fresh anyway. The tick costs the same way: `raiseBoardWrite` returns
 * immediately when nobody is subscribed, so a board that is closed does zero tick work
 * either.
 *
 * ## The debounce, and why it is per-Space
 *
 * A settling turn must not fire N board reads, and a batch is the NORMAL case rather
 * than the pathological one: the auto-advance chain (`store/workflowChain`) launches a
 * Session per Stage, and the queue flusher can settle several Sessions inside one beat.
 * The timer is keyed on the Space so a Space switch cannot leave a pending read aimed at
 * the Space the user just left. Nothing else catches that read: `readBoard` bumps the
 * store's `loadEpoch` at ENTRY, so a refresh dispatched AFTER the new Space's mount read
 * holds the NEWER ticket and PAINTS — the epoch drops a read only when a LATER-STARTING
 * read supersedes it, not the other way round. This cancel is therefore the ONLY net on
 * a stale-Space refresh, not the cheap half of a two-net pair.
 *
 * ## Why the SILENT read
 *
 * `refresh` and not `load`: rows are already on screen, and `load` writes `loading`.
 * Both consumers happen to gate on `columns === undefined && loading` today, so the loud
 * path would not blank the board THIS commit — but a background refresh that depends on
 * a render decision three files away is one skeleton away from flashing the board on
 * every turn. `refresh` never writes the flag; see its declaration in `store/tasks`.
 */

/** How long to hold a board re-read after the last sign of staleness, in ms.
 *
 *  Long enough to swallow a batch (the auto-advance chain and the prompt-queue flusher
 *  both settle several Sessions inside a few frames, and a single `create_task` can
 *  raise the tick on the same beat), short enough that a card the model wrote feels
 *  like it arrived rather than appeared on the next visit — which is the whole point of
 *  the gap. Deliberately NOT a "refresh interval": there is no polling here, one timer
 *  per burst and then silence. */
const BOARD_AUTO_REFRESH_DEBOUNCE_MS = 350;

/** How many Sessions are in-turn, right now — the value TRIGGER 2 does edge detection
 *  on. A named module-scope `const` and not an inline arrow at the call site: zustand v5
 *  wraps `getSnapshot` in `useCallback([api, selector])`, so a fresh arrow per render
 *  hands `useSyncExternalStore` a NEW snapshot function every render, which re-arms the
 *  store-consistency passive effect for nothing (an extra O(|inTurn|) walk per board
 *  render — no render storm, the value is a primitive, but no reason to pay it either).
 *  The same stable-identity rule the header states for `subscribeBoardWrite`.
 *
 *  A COUNT looped over the map rather than `Object.keys(...).length`: a key whose value
 *  is `false` is not in turn, and a DELETE (what `handleSessionClosed` writes) lowers
 *  the count, so a close is still a settle. */
const selectInTurnCount = (state: SessionsState): number => {
  let n = 0;
  for (const sessionId in state.inTurn) {
    if (state.inTurn[sessionId]) n += 1;
  }
  return n;
};

/** A board surface re-reads its Space's board when a board write lands in it or when a
 *  burst of turns settles — whichever news arrives first, once per beat either way. */
export function useTaskBoardAutoRefresh(spacePath: string | null): void {
  const isRemoteTarget = useRemoteTarget((s) => s.activeTarget.kind === "remote");
  // TRIGGER 1 — the mid-turn tick. `useSyncExternalStore` over the module-scope signal
  // in `store/boardWriteSignal` (the in-house shape is
  // `settings/UpdateSection.tsx`, three such reads over one module signal). The
  // snapshot is a per-Space `number`, so it is a PRIMITIVE: a snapshot returning a
  // fresh reference makes React re-render forever (the rule `useActiveSpaceCwd.ts` and
  // `lib/sessionLookup.ts` both record), and `subscribeBoardWrite` is a module
  // function, so its identity is stable across renders — which the same rule requires.
  const tick = useSyncExternalStore(
    subscribeBoardWrite,
    () => boardWriteTick(spacePath),
    () => boardWriteTick(spacePath),
  );

  // TRIGGER 2 — the settle, as a COUNT of in-turn Sessions rather than a boolean.
  // ONE subscription to the map the settle writes, through a selector that returns a
  // PRIMITIVE (the same forever-render rule as above).
  //
  // A COUNT and the edge is ANY DECREASE, not the fall of the whole map. The header
  // used to argue a 2→1 fall need not fire because "the debounce would collapse a
  // 2→1→0 into one read anyway" — that argument is REJECTED, and the rejection is
  // written down here rather than deleted: it only holds when the LAST fall arrives,
  // and it does not always arrive. A Session that parks on a permission request, or a
  // batch whose second turn outlives the first by minutes, leaves the board showing a
  // world from before the first turn's writes for as long as that Session runs. One of
  // two open turns ending IS news for the board. A RISE still fires nothing (a turn
  // START has written nothing yet), and a key DELETE — what `handleSessionClosed` does
  // to `inTurn` — lowers the count, so a close is still a settle.
  const inTurnCount = useSessions(selectInTurnCount);

  // The previous render's count. A REF and not state — this is edge detection, and a
  // second render for the sake of remembering is a re-render that buys nothing.
  const wasInTurnCount = useRef(inTurnCount);

  // The LAST Space the tick effect below ran for, and the tick it saw there. Two refs'
  // worth of state a `useEffect` cannot otherwise have: an effect cannot see the
  // PREVIOUS render's `spacePath`, and without it a Space switch cannot be told apart
  // from a tick moving. See the effect for why that distinction is load-bearing.
  const spaceRef = useRef<string | null>(null);
  const lastTickRef = useRef(0);

  // The Space the pending timer is aimed at, so a Space switch can cancel it. A ref
  // because a change here must not re-run the effect below (the effect's subject is
  // `inTurnCount` and `spacePath`, and a timer id in the dep array would reschedule the
  // debounce on every unrelated re-render).
  const timer = useRef<{
    id: ReturnType<typeof setTimeout>;
    space: string;
  } | null>(null);

  // THE ONE DEBOUNCE BOTH TRIGGERS GO THROUGH. Both paths mean the same thing — "this
  // Space is stale" — and the cost argument for adding the tick at all is that they
  // share this timer: a raise and a settle inside one beat are ONE `get_board`, not
  // two. There is deliberately no second timer.
  const scheduleRefresh = (space: string) => {
    if (timer.current !== null) clearTimeout(timer.current.id);
    const id = setTimeout(() => {
      timer.current = null;
      // Read through `getState()` rather than a subscribed action: zustand keeps an
      // action's identity for the store's life, so subscribing here would re-render the
      // board on every store write for a function the timer could resolve itself.
      void useTasks.getState().refresh(space);
    }, BOARD_AUTO_REFRESH_DEBOUNCE_MS);
    timer.current = { id, space };
  };

  useEffect(() => {
    const was = wasInTurnCount.current;
    wasInTurnCount.current = inTurnCount;
    // ONLY A FALL. A rise is a turn STARTING: nothing has been written yet, and a read
    // on the rise would fire on every prompt the user sends before the model has had a
    // chance to call a tool. A level (no turn anywhere, or the same number everywhere)
    // is not an edge either.
    if (inTurnCount >= was) return;

    const space = spacePath;
    // No Space selected, no board, no read. A background Session's settle must not
    // fire a `get_board` for a Space nobody has chosen.
    if (space === null) return;

    scheduleRefresh(space);
  }, [inTurnCount, spacePath]);

  useEffect(() => {
    // THE LOAD-BEARING GUARD, and it is this first branch, not the bail below. A Space
    // change is NOT a tick: seed both refs with what is in front of us and read
    // nothing — the return to A fires nothing because THIS branch returns, not because
    // any tick comparison came out equal. The seed VALUE is still the CURRENT tick and
    // not `0`, but the reason is LATENT, not a today-symptom: the dep array is
    // `[tick, spacePath]` and this branch returns unconditionally on a Space change, so
    // the return-to-A leg never compares the seed at all and a `0` seed keeps every case
    // in `TasksBoardAutoRefresh.test.tsx` green — the note on `RETURNING to a Space whose
    // tick is > 0 adds no tick read` records that measurement and will not be restated
    // here. What a `0` seed does cost is today's StrictMode double mount: the SECOND
    // invocation of this effect falls through to the `tick !== lastTickRef.current`
    // comparison below and schedules a FIRST read for a tick that PREDATES the mount;
    // without StrictMode it fires nothing. And it turns into a real bug the moment the
    // dep array or this early-return shape changes, which is why the seed stays the live
    // tick.
    if (spaceRef.current !== spacePath) {
      spaceRef.current = spacePath;
      lastTickRef.current = tick;
      return;
    }
    // A Space that has never been raised has nothing to report, and this also stops
    // the very first comparison (ref seeded at `0`, tick `0`) from reading as a change.
    // It is NOT the Space-switch protection — the branch above is, and a test that
    // claims otherwise is vacuous.
    if (tick === 0) return;
    // Load-bearing ONLY under React StrictMode. `main.tsx` ships the tree inside
    // `<StrictMode>`, which double-invokes effects on mount, and without this guard the
    // second invocation would schedule a FIRST read for a tick that PREDATES this mount
    // whenever the tick is already > 0 when the surface mounts — a raise that happened
    // before the board existed, or one from a previous visit to this Space. StrictMode
    // double-invokes on MOUNT only, so a raise heard while mounted is not followed by a
    // re-invocation and this is the only window the guard closes. Outside StrictMode it
    // changes nothing — removing it leaves every hook-side test green, because RTL's
    // `reactStrictMode` option defaults to `false` while the shipped app does not — so
    // do NOT "simplify" it away on the strength of the suite: the production tree is the
    // environment that needs it.
    if (tick === lastTickRef.current) return;
    lastTickRef.current = tick;

    const space = spacePath;
    if (space === null) return;

    scheduleRefresh(space);
  }, [tick, spacePath]);

  // The Space changed: a read still pending for the PREVIOUS Space is aimed at a board
  // the user is no longer looking at. The store's epoch does NOT catch it — `readBoard`
  // bumps `loadEpoch` at ENTRY, so a refresh dispatched after the new Space's mount read
  // holds the newest ticket and paints; the epoch only drops a read that a LATER-STARTING
  // read supersedes. This cancel is therefore the load-bearing net for a stale-Space
  // refresh, and the mount read of the new Space is a separate, already-in-flight read.
  useEffect(() => {
    const pending = timer.current;
    if (pending !== null && pending.space !== spacePath) {
      clearTimeout(pending.id);
      timer.current = null;
    }
  }, [spacePath]);

  useEffect(() => {
    if (spacePath === null || isRemoteTarget) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const subscription = listenLeverSyncApplied((payload) => {
      if (disposed || useRemoteTarget.getState().activeTarget.kind === "remote") return;
      if (payload.spacePaths.length > 0 && !payload.spacePaths.includes(spacePath)) return;
      if (payload.tasks || payload.workflows) {
        void useTasks.getState().refresh(spacePath).catch(() => undefined);
      }
      if (payload.workflows) {
        void useWorkflowGraph.getState().load(spacePath).catch(() => undefined);
      }
    });
    void Promise.resolve(subscription)
      .then((cleanup) => {
        const dispose = cleanup ?? (() => undefined);
        if (disposed) dispose();
        else unlisten = dispose;
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [spacePath, isRemoteTarget]);

  // Unmount: no read for a surface nobody is looking at. This is the line that keeps
  // the feature from becoming background polling — an app whose board is closed fires
  // ZERO board reads, however many turns settle.
  useEffect(
    () => () => {
      if (timer.current !== null) clearTimeout(timer.current.id);
      timer.current = null;
    },
    [],
  );
}
