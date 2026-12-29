import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { BookmarkPlusIcon, Trash2Icon } from "lucide-react";
import {
  anchoredAskRequestIds,
  classifyInteractiveRequests,
  composerLockDerivations,
  stackedAskRequests,
  turnDiffs as deriveTurnDiffs,
} from "../../lib/chatSessionDerivations";
import {
  draftIsMarkerOnly,
  readAttachmentAsBase64,
  type ImageRef,
} from "../../lib/chatAttachments";
import {
  attachFileBlocks,
  hasSendableAttachments,
  isFileAttachment,
  isImageAttachment,
} from "../../lib/fileAttachments";
import { MARKER_ONLY_REFUSED_NOTHING_STAGED } from "../IpcErrorLine";
import { parseComposerCommand } from "../../lib/composerCommands";
import { expandDraftMentions } from "../../lib/expandComposerDraft";
import type { Message } from "../../lib/sessionTypes";
import { dirPartOfOutsideQuery, isOutsideSpaceQuery } from "../../lib/skills";
import { compactSession, getBoard } from "../../lib/tauri";
import { groupConsecutiveFileWrites } from "../../lib/toolGroups";
import { useAutoGrowComposer } from "../../hooks/useAutoGrowComposer";
import { sentPromptsOf } from "../../hooks/usePromptHistory";
import { useScopedDraft } from "../../store/drafts";
import { useChatAttachments } from "../../hooks/useChatAttachments";
import { useChildGates } from "../../hooks/useChildGates";
import {
  flattenBoard,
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
import { useScratchpad, mergeScratchpadTranscript } from "../../store/scratchpad";
import { useSessions } from "../../store/sessions";
import { useSettings } from "../../store/settings";
import { useTasks } from "../../store/tasks";
import { IpcErrorLine } from "../IpcErrorLine";
import SidePane from "../SidePane";
import { SpaceCwdProvider } from "../SpaceCwd";
import { Button } from "../ui/button";
import AsciiPlasma from "./AsciiPlasma";
import ComposerRow from "./ComposerRow";
import MessageList from "./MessageList";
import { WorkingIndicator } from "./WorkingIndicator";

const NO_MESSAGES: Message[] = [];

export interface ScratchpadWorkspaceProps {
  /** Called after promoting the Scratchpad into a normal Session so `App` switches to `"workspace"`. */
  onPromotedToSession?: () => void;
}

/**
 * The per-Space Scratchpad surface — one Agent **Session** per Space whose
 * transcript SURVIVES a restart (ADR 0138).
 *
 * Runs with full Space tools inside the active Space's `cwd`, stays hidden from
 * the Spaces sidebar and the Session list, and is re-ATTACHED on entry: the
 * stored rows are read back through `useScratchpad.resumedHistory` and merged
 * with whatever has streamed since, so a Space click shows the conversation that
 * was already there rather than a blank pane over a live session. Only two verbs
 * end it — "Clear", which still destroys the session and its rows, and "Save
 * Session", which promotes it into the Session list. It is NOT tool-limited and
 * it is not ephemeral: what it never enters is the LIST, which is what the
 * empty state below says and what the header it replaced could not.
 */
export default function ScratchpadWorkspace({
  onPromotedToSession,
}: ScratchpadWorkspaceProps = {}) {
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const scratchpadSession = useScratchpad((s) =>
    activeSpacePath ? s.sessionsBySpace[activeSpacePath] : undefined,
  );
  const isStarting = useScratchpad((s) =>
    Boolean(activeSpacePath && s.startingBySpace[activeSpacePath]),
  );
  const promoting = useScratchpad((s) => s.promoting);
  const clearing = useScratchpad((s) => s.clearing);
  const error = useScratchpad((s) => s.error);
  const sendPrompt = useScratchpad((s) => s.sendPrompt);
  const ensureSession = useScratchpad((s) => s.ensureSession);
  const cancelTurn = useScratchpad((s) => s.cancelTurn);
  const clearSpace = useScratchpad((s) => s.clearSpace);
  const promoteSpace = useScratchpad((s) => s.promoteSpace);
  const setScratchpadConfigOption = useScratchpad((s) => s.setConfigOption);

  const sessionId = scratchpadSession?.sessionId ?? null;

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

  // THE RE-ATTACH, renderer side (ADR 0138). The store re-reads the stored rows
  // on a re-attach; the MERGE happens here, in the component, which is where both
  // sibling tenants do it (`ChatWorkspace.tsx:141` merges through
  // `mergeChatTranscript`, `TaskAssistantSidecar.tsx:99` through
  // `mergeTaskAssistantTranscript`). Without this line the re-read would land in
  // `resumedHistory` and nothing would ever render it — the exact state the
  // feature shipped in until now.
  const resumedHistory = useScratchpad((s) =>
    sessionId ? s.resumedHistory[sessionId] : undefined,
  );
  // THE FLAG IS READ BY SESSION ID, not as a bare boolean. `MessageList`'s
  // `isLoadingHistory` branch is global — it suppresses `EmptyStateFilm` for
  // whichever transcript it renders — so an app-wide flag let a Scratchpad read
  // in flight steal the empty-state film of another surface's transcript, and let
  // a `clearSpace` elsewhere un-spin a read still running. See
  // `ScratchpadStore.loadingHistoryFor` for the whole argument.
  const isLoadingHistory = useScratchpad((s) =>
    sessionId ? s.loadingHistoryFor === sessionId : false,
  );

  // THE ENTRY-TIME TRIGGER — the missing half of ADR 0138's re-attach. Everything
  // else about the re-attach existed (Rust resumes the session, the store re-reads
  // its rows, the merge below renders them) and NONE of it could run, because
  // nothing ever called `ensureSession` on entry: the pane sat blank over a
  // session that was live in Rust with its transcript in SQLite, and the only way
  // to reach the read was to SEND something first.
  //
  // It runs on MOUNT and whenever the Space changes, which is the whole user
  // story — clicking a Space shows the conversation that was already there. Three
  // properties keep it from fighting the store:
  //
  //  1. `resumedForSpace` is stamped by `ensureSession` in BOTH arms, so the
  //     marker and the transcript can never disagree, and a remount of a warm pane
  //     re-reads nothing (a send inside the same Space is not an entry).
  //  2. A send that races this effect is not disturbed: `ensureSession`'s
  //     synchronous early return for a live session never touches `inFlightStarts`,
  //     so the send's own `await ensureSession` resolves on the same session and no
  //     second Worker is spawned. The dedupe below only covers two *cold* starts.
  //  3. The fresh-start arm DOES spawn a Worker here, on purpose — "re-attach"
  //     means the Space's session is attached when you look at it, and a cold
  //     start is what a first entry into a Space costs whether or not it is paid
  //     on the tab click or on the first send. The cost is one `spawn`+`send_start`
  //     per Space per app run, and the failure mode is benign: a rejected start
  //     lands in `error`, leaves `sessionsBySpace` empty and renders the existing
  //     "Chat inside this Space" empty state rather than a spinner.
  useEffect(() => {
    if (!activeSpacePath) return;
    const st = useScratchpad.getState();
    const existing = st.sessionsBySpace[activeSpacePath];
    const isStalled = Boolean(
      existing &&
        useSessions.getState().stalled[existing.sessionId] !== undefined,
    );
    if (st.resumedForSpace[activeSpacePath] && !isStalled) return;
    entryStartPendingRef.current = true;
    void ensureSession(activeSpacePath).finally(() => {
      entryStartPendingRef.current = false;
    });
  }, [activeSpacePath, ensureSession]);

  const messages = useMemo(
    () =>
      mergeScratchpadTranscript(
        resumedHistory ?? NO_MESSAGES,
        liveMessages ?? NO_MESSAGES,
      ),
    [resumedHistory, liveMessages],
  );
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

  const [draft, setDraft] = useScopedDraft(
    activeSpacePath ? `scratchpad:${activeSpacePath}` : null,
  );
  const promptHistory = useMemo(() => sentPromptsOf(messages), [messages]);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const sessionIdRef = useRef(sessionId);
  sessionIdRef.current = sessionId;
  const activeSpacePathRef = useRef(activeSpacePath);
  activeSpacePathRef.current = activeSpacePath;
  const submittingRef = useRef(false);
  // Set by the ENTRY effect while ITS start is in flight, and used to narrow
  // `isStarting` down to the start the USER can lose. `startingBySpace` goes
  // `true` in the same synchronous `set` the effect's `ensureSession` call makes,
  // so an unconditional "locked while starting" swallowed the first send of every
  // FRESH Space: the mount locks the composer and the click is gone by the time the
  // start resolves (`handleSubmit` returns on `composerLocked`). Locking for a
  // start nobody asked for is wrong on its own terms too — the pane is empty and
  // idle, and `sendPrompt` awaits `ensureSession` itself, so a send during a cold
  // start JOINES that start through `inFlightStarts` and reaches the same session.
  // What must stay locked is a start a SEND is already waiting on, which is
  // `submittingRef`, not this.
  const entryStartPendingRef = useRef(false);

  useAutoGrowComposer(composerRef, draft);

  const composerEnabled = Boolean(activeSpacePath && !promoting && !clearing);
  // See `entryStartPendingRef`: only the ENTRY start is exempt from the lock.
  const composerLocked = Boolean(
    workingOrInTurn || (isStarting && !entryStartPendingRef.current),
  );
  const imageCapable = true;

  const {
    attachments,
    attachmentsRef,
    handlePaste,
    handleDrop,
    handleAttachClick,
    removeAttachment,
    clearAll,
  } = useChatAttachments({
    setDraft,
    setError: setAttachmentError,
    draftRef,
    activeSessionIdRef: sessionIdRef,
    composerRef,
    imageCapable,
    composerEnabled,
  });
  const hasImages = attachments.some(isImageAttachment) && imageCapable;
  const hasFileAttachments = attachments.some(isFileAttachment);
  const hasSendable = hasSendableAttachments(attachments, imageCapable);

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

  const canPromote = Boolean(activeSpacePath && !promoting && !clearing);
  const canClear = Boolean(activeSpacePath && !promoting && !clearing);

  const handleSubmit = useCallback(async () => {
    if (
      submittingRef.current ||
      !activeSpacePath ||
      !composerEnabled ||
      composerLocked
    ) {
      return;
    }
    const capturedDraft = draftRef.current;
    const trimmed = capturedDraft.trim();
    // THE MARKER GUARD, and only its NON-EMPTY half speaks (card #101) — the same
    // three guards, the same line. An empty draft stays a silent no-op.
    //
    // THIS SURFACE'S VISIBLE LINE IS `attachmentError`, and it is the closest
    // thing it has: the Scratchpad pane has no transcript of its own to write a
    // Client-authored line into (`addSystemLine` needs a session row, and there
    // may be none yet — a cold Space has no session until the first send), and
    // `attachmentError` already renders through `IpcErrorLine` in BOTH branches of
    // this component's JSX. The wording is chosen to read correctly there.
    //
    // ⚠️ AND IT HAS TO BE THE LINE THAT IS TRUE HERE, which is the (b) one.
    // `imageCapable` above is a hard-coded `true`, so `!hasImages` on this
    // surface can ONLY mean "nothing is staged" — and this surface is the one
    // where the old wording was most plainly wrong: a cold Space has no session
    // row at all, so "this session's agent cannot receive images" was a claim
    // about a session that does not exist, while attaching an image WOULD have
    // fixed the prompt. It cannot distinguish the two causes (no session to read
    // capabilities off), so it says what is observable in both: no image is
    // attached, and attaching one is the fix. See `IpcErrorLine.tsx`.
    if (!hasImages && !hasFileAttachments && trimmed !== "" && draftIsMarkerOnly(trimmed)) {
      setAttachmentError(MARKER_ONLY_REFUSED_NOTHING_STAGED);
      return;
    }
    if (!hasImages && !hasFileAttachments && trimmed === "") return;

    const targetSpacePath = activeSpacePath;
    // THE REFUSAL'S SLOT IS SPENT HERE — one line, and the placement is forced by
    // measurement rather than taste.
    //
    // WHY IT IS NEEDED: the only other `null` clear on this slot sat in the send
    // TAIL, below a successful image read — which the marker-only refusal
    // `return`s before ever reaching. So the sentence stayed in the
    // destructive-ink slot reserved for "Failed to read an attached image" until
    // something reached that tail.
    //
    // WHY IT IS NOT AT THE TOP OF THE FUNCTION: the two guards above `return`
    // BEFORE this point, and they are the two no-ops. An empty draft cannot even
    // be submitted (`ComposerRow` disables Send on `draft.trim() === "" &&
    // !hasImages`), and a locked composer must not be answered. Clearing above
    // them would put a `set` on both, re-rendering the pane for a click that did
    // nothing. The composer's comment says "cleared at the top of the next
    // submit"; the honest form of that rule for a pane whose no-ops return early
    // is "at the top of the next submit THIS PANE ACTS ON".
    //
    // WHAT IT FIXES, exactly: a submit that ACTS and returns BEFORE the tail — a
    // Composer command, consumed by ADR 0044 and never sent — used to leave the
    // marker refusal on screen underneath the user's fresh command. It is pinned
    // by "a marker refusal is spent by a submit that ACTS and never reaches the
    // send tail", which is RED without this line. A plain-prose send was already
    // cleared by the tail, before it awaited anything.
    //
    // WHAT IT DOES NOT FIX: a refusal followed by a submit that reaches the tail
    // and then fails an image read is overwritten with "Failed to read an attached
    // image". That is a real failure's line in a real failure's slot, so it is
    // left alone rather than given a second slot the way `ChatComposer` does.
    //
    // The store's own `error` still outranks this slot at both render sites
    // (`error ?? attachmentError`), so a scratchpad-level error is never masked.
    setAttachmentError(null);
    submittingRef.current = true;
    try {
      const command = parseComposerCommand(trimmed);
      if (command) {
        setDraft("");
        setPicker(null);
        if (command.name === "compact" && sessionId) {
          const live = await compactSession(sessionId, command.args || null);
          if (!live) {
            useSessions
              .getState()
              .addSystemLine(
                sessionId,
                "Nothing to compact — this session is not open.",
              );
          }
        }
        return;
      }

      const imageAttachments = attachments.filter(isImageAttachment);
      const fileAttachments = attachments.filter(isFileAttachment);
      let readImages: { id: string; ref: ImageRef }[] = [];
      if (hasImages) {
        try {
          const read = await Promise.all(
            imageAttachments.map(async (att) => ({
              id: att.id,
              name: att.filename,
              mimeType: att.mimeType,
              sizeBytes: att.sizeBytes,
              data: await readAttachmentAsBase64(att),
            })),
          );
          if (
            activeSpacePathRef.current !== targetSpacePath ||
            draftRef.current !== capturedDraft
          ) {
            return;
          }
          const liveIds = new Set(attachmentsRef.current.map((a) => a.id));
          readImages = read
            .filter((i) => liveIds.has(i.id))
            .map(({ id, name, mimeType, sizeBytes, data }) => ({
              id,
              ref: { name, mimeType, sizeBytes, data },
            }));
        } catch {
          if (activeSpacePathRef.current === targetSpacePath) {
            setAttachmentError("Failed to read an attached image");
          }
          return;
        }
      }

      const liveIdsAfter = new Set(attachmentsRef.current.map((a) => a.id));
      const reconciledFiles = fileAttachments.filter((f) =>
        liveIdsAfter.has(f.id),
      );
      if (
        readImages.length === 0 &&
        reconciledFiles.length === 0 &&
        !trimmed
      ) {
        return;
      }

      const expanded = await expandDraftMentions({
        rawText: trimmed,
        skills,
        agents,
        tasks,
        catalogIsCold: () =>
          useTasks.getState().boardsBySpace[targetSpacePath] === undefined,
        ensureTaskCatalog: async () => {
          if (
            useTasks.getState().boardsBySpace[targetSpacePath] !== undefined
          ) {
            return null;
          }
          try {
            return flattenBoard(await getBoard(targetSpacePath));
          } catch {
            return null;
          }
        },
      });
      if (
        activeSpacePathRef.current !== targetSpacePath ||
        draftRef.current !== capturedDraft
      ) {
        return;
      }

      // The mention/catalog read is the last await before the payload is built.
      // Re-read BOTH attachment kinds here: a thumbnail or file chip can be
      // removed while that read is pending, and the earlier reconciliation is
      // then stale by the time `attachFileBlocks` / `sendPrompt` runs.
      const liveIdsAtSend = new Set(attachmentsRef.current.map((a) => a.id));
      const finalFiles = fileAttachments.filter((f) => liveIdsAtSend.has(f.id));
      const finalImages = readImages
        .filter((image) => liveIdsAtSend.has(image.id))
        .map((image) => image.ref);
      const finalText = attachFileBlocks(expanded, finalFiles);
      setAttachmentError(null);
      setDraft("");
      setPicker(null);
      if (finalImages.length > 0 || finalFiles.length > 0) {
        clearAll();
      }
      if (finalImages.length > 0) {
        await sendPrompt(targetSpacePath, finalText, finalImages);
      } else {
        await sendPrompt(targetSpacePath, finalText);
      }
    } finally {
      submittingRef.current = false;
    }
  }, [
    activeSpacePath,
    agents,
    attachments,
    attachmentsRef,
    clearAll,
    composerEnabled,
    composerLocked,
    hasFileAttachments,
    hasImages,
    sendPrompt,
    sessionId,
    skills,
    tasks,
  ]);

  const handlePromote = useCallback(async () => {
    if (!activeSpacePath || !canPromote) return;
    const promotedId = await promoteSpace(activeSpacePath);
    if (promotedId) {
      onPromotedToSession?.();
    }
  }, [activeSpacePath, canPromote, promoteSpace, onPromotedToSession]);

  const handleClear = useCallback(() => {
    if (!activeSpacePath || !canClear) return;
    setDraft("");
    setAttachmentError(null);
    clearAll();
    void clearSpace(activeSpacePath);
  }, [activeSpacePath, canClear, clearAll, clearSpace, setDraft]);

  const handleSetConfigOption = useCallback(
    async (optionId: string, value: string) => {
      if (!activeSpacePath) return;
      await setScratchpadConfigOption(activeSpacePath, optionId, value);
    },
    [activeSpacePath, setScratchpadConfigOption],
  );

  return (
    <SpaceCwdProvider cwd={activeSpacePath}>
      <div className="flex min-w-0 flex-1 flex-col">
        <main
          data-testid="scratchpad-workspace"
          className="relative m-1 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-[20px] bg-chat"
        >
          {emptyStateAnimation !== "off" && (
            <AsciiPlasma
              setting={emptyStateAnimation}
              paused={messages.length > 0}
              offText=""
            />
          )}
          {activeSpacePath && (
            <div
              data-testid="scratchpad-floating-bar"
              className="relative z-20 shrink-0 px-3 pb-1 pt-3"
            >
              <div className="flex w-full items-center justify-between gap-3 rounded-full border border-m3-outline-variant/70 bg-popover/85 px-4 py-1.5 shadow-sm backdrop-blur-md">
                <p className="min-w-0 truncate text-ui-sm text-foreground-subtle">
                  Nothing here is saved to your session list unless you click Save Session.
                </p>
                <div className="flex shrink-0 items-center gap-1.5">
                  <Button
                    type="button"
                    variant="tonal"
                    size="sm"
                    className="h-7 gap-1.5 px-3"
                    disabled={!canPromote}
                    onClick={() => void handlePromote()}
                    data-testid="scratchpad-promote"
                  >
                    <BookmarkPlusIcon className="size-3.5" />
                    Save Session
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    className="size-7 text-foreground-subtle hover:bg-surface-hover hover:text-destructive"
                    disabled={!canClear}
                    onClick={handleClear}
                    data-testid="scratchpad-clear"
                    aria-label="Delete session"
                    title="Delete session"
                  >
                    <Trash2Icon className="size-3.5" />
                  </Button>
                </div>
              </div>
            </div>
          )}
          {!activeSpacePath ? (
            <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-1.5 px-6 text-center">
              <p className="text-ui-base text-foreground-subtle">
                Select a Space to start a New Session.
              </p>
            </div>
          ) : sessionId === null ||
            (messages.length === 0 &&
              !isLoadingHistory &&
              !hasPendingRequest &&
              !workingOrInTurn) ? (
            <div className="relative z-10 flex min-h-0 flex-1 flex-col items-center justify-center overflow-hidden px-6 text-center">
              <div className="rounded-2xl border border-m3-outline-variant/60 bg-popover/80 px-5 py-3.5 backdrop-blur-md">
                <p className="text-ui-base text-foreground-subtle">
                  Chat inside this Space — explore, ask questions, or prototype freely.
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
                compacting={compacting}
                turnDiffs={turnDiffs}
                stopReason={stopReason}
                hasMore={false}
                loadingMore={false}
                isLoadingHistory={isLoadingHistory}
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
          <WorkingIndicator
            agentState={agentState}
            workingOrInTurn={showWorking}
            compacting={compacting}
            spinnerStyle={spinnerStyle}
            quip={quip}
            variant="floating"
          />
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
          hasImages={hasSendable}
          testId="scratchpad-composer"
          ariaLabel="Scratchpad message"
          showStop={showWorking}
          onStop={() => activeSpacePath && void cancelTurn(activeSpacePath)}
          promptHistory={promptHistory}
          historyScopeKey={activeSpacePath}
          sessionId={sessionId}
          configOptionsOverride={scratchpadSession?.configOptions ?? null}
          onSetConfigOption={activeSpacePath ? handleSetConfigOption : undefined}
          allowExternalHarnesses={true}
        />
      </div>
      <SidePane
        sessionId={sessionId}
        storedTitleOverride="New Session"
        messagesOverride={messages}
      />
    </SpaceCwdProvider>
  );
}
