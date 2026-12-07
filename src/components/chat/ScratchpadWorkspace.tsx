import { useCallback, useMemo, useRef, useState } from "react";
import {
  BookmarkPlusIcon,
  NotebookPenIcon,
  Trash2Icon,
} from "lucide-react";
import {
  anchoredAskRequestIds,
  classifyInteractiveRequests,
  composerLockDerivations,
  stackedAskRequests,
  turnDiffs as deriveTurnDiffs,
} from "../../lib/chatSessionDerivations";
import type { Message } from "../../lib/sessionTypes";
import { dirPartOfOutsideQuery, isOutsideSpaceQuery } from "../../lib/skills";
import { groupConsecutiveFileWrites } from "../../lib/toolGroups";
import { useAutoGrowComposer } from "../../hooks/useAutoGrowComposer";
import { useChatAttachments } from "../../hooks/useChatAttachments";
import { useChildGates } from "../../hooks/useChildGates";
import {
  useCompletionDir,
  useMentionCatalogs,
} from "../../hooks/useMentionCatalogs";
import {
  useMentionPicker,
  type MentionPickerState,
} from "../../hooks/useMentionPicker";
import { useSpinQuip } from "../../hooks/useSpinQuip";
import { useSpinnerStyle } from "../../hooks/useSpinnerStyle";
import { isInteractivePause, useInteractive } from "../../store/interactive";
import { usePermissions } from "../../store/permissions";
import { useScratchpad } from "../../store/scratchpad";
import { useSessions } from "../../store/sessions";
import { useSettings } from "../../store/settings";
import { IpcErrorLine } from "../IpcErrorLine";
import SidePane from "../SidePane";
import { SpaceCwdProvider } from "../SpaceCwd";
import { Button } from "../ui/button";
import AsciiPlasma from "./AsciiPlasma";
import ComposerRow from "./ComposerRow";
import MessageList from "./MessageList";

const NO_MESSAGES: Message[] = [];

export interface ScratchpadWorkspaceProps {
  /** Called after promoting the Scratchpad into a normal Session so `App` switches to `"workspace"`. */
  onPromotedToSession?: () => void;
}

/**
 * Ephemeral, incognito per-Space Scratchpad surface.
 *
 * Runs with full Space tools inside the active Space's `cwd`, stays hidden from
 * the Spaces sidebar and history, wipes on Clear or app restart, and can be
 * promoted into a normal persistent Session in one click via "Save as Session".
 */
