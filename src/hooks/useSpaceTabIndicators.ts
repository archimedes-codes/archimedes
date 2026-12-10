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

/**
 * Derives a traffic-light indicator (`"action"` orange > `"working"` green >
 * `"notification"` blue > `null`) for each Space tab in `SpaceTabs`.
 *
 * Covers every Spaces-owned session (regular sessions, Scratchpad, and Task
 * Assistant), marks inactive Spaces as `"notification"` when a turn ends, and
 * clears the notification as soon as the user selects that Space.
 */
export function useSpaceTabIndicators(): Record<
  string,
  TrafficLightIndicator | null
> {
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
    const result: Record<string, TrafficLightIndicator | null> = {};
    for (const space of spaces) {
      const ids = idsBySpace.get(space.path) ?? EMPTY_IDS;
      const hasFinished =
        space.path !== activeSpacePath && Boolean(unseenSpaces[space.path]);
      result[space.path] = resolveTrafficLight({
        actionNeeded: hasActionNeededForIds(ids, prompts, requests, childGates),
        working: isAnyWorkingForIds(ids, inTurn),
        hasNotification: hasFinished,
      });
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
