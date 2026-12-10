import { useRef, useState, type RefObject } from "react";
import {
  draftIsMarkerOnly,
  readAttachmentAsBase64,
  type ImageRef,
} from "../../lib/chatAttachments";
import { parseComposerCommand } from "../../lib/composerCommands";
import { expandDraftMentions } from "../../lib/expandComposerDraft";
import { dirPartOfOutsideQuery, isOutsideSpaceQuery } from "../../lib/skills";
import { compactSession } from "../../lib/tauri";
import { useAutoGrowComposer } from "../../hooks/useAutoGrowComposer";
import { useChatAttachments } from "../../hooks/useChatAttachments";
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
import { useChat } from "../../store/chat";
import { useSessions } from "../../store/sessions";
import { useSettings } from "../../store/settings";
import ComposerRow from "./ComposerRow";
import { IpcErrorLine, MARKER_ONLY_REFUSED_NOTHING_STAGED } from "../IpcErrorLine";

export interface ChatComposerProps {
  /** Override the target session id (e.g. Chat Scratchpad); defaults to `useChat.activeSessionId`. */
  sessionId?: string | null;
  /** Override the loading lock (e.g. Chat Scratchpad); defaults to `useChat.loading`. */
  loading?: boolean;
  /** Override the prompt sender (e.g. Chat Scratchpad); defaults to `useChat.sendPrompt`. */
  onSendPrompt?: (text: string, images?: ImageRef[]) => Promise<void>;
  /** Override the turn canceller (e.g. Chat Scratchpad); defaults to `useChat.cancelTurn`. */
  onCancelTurn?: () => Promise<void>;
  agentState?: "working" | "idle" | "blocked";
  workingOrInTurn?: boolean;
  compacting?: string;
  draft?: string;
  onDraftChange?: (value: string) => void;
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  /** Restores persisted images on Edit rewind into this composer's staged attachments. */
  restoreImagesRef?: RefObject<((images: ReadonlyArray<ImageRef>) => void) | null>;
  /** A rewind (Resend / Edit) is in flight for this chat. */
  rewinding?: boolean;
  promptHistory?: readonly string[];
  historyScopeKey?: string | null;
}

