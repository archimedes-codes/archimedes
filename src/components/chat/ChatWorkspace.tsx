import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { BookmarkPlusIcon, Trash2Icon } from "lucide-react";
import {
  anchoredAskRequestIds,
  classifyInteractiveRequests,
  composerLockDerivations,
  historyPaginationDerivations,
  stackedAskRequests,
  turnDiffs as deriveTurnDiffs,
} from "../../lib/chatSessionDerivations";
import type { ImageRef } from "../../lib/chatAttachments";
import type { Message } from "../../lib/sessionTypes";
import { groupConsecutiveFileWrites } from "../../lib/toolGroups";
import type { UserMessage } from "../../lib/transcriptRewind";
import { rewindTranscriptToUserMessage } from "../../store/transcriptRewind";
import { describeIpcError } from "../../lib/ipcError";
import { useChildGates } from "../../hooks/useChildGates";
import { sentPromptsOf } from "../../hooks/usePromptHistory";
import { useScopedDraft } from "../../store/drafts";
import { mergeChatTranscript, useChat } from "../../store/chat";
import { isInteractivePause, useInteractive } from "../../store/interactive";
import { usePermissions } from "../../store/permissions";
import { useSessions } from "../../store/sessions";
import { useSettings } from "../../store/settings";
import { IpcErrorLine } from "../IpcErrorLine";
import SidePane from "../SidePane";
import { SpaceCwdProvider } from "../SpaceCwd";
import { Button } from "../ui/button";
import AsciiPlasma from "./AsciiPlasma";
import ChatComposer from "./ChatComposer";
import MessageList from "./MessageList";

/** The frozen empty transcript, so the no-session frame returns a stable
 *  reference (the `?? []` fallback would mint a fresh array per render). */
const NO_MESSAGES: Message[] = [];

/**
 * The Chat Client Mode's surface (ADR 0135) — transcript and composer.
 * (The session rail `ChatSidebar` mounts inside `LeftSidebarShell` in `App`,
 * matching `SpacesList`.)
 *
 * WHY THIS IS NOT `ChatStream`. `ChatStream.tsx:60` reads
 * `useSessions((s) => s.activeSessionId)` and `lib/chatSessionDerivations.sessionKindDerivations`
 * derives `isLive` from membership in `sessions` and `isHistoryOnly` from
 * `activeSessionIsKnown`, which `lib/sessionLookup.ts` answers by walking exactly
 * `[sessions, historySessions, archivedSessions]`. A Chat session is in NONE of the
 * three — Task 7's isolation is precisely that — so `composerEnabled` would be
 * `false` and the composer permanently disabled on a perfectly live session. The
 * fix is NOT to put the session into `useSessions.sessions`: that puts Chat rows
 * back in the Spaces sidebar and undoes the isolation. So Chat gets its own
 * surface, in the shape the shipped sidecar (`TaskAssistantSidecar`) already
 * uses.
 *
 * WHAT *IS* REUSED, and how far. The transcript plumbing is id-agnostic —
 * `applySessionUpdate`, `loadHistory`, `addUserMessage`, `beginTurn`,
 * `turnCompleted` and `sendPrompt` all take an id and none checks membership,
 * because `App`'s view-independent `listenSessionUpdate` fills
 * `messages[sessionId]` for any id — and `MessageList` is genuinely props-only
 * (its `emptyStateAnimation` is read as a prop and never from the settings store),
 * so it needs no Space and no sidebar membership. What is NOT reusable is
 * `useChatSessionDerivations`: it closes over
 * `useSessions((s) => s.activeSessionId)` internally and takes no id parameter, so
 * it derives for the WRONG session here. This component therefore calls the pure
 * module it wraps (`lib/chatSessionDerivations`) and supplies the id-scoped inputs
 * itself — the same seven functions, with the id read from `useChat`.
 *
 * ADR 0097: the chrome is `bg-frame` and everything that happens is an ISLAND, so
 * the column carries `bg-chat` and the composer its own `bg-composer`.
 */