export default function ScratchpadWorkspace({
  onPromotedToSession,
}: ScratchpadWorkspaceProps = {}) {
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const scratchpadSession = useScratchpad((s) =>
    activeSpacePath ? s.sessionsBySpace[activeSpacePath] : undefined,
  );
  const startingSpace = useScratchpad((s) => s.startingSpace);
  const promoting = useScratchpad((s) => s.promoting);
  const clearing = useScratchpad((s) => s.clearing);
  const error = useScratchpad((s) => s.error);
  const sendPrompt = useScratchpad((s) => s.sendPrompt);
  const cancelTurn = useScratchpad((s) => s.cancelTurn);
  const clearSpace = useScratchpad((s) => s.clearSpace);
  const promoteSpace = useScratchpad((s) => s.promoteSpace);

  const sessionId = scratchpadSession?.sessionId ?? null;
  const isStarting = Boolean(activeSpacePath && startingSpace === activeSpacePath);

  const liveMessages = useSessions((s) =>
    sessionId ? s.messages[sessionId] : undefined,
  );
  const inTurn = useSessions((s) =>
    sessionId ? Boolean(s.inTurn[sessionId]) : false,
  );
  const compacting = useSessions((s) =>
    sessionId ? s.compacting[sessionId] : undefined,
  );
  const stopReason = useSessions((s) =>
    sessionId ? s.stopReasons[sessionId] : undefined,
  );
  const agentState = useInteractive((s) =>
    sessionId ? s.agentState[sessionId] : undefined,
  );
  const interactiveRequests =
    useInteractive((s) => (sessionId ? s.requests[sessionId] : undefined)) ??
    [];
  const prompts =
    usePermissions((s) => (sessionId ? s.prompts[sessionId] : undefined)) ?? [];

  const messages = liveMessages ?? NO_MESSAGES;
  const units = useMemo(() => groupConsecutiveFileWrites(messages), [messages]);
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
  const childGates = useChildGates(sessionId);
  const hasPendingRequest =
    prompts.length > 0 ||
    interactiveRequests.some((r) => isInteractivePause(r.method));

  const [draft, setDraft] = useState("");
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const sessionIdRef = useRef(sessionId);
  sessionIdRef.current = sessionId;

  useAutoGrowComposer(composerRef, draft);

  const composerEnabled = Boolean(activeSpacePath && !promoting && !clearing);
  const composerLocked = Boolean(workingOrInTurn || isStarting);
  const imageCapable = true;

  const {
    attachments,
    handlePaste,
    handleDrop,
    handleAttachClick,
    removeAttachment,
  } = useChatAttachments({
    setDraft,
    setError: setAttachmentError,
    draftRef,
    activeSessionIdRef: sessionIdRef,
    composerRef,
    imageCapable,
    composerEnabled,
  });
  const hasImages = attachments.length > 0 && imageCapable;

  const [picker, setPicker] = useState<MentionPickerState | null>(null);
  const { skills, agents, files, tasks } = useMentionCatalogs(
    activeSpacePath,
    picker?.prefix === "#",
  );
  const activeRemainder = picker?.prefix === "?" ? picker.query : "";
  const outside = isOutsideSpaceQuery(activeRemainder);
  const dirPrefix = outside ? dirPartOfOutsideQuery(activeRemainder) : null;
  const { dir: completion, pending: completionPending } =
    useCompletionDir(dirPrefix);
  const { filtered, note: pickerNote, activeIndex, selectMention } =
    useMentionPicker({
      draft,
      setDraft,
      draftRef,
      composerRef,
      picker,
      setPicker,
      skills,
      agents,
      tasks,
      files,
      completion,
    });

  const configuredSpinnerStyle = useSettings(
    (s) => s.settings?.spinnerStyle ?? "random",
  );
  const emptyStateAnimation = useSettings(
    (s) => s.settings?.emptyStateAnimation ?? null,
  );
  const showWorking = Boolean(workingOrInTurn || inTurn);
  const quip = useSpinQuip(showWorking);
  const spinnerStyle = useSpinnerStyle(configuredSpinnerStyle, quip);

  const canPromote = Boolean(
    activeSpacePath &&
      sessionId &&
      messages.length > 0 &&
      !workingOrInTurn &&
      !promoting &&
      !clearing,
  );
  const canClear = Boolean(
    activeSpacePath && sessionId && !workingOrInTurn && !promoting && !clearing,
  );

  const handleSubmit = useCallback(async () => {
    if (!activeSpacePath || !composerEnabled || composerLocked) return;
    const text = draft.trim();
    if (!text) return;
    setDraft("");
    setPicker(null);
    await sendPrompt(activeSpacePath, text);
  }, [activeSpacePath, composerEnabled, composerLocked, draft, sendPrompt]);

  const handlePromote = useCallback(async () => {
    if (!activeSpacePath || !canPromote) return;
    const promotedId = await promoteSpace(activeSpacePath);
    if (promotedId) {
      onPromotedToSession?.();
    }
  }, [activeSpacePath, canPromote, promoteSpace, onPromotedToSession]);

  const handleClear = useCallback(() => {
    if (!activeSpacePath || !canClear) return;
    void clearSpace(activeSpacePath);
  }, [activeSpacePath, canClear, clearSpace]);

  return (
    <SpaceCwdProvider cwd={activeSpacePath}>
      <div className="flex min-w-0 flex-1 flex-col">
        <main
          data-testid="scratchpad-workspace"
          className="relative m-1 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-xl bg-chat"
        >
          {emptyStateAnimation !== "off" && (
            <AsciiPlasma
              setting={emptyStateAnimation}
              paused={messages.length > 0}
              offText=""
            />
          )}
          <header className="relative z-10 flex shrink-0 items-center justify-between gap-3 border-b border-border bg-chat/80 px-4 py-2.5 backdrop-blur-sm">
            <div className="flex min-w-0 items-center gap-2">
              <NotebookPenIcon className="size-4 shrink-0 text-foreground-subtle" />
              <h1 className="text-ui-base font-medium text-foreground">
                Scratchpad
              </h1>
              <span className="truncate text-ui-xs text-foreground-subtlest">
                Incognito · not saved unless promoted
              </span>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={!canPromote}
                onClick={() => void handlePromote()}
                data-testid="scratchpad-promote"
              >
                <BookmarkPlusIcon className="size-3.5" />
                Save as Session
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={!canClear}
                onClick={handleClear}
                data-testid="scratchpad-clear"
                aria-label="Clear scratchpad"
              >
                <Trash2Icon className="size-3.5" />
                Clear
              </Button>
            </div>
          </header>

          {!activeSpacePath ? (
            <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-1.5 px-6 text-center">
              <p className="text-ui-base text-foreground-subtle">
                Select a Space to open its Scratchpad.
              </p>
            </div>
          ) : sessionId === null ? (
            <div className="relative z-10 flex min-h-0 flex-1 flex-col items-center justify-center overflow-hidden px-6 text-center">
              <div className="rounded-xl bg-chat/75 px-5 py-3 backdrop-blur-md">
                <p className="text-ui-base text-foreground-subtle">
                  Incognito chat inside this Space — explore, ask questions, or prototype freely.
                </p>
                <p className="mt-1 text-ui-sm text-foreground-subtlest">
                  Nothing here is saved to your session list unless you click Save as Session.
                </p>
                <IpcErrorLine error={error ?? attachmentError} className="mt-2" />
              </div>
            </div>
          ) : (
            <>
              <MessageList
                units={units}
                messageCount={messages.length}
                activeSessionId={sessionId}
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
                hasMore={false}
                loadingMore={false}
                isLoadingHistory={false}
                generation={0}
                onStartReached={() => {}}
                userActionsDisabled={true}
                emptyStateAnimation={emptyStateAnimation}
              />
              {error || attachmentError ? (
                <IpcErrorLine error={error ?? attachmentError} className="mb-2 px-3" />
              ) : null}
            </>
          )}
        </main>

        <ComposerRow
          composerRef={composerRef}
          draft={draft}
          setDraft={setDraft}
          picker={picker}
          setPicker={setPicker}
          filtered={filtered}
          note={pickerNote}
          activeIndex={activeIndex}
          completionPending={completionPending}
          selectMention={selectMention}
          attachments={attachments}
          removeAttachment={removeAttachment}
          handlePaste={handlePaste}
          handleDrop={handleDrop}
          handleAttachClick={handleAttachClick}
          send={handleSubmit}
          composerEnabled={composerEnabled}
          composerLocked={composerLocked}
          imageCapable={imageCapable}
          hasImages={hasImages}
          agentState={agentState}
          workingOrInTurn={showWorking}
          compacting={compacting}
          spinnerStyle={spinnerStyle}
          quip={quip}
          testId="scratchpad-composer"
          ariaLabel="Scratchpad message"
          showStop={showWorking}
          onStop={() => activeSpacePath && void cancelTurn(activeSpacePath)}
        />
      </div>
      <SidePane
        sessionId={sessionId}
        storedTitleOverride="Scratchpad"
        messagesOverride={messages}
      />
    </SpaceCwdProvider>
  );
}