export default function ChatComposer({
  sessionId: sessionIdOverride,
  loading: loadingOverride,
  onSendPrompt,
  onCancelTurn,
  agentState,
  workingOrInTurn,
  compacting,
  draft: controlledDraft,
  onDraftChange,
  textareaRef: externalRef,
  restoreImagesRef,
  rewinding = false,
  promptHistory,
  historyScopeKey = null,
}: ChatComposerProps = {}) {
  const storeActiveSessionId = useChat((s) => s.activeSessionId);
  const activeSessionId =
    sessionIdOverride !== undefined ? sessionIdOverride : storeActiveSessionId;
  const workspaceDir = useChat((s) => s.workspaceDir);
  const storeSendPrompt = useChat((s) => s.sendPrompt);
  const storeCancelTurn = useChat((s) => s.cancelTurn);
  const sendPrompt = onSendPrompt ?? storeSendPrompt;
  const cancelTurn = onCancelTurn ?? storeCancelTurn;
  const storeLoading = useChat((s) => s.loading);
  const isLoading = loadingOverride ?? storeLoading;
  const inTurn = useSessions((s) =>
    activeSessionId ? Boolean(s.inTurn[activeSessionId]) : false,
  );
  const effectiveWorkingOrInTurn = workingOrInTurn ?? inTurn;
  const configuredSpinnerStyle = useSettings(
    (s) => s.settings?.spinnerStyle ?? "random",
  );
  const quip = useSpinQuip(effectiveWorkingOrInTurn);
  const spinnerStyle = useSpinnerStyle(configuredSpinnerStyle, quip);

  const [uncontrolledDraft, setUncontrolledDraft] = useState("");
  const draft = controlledDraft ?? uncontrolledDraft;
  const setDraft = onDraftChange ?? setUncontrolledDraft;
  const internalRef = useRef<HTMLTextAreaElement>(null);
  const textareaRef = externalRef ?? internalRef;
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const sessionIdRef = useRef(activeSessionId);
  sessionIdRef.current = activeSessionId;
  const submittingRef = useRef(false);
  // `attachmentError` is UNREAD in this component and stays that way: this surface
  // renders no error line at all (its `IpcErrorLine` lives in `ChatWorkspace`, fed
  // by the Chat store), so the cell exists only to satisfy
  // `useChatAttachments`'s `setError` — the same shape it has had.
  const [, setAttachmentError] = useState<string | null>(null);
  // THE REFUSAL'S OWN SLOT, and it is NOT `attachmentError`: that one is
  // `IpcErrorLine`'s destructive ink, and this is not an error — the Client
  // refused on purpose, exactly as the locked fork's `/compact` case does. It is
  // cleared at the top of the next submit, so a stale line can never outlive the
  // refusal that earned it.
  //
  // A SECOND SURFACE HAS THE SAME PROBLEM AND SOLVES IT DIFFERENTLY, deliberately:
  // `ScratchpadWorkspace` renders the line through `attachmentError` (it has no
  // slot of its own), so it clears that shared slot once a submit gets past the
  // guards instead of keeping a separate cell. Same rule, different shape, because
  // the two panes do not share a slot to clear.
  //
  // AND IT IS NOT THE ONLY REASON THIS SURFACE SHOWS THE LINE TWICE: the
  // transcript row below (`addSystemLine`, the `/compact` precedent) and this
  // in-composer line are both the refusal, on purpose — the transcript is the
  // record of the send that did not happen, and the in-composer line is what sits
  // next to the draft the user is about to fix. `ScratchpadWorkspace` has no
  // transcript channel at all (a cold Space has no session row yet), so it renders
  // the line ONCE, through its error slot.
  const [refusal, setRefusal] = useState<string | null>(null);

  useAutoGrowComposer(textareaRef, draft);

  const composerEnabled = !isLoading && !rewinding;
  const composerLocked = inTurn;
  const imageCapable = true;

  const {
    attachments,
    attachmentsRef,
    handlePaste,
    handleDrop,
    handleAttachClick,
    removeAttachment,
    clearAll,
    restorePersistedImages,
  } = useChatAttachments({
    setDraft,
    setError: setAttachmentError,
    draftRef,
    activeSessionIdRef: sessionIdRef,
    composerRef: textareaRef,
    imageCapable,
    composerEnabled,
  });
  if (restoreImagesRef) {
    restoreImagesRef.current = restorePersistedImages;
  }
  const hasImages = attachments.length > 0 && imageCapable;

  const [picker, setPicker] = useState<MentionPickerState | null>(null);
  const { skills, agents, files, tasks } = useMentionCatalogs(
    workspaceDir,
    false,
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
      composerRef: textareaRef,
      picker,
      setPicker,
      skills,
      agents,
      tasks,
      files,
      completion,
    });

  const submit = async () => {
    if (submittingRef.current || inTurn || isLoading || rewinding) return;
    // A previous refusal is spent as soon as a new submit starts.
    setRefusal(null);
    const capturedDraft = draftRef.current;
    const trimmed = capturedDraft.trim();
    // THE MARKER GUARD, and only its NON-EMPTY half speaks (card #101). An empty
    // draft stays a silent no-op — there is nothing to explain. A marker-only
    // draft used to return here with no send, no line and no feedback, so the
    // prompt appeared to vanish; it now gets the visible line the locked fork's
    // `/compact` case set the precedent for, and the draft is left alone so the
    // same Enter works once the reason is gone.
    //
    // ⚠️ THIS SURFACE CAN ONLY REACH ONE OF THE TWO CAUSES, and the line it shows
    // has to be the one that is true. `imageCapable` above is a hard-coded
    // `true`, so `hasImages` here reduces to `attachments.length > 0` and
    // `!hasImages` can ONLY mean "nothing is staged". The agent-capability line
    // ("this session's agent cannot receive images") would therefore be a claim
    // this surface cannot support — and it is FALSE here, because attaching an
    // image would in fact work. `ChatStream` — the other caller of this component
    // — does hold a real capability and passes it as the `imageCapable` PROP,
    // which this component does not read for staging; it is not the session's
    // agent's capability either, so it is not a substitute for cause (a) either.
    // What IS observable at both callers is that no image is attached, so that is
    // what the line says. See the two constants' doc in `IpcErrorLine.tsx`.
    if (!hasImages && trimmed !== "" && draftIsMarkerOnly(trimmed)) {
      if (activeSessionId) {
        useSessions
          .getState()
          .addSystemLine(activeSessionId, MARKER_ONLY_REFUSED_NOTHING_STAGED);
      }
      setRefusal(MARKER_ONLY_REFUSED_NOTHING_STAGED);
      return;
    }
    if (!hasImages && trimmed === "") return;

    const targetSessionId = activeSessionId;
    submittingRef.current = true;
    try {
      const command = parseComposerCommand(trimmed);
      if (command) {
        setDraft("");
        setPicker(null);
        if (command.name === "compact" && targetSessionId) {
          const live = await compactSession(
            targetSessionId,
            command.args || null,
          );
          if (!live) {
            useSessions
              .getState()
              .addSystemLine(
                targetSessionId,
                "Nothing to compact — this session is not open.",
              );
          }
        }
        return;
      }

      let images: ImageRef[] | undefined;
      if (hasImages) {
        try {
          const read = await Promise.all(
            attachments.map(async (att) => ({
              id: att.id,
              name: att.filename,
              mimeType: att.mimeType,
              sizeBytes: att.sizeBytes,
              data: await readAttachmentAsBase64(att),
            })),
          );
          if (
            // THE DISPLAYED TARGET, NOT THE LISTED CHAT'S FIELD. This component
            // is generic (`ChatStream` and the Scratchpad composer both mount
            // it): when the Scratchpad composer runs, `activeSessionId` is a
            // DIFFERENT id or null, so comparing against the store field made
            // every scratchpad submit with staged images fail here and the
            // prompt silently dropped (Greptile #271). `targetSessionId` IS the
            // displayed session — the same value the send below targets.
            targetSessionId !== sessionIdRef.current ||
            draftRef.current !== capturedDraft
          ) {
            return;
          }
          const liveIds = new Set(attachmentsRef.current.map((a) => a.id));
          const reconciled = read.filter((i) => liveIds.has(i.id));
          if (reconciled.length === 0) {
            if (!trimmed || draftIsMarkerOnly(trimmed)) return;
          } else {
            images = reconciled.map(({ name, mimeType, sizeBytes, data }) => ({
              name,
              mimeType,
              sizeBytes,
              data,
            }));
          }
        } catch {
          // The displayed target, same reason as the guard above.
          if (targetSessionId === sessionIdRef.current) {
            setAttachmentError("Failed to read an attached image");
          }
          return;
        }
      }

      const expanded = await expandDraftMentions({
        rawText: trimmed,
        skills,
        agents,
        tasks,
      });
      if (
        // THE DISPLAYED TARGET, not `useChat.getState().activeSessionId`: this
        // component serves the Scratchpad composer too, whose session is NOT
        // the listed chat's `activeSessionId` (Greptile #271). `sessionIdRef`
        // tracks the displayed id across renders, so a user switch mid-await
        // still aborts the send.
        targetSessionId !== sessionIdRef.current ||
        draftRef.current !== capturedDraft
      ) {
        return;
      }

      setAttachmentError(null);
      setDraft("");
      setPicker(null);
      if (images && images.length > 0) {
        clearAll();
        await sendPrompt(expanded, images);
      } else {
        await sendPrompt(expanded);
      }
    } finally {
      submittingRef.current = false;
    }
  };

  return (
    <>
      {/* The refusal's visible line (card #101). Above the island rather than
          inside it, so the composer's own box and its two-button row keep the
          geometry every existing pin asserts. */}
      <IpcErrorLine error={refusal} className="mb-1 px-3" />
      <ComposerRow
      composerRef={textareaRef}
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
      send={submit}
      composerEnabled={composerEnabled}
      composerLocked={composerLocked}
      imageCapable={imageCapable}
      hasImages={hasImages}
      agentState={agentState}
      workingOrInTurn={effectiveWorkingOrInTurn}
      compacting={compacting}
      spinnerStyle={spinnerStyle}
      quip={quip}
      testId="chat-composer"
      ariaLabel="Chat message"
      sendAriaLabel="Send message"
      showStop={inTurn}
      onStop={() => void cancelTurn()}
      promptHistory={promptHistory}
      historyScopeKey={historyScopeKey}
      />
    </>
  );
}