export default function ChatWorkspace() {
  const activeSessionId = useChat((s) => s.activeSessionId);
  const scratchpadOpen = useChat((s) => s.scratchpadOpen);
  const scratchpadSession = useChat((s) => s.scratchpadSession);
  const scratchpadConfigOptions = useChat((s) => s.scratchpadConfigOptions);
  const scratchpadLoadingHistory = useChat((s) => s.scratchpadLoadingHistory);
  const scratchpadPromoting = useChat((s) => s.scratchpadPromoting);
  const scratchpadClearing = useChat((s) => s.scratchpadClearing);
  const ensureScratchpadSession = useChat((s) => s.ensureScratchpadSession);
  const sendScratchpadPrompt = useChat((s) => s.sendScratchpadPrompt);
  const setScratchpadConfigOption = useChat((s) => s.setScratchpadConfigOption);
  const cancelScratchpadTurn = useChat((s) => s.cancelScratchpadTurn);
  const clearScratchpad = useChat((s) => s.clearScratchpad);
  const promoteScratchpad = useChat((s) => s.promoteScratchpad);
  const displayedSessionId = scratchpadOpen
    ? (scratchpadSession?.sessionId ?? null)
    : activeSessionId;
  const emptyStateAnimation = useSettings(
    (s) => s.settings?.emptyStateAnimation ?? null,
  );
  const workspaceDir = useChat((s) => s.workspaceDir);
  const chatLoading = useChat((s) => s.loading);
  const isLoadingHistory = scratchpadOpen
    ? scratchpadLoadingHistory
    : chatLoading;
  const error = useChat((s) => s.error);
  const loadSessions = useChat((s) => s.loadSessions);
  const activeConfigOptions = useChat((s) => s.activeConfigOptions);
  const setChatConfigOption = useChat((s) => s.setConfigOption);
  const effectiveConfigOptions = scratchpadOpen
    ? scratchpadConfigOptions
    : activeConfigOptions;
  const effectiveSetConfigOption = scratchpadOpen
    ? setScratchpadConfigOption
    : setChatConfigOption;
  const resumedHistory = useChat((s) =>
    displayedSessionId ? s.resumedHistory[displayedSessionId] : undefined,
  );
  const activeChatTitle = useChat((s) =>
    activeSessionId
      ? (s.sessions.find((x) => x.sessionId === activeSessionId)?.title ?? null)
      : null,
  );
  const effectiveTitle = scratchpadOpen ? "Scratchpad" : activeChatTitle;

  // MOUNT-TIME READ. The rail lists `chat_list_sessions`, and nothing pushes when
  // a Chat session is created elsewhere, so the surface re-reads on mount (the
  // the mount-refresh precedent).
  useEffect(() => {
    void loadSessions();
  }, [loadSessions]);

  // Re-attach any persisted (or crashed/stalled) Chat Scratchpad session upon entering Scratchpad.
  useEffect(() => {
    if (!scratchpadOpen) return;
    const isStalled = Boolean(
      scratchpadSession &&
        useSessions.getState().stalled[scratchpadSession.sessionId] !== undefined,
    );
    if (!scratchpadSession || isStalled) {
      void ensureScratchpadSession();
    }
  }, [scratchpadOpen, scratchpadSession, ensureScratchpadSession]);

  // Selectors return the STORE's own slices — never a `?? []` inside a selector.
  const liveMessages = useSessions((s) =>
    displayedSessionId ? s.messages[displayedSessionId] : undefined,
  );
  const inTurn = useSessions((s) =>
    displayedSessionId ? Boolean(s.inTurn[displayedSessionId]) : false,
  );
  const compacting = useSessions((s) =>
    displayedSessionId ? s.compacting[displayedSessionId] : undefined,
  );
  const stopReason = useSessions((s) =>
    displayedSessionId ? s.stopReasons[displayedSessionId] : undefined,
  );
  const historyEntry = useSessions((s) =>
    displayedSessionId ? s.history[displayedSessionId] : undefined,
  );
  const loadOlder = useSessions((s) => s.loadOlderHistory);
  const agentState = useInteractive((s) =>
    displayedSessionId ? s.agentState[displayedSessionId] : undefined,
  );
  const interactiveRequests =
    useInteractive((s) =>
      displayedSessionId ? s.requests[displayedSessionId] : undefined,
    ) ?? [];
  const prompts =
    usePermissions((s) =>
      displayedSessionId ? s.prompts[displayedSessionId] : undefined,
    ) ?? [];

  // The merged transcript: the resumed page plus whatever has streamed since,
  // deduped by the tenant-wide merge's own key (a resumed session's first live
  // chunk replays rows the page already carried).
  const messages = useMemo(
    () =>
      mergeChatTranscript(resumedHistory ?? NO_MESSAGES, liveMessages ?? NO_MESSAGES),
    [resumedHistory, liveMessages],
  );

  // `MessageList`'s first prop is `units`, not `messages` — the same one line
  // `ChatStream` uses (`ChatStream.tsx:159`), for the same reason (memoised so a
  // composer keystroke never forces Virtuoso to re-derive keys).
  const units = useMemo(() => groupConsecutiveFileWrites(messages), [messages]);

  // ── The derivations, from the PURE module, scoped to THIS id ───────────────
  const { askRequests } = classifyInteractiveRequests(interactiveRequests);
  const stacked = stackedAskRequests(
    askRequests,
    anchoredAskRequestIds(askRequests, messages),
  );
  const { turnDiffs } = deriveTurnDiffs(messages);
  const { workingOrInTurn } = composerLockDerivations({
    agentState,
    inTurn,
    compacting,
  });
  const { hasMore, loadingMore, generation } = historyPaginationDerivations({
    history: historyEntry,
    loadOlder,
  });
  const childGates = useChildGates(displayedSessionId);

  const handleStartReached = useCallback(() => {
    if (displayedSessionId) void loadOlder(displayedSessionId);
  }, [displayedSessionId, loadOlder]);

  // `hasPendingRequest` — DERIVED LOCALLY, and the reason is load-bearing.
  //
  // `useHasPendingRequest()` takes NO argument: it reads
  // `useSessions((s) => s.activeSessionId)`, i.e. the CODING surface's active
  // session, and adds an app-wide subagent-gate count. In Chat it would therefore
  // read `true` because an unrelated coding session has a permission prompt open,
  // and `MessageList` would then suppress its "Send a prompt to start" hint for a
  // reason nobody can see. So: the two id-scoped slices this surface already
  // selects, three lines, no app-wide term — a Chat session has no children, so
  // the subagent half has nothing to count here. Do not "simplify" this back to
  // the hook: it is the same expression the hook runs on its OWN active id, which
  // is not this one.
  const hasPendingRequest =
    prompts.length > 0 ||
    interactiveRequests.some((r) => isInteractivePause(r.method));

  const [draft, setDraft] = useScopedDraft(
    scratchpadOpen
      ? "chat:__scratchpad__"
      : `chat:${activeSessionId ?? "__new__"}`,
  );
  const promptHistory = useMemo(() => sentPromptsOf(messages), [messages]);
  const [rewinding, setRewinding] = useState(false);
  const [rewindError, setRewindError] = useState<string | null>(null);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const restoreImagesRef = useRef<
    ((images: ReadonlyArray<ImageRef>) => void) | null
  >(null);

  const handleEditUserMessage = useCallback(
    async (msg: UserMessage) => {
      if (!displayedSessionId || workingOrInTurn || isLoadingHistory || rewinding) return;
      const targetSessionId = displayedSessionId;
      const targetWasScratchpad = scratchpadOpen;
      setRewinding(true);
      setRewindError(null);
      try {
        const res = await rewindTranscriptToUserMessage(targetSessionId, messages, msg);
        if (!res) return;
        const st = useChat.getState();
        const currentId = targetWasScratchpad
          ? st.scratchpadSession?.sessionId
          : st.activeSessionId;
        if (st.scratchpadOpen !== targetWasScratchpad || currentId !== targetSessionId) return;
        setDraft(res.editableText);
        if (res.images && res.images.length > 0) {
          restoreImagesRef.current?.(res.images);
        }
        requestAnimationFrame(() => composerRef.current?.focus());
      } catch (e) {
        setRewindError(describeIpcError(e));
      } finally {
        setRewinding(false);
      }
    },
    [displayedSessionId, scratchpadOpen, workingOrInTurn, isLoadingHistory, rewinding, messages],
  );

  const handleResendUserMessage = useCallback(
    async (msg: UserMessage) => {
      if (!displayedSessionId || workingOrInTurn || isLoadingHistory || rewinding) return;
      const targetSessionId = displayedSessionId;
      const targetWasScratchpad = scratchpadOpen;
      setRewinding(true);
      setRewindError(null);
      try {
        const res = await rewindTranscriptToUserMessage(targetSessionId, messages, msg);
        if (!res) return;
        const st = useChat.getState();
        const currentId = targetWasScratchpad
          ? st.scratchpadSession?.sessionId
          : st.activeSessionId;
        if (st.scratchpadOpen !== targetWasScratchpad || currentId !== targetSessionId) return;
        const send = targetWasScratchpad ? st.sendScratchpadPrompt : st.sendPrompt;
        if (res.images && res.images.length > 0) {
          await send(res.resendText, res.images);
        } else {
          await send(res.resendText);
        }
      } catch (e) {
        setRewindError(describeIpcError(e));
      } finally {
        setRewinding(false);
      }
    },
    [displayedSessionId, scratchpadOpen, workingOrInTurn, isLoadingHistory, rewinding, messages],
  );

  const canPromoteScratchpad =
    scratchpadOpen &&
    displayedSessionId !== null &&
    messages.length > 0 &&
    !workingOrInTurn &&
    !scratchpadPromoting &&
    !scratchpadClearing;
  const canClearScratchpad =
    scratchpadOpen &&
    displayedSessionId !== null &&
    !workingOrInTurn &&
    !scratchpadPromoting &&
    !scratchpadClearing;

  return (
    // ADR 0097: the chrome is `bg-frame` and EVERYTHING THAT HAPPENS is an ISLAND,
    // so this surface is one `m-1 rounded-xl bg-chat` slab (matching `ChatStream`)
    // holding the transcript and `bg-composer` composer beside the permanent left
    // sidebar (`LeftSidebarShell` -> `ChatSidebar`).
    // The Chat transcript's OWN folder, shadowing the `SpaceCwdProvider` that
    // `App` mounts around the whole content ternary. Its value is the selected
    // CODING session's folder, which is the wrong base for a Chat path -- see
    // `workspaceDir` in `store/chat.ts` for why, and for why `null` (before the
    // first session resolves) is the safe value rather than a guessed one.
    <SpaceCwdProvider cwd={workspaceDir}>
      <div className="flex min-w-0 flex-1 flex-col">
        <main
          data-testid="chat-workspace"
          className="relative m-1 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-[20px] bg-chat"
        >
          {emptyStateAnimation !== "off" && (
            <AsciiPlasma
              setting={emptyStateAnimation}
              paused={messages.length > 0}
              offText=""
            />
          )}
          {scratchpadOpen && (
            <div
              data-testid="chat-scratchpad-floating-bar"
              className="pointer-events-none absolute inset-x-3 top-3 z-20 flex justify-center"
            >
              <div className="pointer-events-auto flex w-full items-center justify-between gap-3 rounded-full border border-m3-outline-variant/70 bg-popover/85 px-4 py-1.5 shadow-sm backdrop-blur-md">
                <p className="min-w-0 truncate text-ui-sm text-foreground-subtle">
                  Nothing here is saved to your chat list unless you click Save Chat.
                </p>
                <div className="flex shrink-0 items-center gap-1.5">
                  <Button
                    type="button"
                    variant="tonal"
                    size="sm"
                    className="h-7 gap-1.5 px-3"
                    disabled={!canPromoteScratchpad}
                    onClick={() => void promoteScratchpad()}
                    data-testid="chat-scratchpad-promote"
                  >
                    <BookmarkPlusIcon className="size-3.5" />
                    Save Chat
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    className="size-7 text-foreground-subtle hover:bg-surface-hover hover:text-destructive"
                    disabled={!canClearScratchpad}
                    onClick={() => void clearScratchpad()}
                    data-testid="chat-scratchpad-clear"
                    aria-label="Clear scratchpad"
                    title="Clear scratchpad"
                  >
                    <Trash2Icon className="size-3.5" />
                  </Button>
                </div>
              </div>
            </div>
          )}
          {displayedSessionId === null ||
          (scratchpadOpen &&
            messages.length === 0 &&
            !isLoadingHistory &&
            !hasPendingRequest &&
            !workingOrInTurn) ? (
            <div className="relative z-10 flex min-h-0 flex-1 flex-col items-center justify-center overflow-hidden px-6 text-center">
              <div className="rounded-2xl border border-m3-outline-variant/60 bg-popover/80 px-5 py-3.5 backdrop-blur-md">
                <p className="text-ui-base text-foreground-subtle">
                  {scratchpadOpen
                    ? "Chat freely here — explore, ask questions, or draft ideas without cluttering your chat list."
                    : "Ask the agent anything — your first message starts the chat."}
                </p>
                <IpcErrorLine error={error} className="mt-2" />
              </div>
            </div>
          ) : (
            <>
              <MessageList
                units={units}
                messageCount={messages.length}
                activeSessionId={displayedSessionId}
                inTurn={inTurn}
                askRequests={askRequests}
                prompts={prompts}
                stackedAskRequests={stacked}
                childGates={childGates}
                hasPendingRequest={hasPendingRequest}
                workingOrInTurn={workingOrInTurn}
                agentState={agentState}
                turnDiffs={turnDiffs}
                stopReason={stopReason}
                hasMore={hasMore}
                loadingMore={loadingMore}
                isLoadingHistory={isLoadingHistory}
                generation={generation}
                onStartReached={handleStartReached}
                onResendUserMessage={handleResendUserMessage}
                onEditUserMessage={handleEditUserMessage}
                userActionsDisabled={workingOrInTurn || isLoadingHistory || rewinding}
                emptyStateAnimation={emptyStateAnimation}
                // `emptyStateAnimation` is OMITTED, deliberately: its documented
                // default is `"off"`, which is what a plain chat transcript wants (no
                // WebGL film, no scene chunk). `ChatStream` threads the settings value
                // because a coding session's empty column is the film's home surface;
                // Chat has no such setting and reading the store here would construct
                // the real film in every test that renders an empty transcript.
                //
                // `focusRequest` is OMITTED too, and omitting is safe: it is the
                // Attention-alert click-to-scroll signal, `MessageList`'s effect
                // no-ops on its `null` default, and Chat sessions are not in the
                // Attention snapshot's vocabulary (the alert navigates through
                // `openSession`, which belongs to the coding surface).
              />
              {error || rewindError ? (
                <IpcErrorLine error={error ?? rewindError} className="mb-2 px-3" />
              ) : null}
            </>
          )}
        </main>
        <ChatComposer
          sessionId={displayedSessionId}
          loading={isLoadingHistory}
          onSendPrompt={scratchpadOpen ? sendScratchpadPrompt : undefined}
          onCancelTurn={scratchpadOpen ? cancelScratchpadTurn : undefined}
          agentState={agentState}
          workingOrInTurn={workingOrInTurn}
          compacting={compacting}
          draft={draft}
          onDraftChange={setDraft}
          promptHistory={promptHistory}
          historyScopeKey={
            scratchpadOpen ? "__scratchpad__" : (activeSessionId ?? "__new__")
          }
          textareaRef={composerRef}
          restoreImagesRef={restoreImagesRef}
          rewinding={rewinding}
        />
      </div>
      <SidePane
        sessionId={displayedSessionId}
        storedTitleOverride={effectiveTitle}
        messagesOverride={messages}
        configOptionsOverride={effectiveConfigOptions}
        onSetConfigOption={effectiveSetConfigOption}
      />
    </SpaceCwdProvider>
  );
}
