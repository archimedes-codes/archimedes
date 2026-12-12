import { useEffect, useMemo, useRef } from "react";
import { useSessions } from "../store/sessions";
import { useScratchpad } from "../store/scratchpad";
import { useTaskAssistant } from "../store/taskAssistant";
import { usePermissions } from "../store/permissions";
import { useInteractive } from "../store/interactive";
import { useSubagents } from "../store/subagents";
import { useUnseenFinished } from "../store/unseenFinished";
import { childGatesOf } from "./useChildGates";
import {
  anyFinishedForIds,
  hasActionNeededForIds,
  isAnyWorkingForIds,
  resolveTrafficLight,
  sessionIdsBySpaceOf,
  type TrafficLightIndicator,
} from "./trafficLight";

const EMPTY_IDS: ReadonlySet<string> = new Set();

/** WHY THE DOT AND THE REASON ARE TWO VALUES AND NOT ONE.
 *
 *  Collapsing the palette to two colours merged `"action"` and `"notification"`
 *  into a single `"attention"`, and that merge is about the FILL. The tab's
 *  `title` still has to say WHICH of the two it is — "waiting for you" and
 *  "finished" are different sentences, one of them meaning a person is blocked
 *  on an approval and the other merely reporting that a turn ended. So the
 *  reason travels beside the dot rather than through it.
 *
 *  The alternative was to keep a third indicator state, which is what this
 *  change removed: three STATES exist only to give three COLOURS something to
 *  map onto, and there are now two colours. A reason is not a colour. */
export interface SpaceTabIndicator {
  /** The dot's fill state (`trafficLight.ts`), or `null` for no dot. */
  indicator: TrafficLightIndicator | null;
  /** WHY it is `"attention"` — only meaningful when `indicator` is
   *  `"attention"`. `"waiting"` is a person blocked on an approval;
   *  `"finished"` is a turn that ended while this Space was not in view. */
  reason: "waiting" | "finished" | null;
}

/**
 * Derives a traffic-light indicator (`"attention"` blue > `"working"` green >
 * `null`) for each Space tab in `SpaceTabs` — see `trafficLight.ts` for why
 * there are two states and why attention still outranks working.
 *
 * Covers every Spaces-owned session (regular sessions, Scratchpad, and Task
 * Assistant), marks inactive Spaces as `"attention"` when a turn ends, and
 * clears the notification as soon as the user selects that Space.
 */
export function useSpaceTabIndicators(): Record<string, SpaceTabIndicator> {
  const spaces = useSessions((s) => s.spaces);
  const sessions = useSessions((s) => s.sessions);
  const inTurn = useSessions((s) => s.inTurn);
  const stopReasons = useSessions((s) => s.stopReasons);
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const scratchpads = useScratchpad((s) => s.sessionsBySpace);
  const taskAssistantActive = useTaskAssistant((s) => s.activeSessionBySpace);
  const taskAssistantSessions = useTaskAssistant((s) => s.sessionsBySpace);
  const prompts = usePermissions((s) => s.prompts);
  const requests = useInteractive((s) => s.requests);
  const subagentEntries = useSubagents((s) => s.entries);

  const unseenSpaces = useUnseenFinished((s) => s.spacesByPath);
  const markSpacesFinished = useUnseenFinished((s) => s.markSpacesFinished);
  const clearSpaceFinished = useUnseenFinished((s) => s.clearSpaceFinished);

  const idsBySpace = useMemo(
    () =>
      sessionIdsBySpaceOf(
        sessions,
        scratchpads,
        taskAssistantActive,
        taskAssistantSessions,
      ),
    [sessions, scratchpads, taskAssistantActive, taskAssistantSessions],
  );

  const childGates = useMemo(
    () => childGatesOf(subagentEntries, requests, prompts, null),
    [subagentEntries, requests, prompts],
  );

  const prevInTurnRef = useRef<Record<string, boolean>>(inTurn);

  useEffect(() => {
    const prev = prevInTurnRef.current;
    prevInTurnRef.current = inTurn;

    const finishedInactive: string[] = [];
    for (const [spacePath, ids] of idsBySpace) {
      if (spacePath === activeSpacePath) continue;
      if (anyFinishedForIds(ids, prev, inTurn, stopReasons)) {
        finishedInactive.push(spacePath);
      }
    }
    if (finishedInactive.length > 0) {
      markSpacesFinished(finishedInactive);
    }
    if (activeSpacePath) {
      clearSpaceFinished(activeSpacePath);
    }
  }, [
    activeSpacePath,
    inTurn,
    stopReasons,
    idsBySpace,
    markSpacesFinished,
    clearSpaceFinished,
  ]);

  return useMemo(() => {
    const result: Record<string, SpaceTabIndicator> = {};
    for (const space of spaces) {
      const ids = idsBySpace.get(space.path) ?? EMPTY_IDS;
      const hasFinished =
        space.path !== activeSpacePath && Boolean(unseenSpaces[space.path]);
      const actionNeeded = hasActionNeededForIds(
        ids,
        prompts,
        requests,
        childGates,
      );
      const indicator = resolveTrafficLight({
        actionNeeded,
        working: isAnyWorkingForIds(ids, inTurn),
        hasNotification: hasFinished,
      });
      // The REASON, computed from the same three booleans the dot came from so
      // the two can never disagree. `actionNeeded` wins over `hasFinished` here
      // for the same reason it wins inside `resolveTrafficLight`: a blocked
      // approval outranks a turn that merely ended.
      result[space.path] = {
        indicator,
        reason:
          indicator !== "attention"
            ? null
            : actionNeeded
              ? "waiting"
              : "finished",
      };
    }
    return result;
  }, [
    spaces,
    idsBySpace,
    activeSpacePath,
    unseenSpaces,
    prompts,
    requests,
    childGates,
    inTurn,
  ]);
}
