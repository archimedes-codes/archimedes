import { useEffect, useMemo, useRef, useState } from "react";
import type { AppView } from "../lib/appView";
import type { AppMode } from "../store/appMode";
import { useSessions } from "../store/sessions";
import { useScratchpad } from "../store/scratchpad";
import { useTaskAssistant } from "../store/taskAssistant";
import { useChat } from "../store/chat";
import { useMail } from "../store/mail";
import { useMailAi } from "../store/mailAi";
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

export interface ModeIndicators {
  spaces: TrafficLightIndicator | null;
  chat: TrafficLightIndicator | null;
  mail: TrafficLightIndicator | null;
}

export const resolveModeIndicator = resolveTrafficLight;

/**
 * Derives traffic-light status dots for the three workspace modes (`spaces`,
 * `chat`, `mail`). Settings' own update dot is driven directly from
 * `updateStore` inside `ModeSwitcher`.
 */
export function useModeIndicators(
  mode: AppMode,
  currentView: AppView,
): ModeIndicators {
  const spaceSessions = useSessions((s) => s.sessions);
  const inTurn = useSessions((s) => s.inTurn);
  const stopReasons = useSessions((s) => s.stopReasons);
  const spaceScratchpads = useScratchpad((s) => s.sessionsBySpace);
  const taskAssistantActive = useTaskAssistant((s) => s.activeSessionBySpace);
  const taskAssistantSessions = useTaskAssistant((s) => s.sessionsBySpace);

  const chatSessions = useChat((s) => s.sessions);
  const chatAttachedIds = useChat((s) => s.attachedSessionIds);
  const chatActiveSessionId = useChat((s) => s.activeSessionId);
  const chatScratchpadId = useChat((s) => s.scratchpadSession?.sessionId ?? null);

  const mailAiActiveId = useMailAi((s) => s.activeMailSessionId);
  const mailAiSessions = useMailAi((s) => s.mailSessions);
  const hasUnreadMail = useMail((s) =>
    s.mailboxes.some(
      (mb) =>
        mb.role?.toLowerCase() === "inbox" &&
        (mb.unreadThreads || mb.unreadEmails) > 0,
    ),
  );

  const prompts = usePermissions((s) => s.prompts);
  const requests = useInteractive((s) => s.requests);
  const subagentEntries = useSubagents((s) => s.entries);
  const markSpacesFinished = useUnseenFinished((s) => s.markSpacesFinished);

  const spacesIdsBySpace = useMemo(
    () =>
      sessionIdsBySpaceOf(
        spaceSessions,
        spaceScratchpads,
        taskAssistantActive,
        taskAssistantSessions,
      ),
    [
      spaceSessions,
      spaceScratchpads,
      taskAssistantActive,
      taskAssistantSessions,
    ],
  );

  const spacesIds = useMemo(() => {
    const ids = new Set<string>();
    for (const set of spacesIdsBySpace.values()) {
      for (const id of set) ids.add(id);
    }
    return ids;
  }, [spacesIdsBySpace]);

  const chatIds = useMemo(() => {
    const ids = new Set<string>();
    for (const sess of chatSessions) ids.add(sess.sessionId);
    for (const id of chatAttachedIds) ids.add(id);
    if (chatActiveSessionId) ids.add(chatActiveSessionId);
    if (chatScratchpadId) ids.add(chatScratchpadId);
    return ids;
  }, [chatSessions, chatAttachedIds, chatActiveSessionId, chatScratchpadId]);

  const mailIds = useMemo(() => {
    const ids = new Set<string>();
    if (mailAiActiveId) ids.add(mailAiActiveId);
    for (const sess of mailAiSessions) ids.add(sess.sessionId);
    return ids;
  }, [mailAiActiveId, mailAiSessions]);

  const childGates = useMemo(
    () => childGatesOf(subagentEntries, requests, prompts, null),
    [subagentEntries, requests, prompts],
  );

  const activeWorkspaceMode: AppMode | null =
    currentView === "settings" ? null : mode;

  const [unseenFinished, setUnseenFinished] = useState<{
    spaces: boolean;
    chat: boolean;
    mail: boolean;
  }>({ spaces: false, chat: false, mail: false });

  const prevInTurnRef = useRef<Record<string, boolean>>(inTurn);

  useEffect(() => {
    const prev = prevInTurnRef.current;
    prevInTurnRef.current = inTurn;

    const finishedSpacesNow: string[] = [];
    if (activeWorkspaceMode !== "spaces") {
      for (const [spacePath, ids] of spacesIdsBySpace) {
        if (anyFinishedForIds(ids, prev, inTurn, stopReasons)) {
          finishedSpacesNow.push(spacePath);
        }
      }
      if (finishedSpacesNow.length > 0) {
        markSpacesFinished(finishedSpacesNow);
      }
    }

    const spacesFinishedNow = finishedSpacesNow.length > 0;
    const chatFinishedNow =
      activeWorkspaceMode !== "chat" &&
      anyFinishedForIds(chatIds, prev, inTurn, stopReasons);
    const mailFinishedNow =
      activeWorkspaceMode !== "mail" &&
      anyFinishedForIds(mailIds, prev, inTurn, stopReasons);

    setUnseenFinished((curr) => {
      const nextSpaces =
        activeWorkspaceMode === "spaces"
          ? false
          : curr.spaces || spacesFinishedNow;
      const nextChat =
        activeWorkspaceMode === "chat" ? false : curr.chat || chatFinishedNow;
      const nextMail =
        activeWorkspaceMode === "mail" ? false : curr.mail || mailFinishedNow;

      if (
        nextSpaces === curr.spaces &&
        nextChat === curr.chat &&
        nextMail === curr.mail
      ) {
        return curr;
      }
      return { spaces: nextSpaces, chat: nextChat, mail: nextMail };
    });
  }, [
    activeWorkspaceMode,
    inTurn,
    stopReasons,
    spacesIdsBySpace,
    chatIds,
    mailIds,
    markSpacesFinished,
  ]);

  const spacesHasFinished =
    activeWorkspaceMode !== "spaces" && unseenFinished.spaces;
  const chatHasFinished = activeWorkspaceMode !== "chat" && unseenFinished.chat;
  const mailHasFinished = activeWorkspaceMode !== "mail" && unseenFinished.mail;

  return {
    spaces: resolveModeIndicator({
      actionNeeded: hasActionNeededForIds(spacesIds, prompts, requests, childGates),
      working: isAnyWorkingForIds(spacesIds, inTurn),
      hasNotification: spacesHasFinished,
    }),
    chat: resolveModeIndicator({
      actionNeeded: hasActionNeededForIds(chatIds, prompts, requests, childGates),
      working: isAnyWorkingForIds(chatIds, inTurn),
      hasNotification: chatHasFinished,
    }),
    mail: resolveModeIndicator({
      actionNeeded: hasActionNeededForIds(mailIds, prompts, requests, childGates),
      working: isAnyWorkingForIds(mailIds, inTurn),
      hasNotification: hasUnreadMail || mailHasFinished,
    }),
  };
}
