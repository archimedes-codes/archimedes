import { useCallback, useEffect, useMemo, useRef, useState } from "react";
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
import AsciiPlasma from "./AsciiPlasma";
import ChatComposer from "./ChatComposer";
import MessageList from "./MessageList";

/** The frozen empty transcript, so the no-session frame returns a stable
 *  reference (the `?? []` fallback would mint a fresh array per render). */
const NO_MESSAGES: Message[] = [];

/**
 * The Chat Client Mode's surface (ADR 0135) — transcript and composer.
 * (The session rail `ChatSidebar` mounts inside `LeftSidebarShell` in `App`,
 * matching `MailSidebar` and `SpacesList`.)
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
 * surface, in the shape the two shipped sidecars (`MailSessionSidecar`,
 * `TaskAssistantSidecar`) already use.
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
  const emptyStateAnimation = useSettings(
    (s) => s.settings?.emptyStateAnimation ?? null,
  );
  // THIS SURFACE'S OWN FOLDER, and why it has to be overridden here rather than
  // inherited. `App` mounts ONE `SpaceCwdProvider` around the whole content
  // ternary, fed from the SELECTED CODING session — so the value this component
  // would inherit is the last coding project's folder, not this Session's. The
  // transcript components reused here (`OpenAnchor`, `ToolCallCard`) read that
  // context to resolve a relative path, so an inherited value opens a same-named
  // file in the wrong project. Nesting a provider with an explicit value shadows
  // `App`'s for everything below, and `null` before the first session resolves is
  // the SAFE value: `crate::open` refuses a relative path with no cwd rather than
  // guessing. NOT a sandbox — the Rust join is not canonicalised and is not
  // boundary-checked, so a `..` escapes whichever base it is given.
  const workspaceDir = useChat((s) => s.workspaceDir);
  const isLoadingHistory = useChat((s) => s.loading);
  const error = useChat((s) => s.error);
  const loadSessions = useChat((s) => s.loadSessions);
  const activeConfigOptions = useChat((s) => s.activeConfigOptions);
  const setChatConfigOption = useChat((s) => s.setConfigOption);
  const resumedHistory = useChat((s) =>
    activeSessionId ? s.resumedHistory[activeSessionId] : undefined,
  );
  const activeChatTitle = useChat((s) =>
    activeSessionId
      ? (s.sessions.find((x) => x.sessionId === activeSessionId)?.title ?? null)
      : null,
  );

  // MOUNT-TIME READ. The rail lists `chat_list_sessions`, and nothing pushes when
  // a Chat session is created elsewhere, so the surface re-reads on mount (the
  // `MailWorkspace` mount-refresh is the precedent).
  useEffect(() => {
    void loadSessions();
  }, [loadSessions]);

  // Selectors return the STORE's own slices — never a `?? []` inside a selector.
  // zustand v5 re-renders forever on a selector that mints a fresh array; the
  // fallbacks sit OUTSIDE (the rule is stated in
  // `useChatSessionDerivations.ts`'s header and applies identically here).
  const liveMessages = useSessions((s) =>
    activeSessionId ? s.messages[activeSessionId] : undefined,
  );
  const inTurn = useSessions((s) =>
    activeSessionId ? Boolean(s.inTurn[activeSessionId]) : false,
  );
  const compacting = useSessions((s) =>
    activeSessionId ? s.compacting[activeSessionId] : undefined,
  );
  const stopReason = useSessions((s) =>
    activeSessionId ? s.stopReasons[activeSessionId] : undefined,
  );
  const historyEntry = useSessions((s) =>
    activeSessionId ? s.history[activeSessionId] : undefined,
  );
  const loadOlder = useSessions((s) => s.loadOlderHistory);
  const agentState = useInteractive((s) =>
    activeSessionId ? s.agentState[activeSessionId] : undefined,
  );
  const interactiveRequests =
    useInteractive((s) =>
      activeSessionId ? s.requests[activeSessionId] : undefined,
    ) ?? [];
  const prompts =
    usePermissions((s) =>
      activeSessionId ? s.prompts[activeSessionId] : undefined,
    ) ?? [];

  // The merged transcript: the resumed page plus whatever has streamed since,
  // deduped by the same key the Mail sidecar merges with (a resumed session's
  // first live chunk replays rows the page already carried).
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
  const childGates = useChildGates(activeSessionId);

  // The start-reached callback, memoised the way `ChatStream`'s `handleStartReached`
  // is (`ChatStream.tsx:160-162`) — `historyPaginationDerivations` returns the
  // store action UNWRAPPED and never invokes it; this arrow is its only caller, and
  // it supplies the id the pure derivation deliberately does not own.
  const handleStartReached = useCallback(() => {
    if (activeSessionId) void loadOlder(activeSessionId);
  }, [activeSessionId, loadOlder]);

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
    `chat:${activeSessionId ?? "__new__"}`,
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
      if (!activeSessionId || workingOrInTurn || isLoadingHistory || rewinding) return;
      // Captured BEFORE the await. The guard below compares the LIVE selection
      // against this, so a chat switch during the rewind is detected (Greptile #255 P1).
      const targetSessionId = activeSessionId;
      setRewinding(true);
      setRewindError(null);
      try {
        const res = await rewindTranscriptToUserMessage(targetSessionId, messages, msg);
        if (!res) return;
        // The user moved to another chat during the rewind: the composer belongs
        // to the chat on screen now, so this rewound chat's prose must not land in it.
        if (useChat.getState().activeSessionId !== targetSessionId) return;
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
    [activeSessionId, workingOrInTurn, isLoadingHistory, rewinding, messages],
  );

  const handleResendUserMessage = useCallback(
    async (msg: UserMessage) => {
      if (!activeSessionId || workingOrInTurn || isLoadingHistory || rewinding) return;
      const targetSessionId = activeSessionId;
      setRewinding(true);
      setRewindError(null);
      try {
        const res = await rewindTranscriptToUserMessage(targetSessionId, messages, msg);
        if (!res) return;
        // `useChat.sendPrompt` sends to the LIVE selection, not the chat this
        // Resend rewound. So the guard must hold here, or the prompt lands in the
        // chat the user switched to (Greptile #255 P1: wrong chat).
        if (useChat.getState().activeSessionId !== targetSessionId) return;
        if (res.images && res.images.length > 0) {
          await useChat.getState().sendPrompt(res.resendText, res.images);
        } else {
          await useChat.getState().sendPrompt(res.resendText);
        }
      } catch (e) {
        setRewindError(describeIpcError(e));
      } finally {
        setRewinding(false);
      }
    },
    [activeSessionId, workingOrInTurn, isLoadingHistory, rewinding, messages],
  );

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
          className="relative m-1 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-xl bg-chat"
        >
          {emptyStateAnimation !== "off" && (
            <AsciiPlasma
              setting={emptyStateAnimation}
              paused={messages.length > 0}
              offText=""
            />
          )}
          {activeSessionId === null ? (
            // STATE 1 — nobody has chatted yet (or "New chat" was just clicked).
            //
            // `MessageList` CANNOT render here: `MessageListProps.activeSessionId` is
            // a non-null `string`, so the only way to mount it would be a placeholder
            // id — and a fake id would put transcript chunks into
            // `useSessions.messages["…"]` for a session that does not exist. Instead
            // the column shows the empty prompt and the composer stays ENABLED: its
            // submit calls `useChat.getState().sendPrompt(text)`, which starts a
            // session when there is none, so the FIRST PROMPT is what mints it. That
            // is this card's `done-when` path and `ChatWorkspace.test.tsx` pins it.
            <div className="relative z-10 flex min-h-0 flex-1 flex-col items-center justify-center overflow-hidden px-6 text-center">
              <div className="rounded-xl bg-chat/75 px-5 py-3 backdrop-blur-md">
                <p className="text-ui-base text-foreground-subtle">
                  Ask the agent anything — your first message starts the chat.
                </p>
                <IpcErrorLine error={error} className="mt-2" />
              </div>
            </div>
          ) : (
            <>
              {/* STATES 2 and 3 share one call: `isLoadingHistory` is the store's own
                  resume flag, so while `loadHistory` is in flight `MessageList`
                  renders its loading placeholder instead of the empty-state film, and
                  no WebGL canvas boots just to be torn down a frame later. */}
              <MessageList
                units={units}
                messageCount={messages.length}
                activeSessionId={activeSessionId}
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
          agentState={agentState}
          workingOrInTurn={workingOrInTurn}
          compacting={compacting}
          draft={draft}
          onDraftChange={setDraft}
          promptHistory={promptHistory}
          historyScopeKey={activeSessionId ?? "__new__"}
          textareaRef={composerRef}
          restoreImagesRef={restoreImagesRef}
          rewinding={rewinding}
        />
      </div>
      <SidePane
        sessionId={activeSessionId}
        storedTitleOverride={activeChatTitle}
        messagesOverride={messages}
        configOptionsOverride={activeConfigOptions}
        onSetConfigOption={setChatConfigOption}
      />
    </SpaceCwdProvider>
  );
}
