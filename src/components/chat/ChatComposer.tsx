import { useRef, useState, type RefObject } from "react";
import { dirPartOfOutsideQuery, isOutsideSpaceQuery } from "../../lib/skills";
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

export interface ChatComposerProps {
  agentState?: "working" | "idle" | "blocked";
  workingOrInTurn?: boolean;
  compacting?: string;
  draft?: string;
  onDraftChange?: (value: string) => void;
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  /** A rewind (Resend / Edit) is in flight for this chat. */
  rewinding?: boolean;
}

export default function ChatComposer({
  agentState,
  workingOrInTurn,
  compacting,
  draft: controlledDraft,
  onDraftChange,
  textareaRef: externalRef,
  rewinding = false,
}: ChatComposerProps = {}) {
  const activeSessionId = useChat((s) => s.activeSessionId);
  const workspaceDir = useChat((s) => s.workspaceDir);
  const sendPrompt = useChat((s) => s.sendPrompt);
  const cancelTurn = useChat((s) => s.cancelTurn);
  const isLoading = useChat((s) => s.loading);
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
  const [, setAttachmentError] = useState<string | null>(null);

  useAutoGrowComposer(textareaRef, draft);

  const composerEnabled = !isLoading && !rewinding;
  const composerLocked = inTurn;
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
    composerRef: textareaRef,
    imageCapable,
    composerEnabled,
  });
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
    const trimmed = draft.trim();
    if (!trimmed || inTurn || isLoading || rewinding) return;
    setDraft("");
    setPicker(null);
    await sendPrompt(trimmed);
  };

  return (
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
    />
  );
}
