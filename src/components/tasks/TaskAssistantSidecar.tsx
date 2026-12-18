import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Bot,
  CircleQuestionMarkIcon,
  Maximize2,
  Minimize2,
  Minus,
} from "lucide-react";
import { useAutoGrowComposer } from "../../hooks/useAutoGrowComposer";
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
import { sentPromptsOf } from "../../hooks/usePromptHistory";
import { sessionStatusOf } from "../../hooks/useSessionStatus";
import { useSpinQuip } from "../../hooks/useSpinQuip";
import { useSpinnerStyle } from "../../hooks/useSpinnerStyle";
import {
  draftIsMarkerOnly,
  readAttachmentAsBase64,
  type ImageRef,
} from "../../lib/chatAttachments";
import { expandDraftMentions } from "../../lib/expandComposerDraft";
import { describeIpcError } from "../../lib/ipcError";
import type { Message } from "../../lib/sessionTypes";
import { dirPartOfOutsideQuery, isOutsideSpaceQuery } from "../../lib/skills";
import type { UserMessage } from "../../lib/transcriptRewind";
import { rewindTranscriptToUserMessage } from "../../store/transcriptRewind";
import { getBoard, type TaskAssistantSessionRecord } from "../../lib/tauri";
import { useSettings } from "../../store/settings";
import { useTasks } from "../../store/tasks";
import {
  usePermissions,
  type PermissionPromptData,
} from "../../store/permissions";
import {
  useInteractive,
  type InteractiveRequestData,
} from "../../store/interactive";
import { useSessions } from "../../store/sessions";
import {
  mergeTaskAssistantTranscript,
  useTaskAssistant,
} from "../../store/taskAssistant";
import { groupConsecutiveFileWrites } from "../../lib/toolGroups";
import {
  FLOATING_ASSISTANT_EXPANDED_CLASS,
  FLOATING_ASSISTANT_WINDOW_CLASS,
} from "../FloatingAssistantShell";
import ComposerRow from "../chat/ComposerRow";
import { IpcErrorLine, MARKER_ONLY_REFUSED_NOTHING_STAGED } from "../IpcErrorLine";
import { TranscriptUnitList } from "../chat/TranscriptUnitList";
import { MutedCaption } from "../MutedCaption";
import PermissionPrompt from "../PermissionPrompt";
import { SpaceCwdProvider } from "../SpaceCwd";
import { BrailleSpinner } from "../ui/braille-spinner";
import { Button } from "../ui/button";

const EMPTY_MESSAGES: Message[] = [];
const EMPTY_SESSIONS: TaskAssistantSessionRecord[] = [];
const EMPTY_PROMPTS: PermissionPromptData[] = [];
const EMPTY_REQUESTS: InteractiveRequestData[] = [];

function sessionOptionLabel(sess: TaskAssistantSessionRecord): string {
  const title = sess.title?.trim();
  if (title) return title;
  const shortId = sess.sessionId.slice(0, 12);
  const time = new Date(sess.createdAt).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });
  return `${shortId} (${time})`;
}

export interface TaskAssistantSidecarProps {
  spacePath: string | null;
}

export default function TaskAssistantSidecar({
  spacePath,
}: TaskAssistantSidecarProps) {
  const setSidecarOpen = useTaskAssistant((s) => s.setSidecarOpen);
  const activeSessionId = useTaskAssistant((s) =>
    spacePath ? (s.activeSessionBySpace[spacePath] ?? null) : null,
  );
  const sessions = useTaskAssistant((s) =>
    spacePath ? (s.sessionsBySpace[spacePath] ?? EMPTY_SESSIONS) : EMPTY_SESSIONS,
  );
  const historyMessages = useTaskAssistant((s) =>
    activeSessionId ? s.resumedHistory[activeSessionId] : undefined,
  );
  const error = useTaskAssistant((s) =>
    spacePath ? (s.errorBySpace[spacePath] ?? null) : null,
  );
  const loadSessions = useTaskAssistant((s) => s.loadSessions);
  const sendPrompt = useTaskAssistant((s) => s.sendPrompt);

  const liveMessages = useSessions((s) =>
    activeSessionId ? s.messages[activeSessionId] : undefined,
  );
  const isInTurn = useSessions((s) =>
    activeSessionId ? Boolean(s.inTurn[activeSessionId]) : false,
  );
  const pendingPrompts = usePermissions((s) =>
    activeSessionId
      ? (s.prompts[activeSessionId] ?? EMPTY_PROMPTS)
      : EMPTY_PROMPTS,
  );
  const pendingRequests = useInteractive((s) =>
    activeSessionId
      ? (s.requests[activeSessionId] ?? EMPTY_REQUESTS)
      : EMPTY_REQUESTS,
  );
  const childGates = useChildGates(activeSessionId);
  const status = sessionStatusOf({
    // A sidecar session is INVISIBLE to `useSessions`' live list by construction —
    // `list_sessions` retains it out through a `TenantFilter` whose `session_ids` is
    // `hidden_space_session_ids()` (Task Assistant + Scratchpad,
    // `storage/db/scratchpad.rs:242`), so `useSessionStatus`'s `isLive` term would read
    // false mid-turn and the spinner would never appear. `sessionStatusOf` itself is the
    // ONE precedence rule and is what must not be re-spelled; `isLive: true` is the
    // honest input here because the sidecar is showing the session NOW (ADR 0134; the
    // plan's decision D-1/D-2).
    isLive: true,
    inTurn: isInTurn,
    prompts: pendingPrompts,
    requests: pendingRequests,
    childGateCount: childGates.length,
  });

  const [draft, setDraft] = useState("");
  const [expanded, setExpanded] = useState(false);
  const [rewinding, setRewinding] = useState(false);
  const [rewindError, setRewindError] = useState<string | null>(null);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const [picker, setPicker] = useState<MentionPickerState | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const activeSessionIdRef = useRef(activeSessionId);
  activeSessionIdRef.current = activeSessionId;
  const scrollEndRef = useRef<HTMLDivElement>(null);
  useAutoGrowComposer(textareaRef, draft);

  const composerEnabled = Boolean(spacePath);
  const composerLocked = Boolean(isInTurn || rewinding);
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
    activeSessionIdRef,
    composerRef: textareaRef,
    imageCapable,
    composerEnabled,
  });
  const hasImages = attachments.length > 0 && imageCapable;

  const { skills, agents, files, tasks } = useMentionCatalogs(
    spacePath,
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
      composerRef: textareaRef,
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
  const quip = useSpinQuip(isInTurn && status === "running");
  const spinnerStyle = useSpinnerStyle(configuredSpinnerStyle, quip);

  useEffect(() => {
    if (!spacePath) return;
    void loadSessions(spacePath);
  }, [spacePath, loadSessions]);

  const messages = useMemo(
    () =>
      mergeTaskAssistantTranscript(
        historyMessages ?? EMPTY_MESSAGES,
        liveMessages ?? EMPTY_MESSAGES,
      ),
    [historyMessages, liveMessages],
  );
  const units = useMemo(() => groupConsecutiveFileWrites(messages), [messages]);

  const promptHistory = useMemo(() => sentPromptsOf(messages), [messages]);

  useEffect(() => {
    scrollEndRef.current?.scrollIntoView?.({ block: "end" });
  }, [messages.length, pendingPrompts.length]);

  const submit = async (): Promise<void> => {
    const trimmed = draftRef.current.trim();
    // `rewinding` joins the guard: a send during a rewind would hit a session whose
    // live worker is being restarted (Greptile #255 P1: sending overlaps the rewind).
    if (!spacePath || isInTurn || rewinding) return;
    if (!hasImages && trimmed !== "" && draftIsMarkerOnly(trimmed)) {
      setAttachmentError(MARKER_ONLY_REFUSED_NOTHING_STAGED);
      return;
    }
    if (!hasImages && trimmed === "") return;

    setAttachmentError(null);
    if (!hasImages && !/[$@#]/.test(trimmed)) {
      setDraft("");
      setPicker(null);
      void sendPrompt(spacePath, trimmed);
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
        const liveIds = new Set(attachmentsRef.current.map((a) => a.id));
        const reconciled = read.filter((i) => liveIds.has(i.id));
        if (reconciled.length > 0) {
          images = reconciled.map(({ name, mimeType, sizeBytes, data }) => ({
            name,
            mimeType,
            sizeBytes,
            data,
          }));
        }
      } catch {
        setAttachmentError("Failed to read an attached image");
        return;
      }
    }

    const targetSpace = spacePath;
    const expandedText = trimmed
      ? await expandDraftMentions({
          rawText: trimmed,
          skills,
          agents,
          tasks,
          catalogIsCold: () =>
            useTasks.getState().boardsBySpace[targetSpace] === undefined,
          ensureTaskCatalog: async () => {
            if (useTasks.getState().boardsBySpace[targetSpace] !== undefined) {
              return null;
            }
            try {
              return flattenBoard(await getBoard(targetSpace));
            } catch {
              return null;
            }
          },
        })
      : "";

    setDraft("");
    setPicker(null);
    clearAll();
    if (images && images.length > 0) {
      void sendPrompt(spacePath, expandedText, {
        images,
        displayText: trimmed || expandedText,
      });
    } else if (expandedText !== trimmed) {
      void sendPrompt(spacePath, expandedText, { displayText: trimmed });
    } else {
      void sendPrompt(spacePath, trimmed);
    }
  };

  // The Space on screen, read LIVE after an await. A handler's closure is the value
  // from the render that created it, so it cannot see a Space switch that happened
  // during the rewind; this ref is re-synced every render (the same pattern as
  // `ChatStream`'s `activeSessionIdRef`).
  const spacePathRef = useRef(spacePath);
  spacePathRef.current = spacePath;

  // True while the rewound session is STILL the one this sidecar is showing: the
  // Space on screen is the Space the rewind started in, and that Space's live
  // selection is still the session the rewind targeted. A Space switch and a
  // session switch both make it false.
  const stillTargeted = (targetSpacePath: string, targetSessionId: string): boolean =>
    spacePathRef.current === targetSpacePath &&
    (useTaskAssistant.getState().activeSessionBySpace[targetSpacePath] ?? null) ===
      targetSessionId;

  const handleEditUserMessage = useCallback(
    async (msg: UserMessage) => {
      if (!activeSessionId || !spacePath || isInTurn || rewinding) return;
      // Captured BEFORE the await; `stillTargeted` checks them against the live state.
      const targetSessionId = activeSessionId;
      const targetSpacePath = spacePath;
      setRewinding(true);
      setRewindError(null);
      try {
        const res = await rewindTranscriptToUserMessage(targetSessionId, messages, msg);
        if (!res || !stillTargeted(targetSpacePath, targetSessionId)) return;
        setDraft(res.editableText);
        requestAnimationFrame(() => textareaRef.current?.focus());
      } catch (e) {
        setRewindError(describeIpcError(e));
      } finally {
        setRewinding(false);
      }
    },
    [activeSessionId, spacePath, isInTurn, rewinding, messages],
  );

  const handleResendUserMessage = useCallback(
    async (msg: UserMessage) => {
      if (!activeSessionId || !spacePath || isInTurn || rewinding) return;
      const targetSessionId = activeSessionId;
      const targetSpacePath = spacePath;
      setRewinding(true);
      setRewindError(null);
      try {
        const res = await rewindTranscriptToUserMessage(targetSessionId, messages, msg);
        // `sendPrompt` resolves the session from the LIVE per-Space selection, so the
        // guard must hold or the prompt lands in the session the user switched to.
        if (!res || !stillTargeted(targetSpacePath, targetSessionId)) return;
        await sendPrompt(targetSpacePath, res.resendText);
      } catch (e) {
        setRewindError(describeIpcError(e));
      } finally {
        setRewinding(false);
      }
    },
    [activeSessionId, spacePath, isInTurn, rewinding, messages, sendPrompt],
  );

  const activeSession = useMemo(
    () => sessions.find((s) => s.sessionId === activeSessionId) ?? null,
    [sessions, activeSessionId],
  );
  const activeSessionLabel = activeSession
    ? sessionOptionLabel(activeSession)
    : "New session";

  return (
    <SpaceCwdProvider cwd={spacePath}>
      <aside
        data-testid="task-assistant-sidecar"
        aria-label="Task Assistant"
        className={
          expanded
            ? FLOATING_ASSISTANT_EXPANDED_CLASS
            : FLOATING_ASSISTANT_WINDOW_CLASS
        }
      >
        <header className="flex shrink-0 items-center gap-2 border-b border-m3-outline-variant/60 px-4 py-2.5">
          {/* THE LEADING SLOT IS A STATUS SLOT, NOT A NAME. The header used to print
            "Task Assistant" in here — the name of a surface the user opened themselves,
            and the region already says it out loud through the `<aside>`'s
            `aria-label="Task Assistant"` (which is what the tests query, not text).
            What the slot did NOT say was whether anything is happening: the only cue
            was the word "Working…" down in the composer caption, and text does not read
            as activity. So the slot now carries the session's `status` instead.

            WHY THE THREE ARMS AND NOT A SPINNER ON `isInTurn`: `waiting` OUTRANKS
            `running` in `sessionStatusOf`, because a session holding a pending gate is
            BLOCKED ON THE USER while its turn is still open. A spinner bolted onto the
            raw flag would therefore run at full speed while the assistant waits for a
            button press — the exact opposite of the cue this slot exists to give. The
            `?` is `SessionStatusMark`'s glyph and ink, and `strokeWidth` is its own
            normalisation for a 16px box (`questionStrokeWidth(16) = 1.25 * 24 / 16`),
            spelled here because that function is module-private to it; `TaskCard.tsx`
            spells the same constant for the same reason. The two waiting glyphs
            therefore look alike. */}
          {status === "running" ? (
            <BrailleSpinner
              size={16}
              label="Working"
              className="shrink-0 text-brand"
            />
          ) : status === "waiting" ? (
            <CircleQuestionMarkIcon
              className="size-4 shrink-0 text-warning"
              strokeWidth={1.875}
              role="img"
              aria-label="Waiting for you"
            />
          ) : (
            <Bot className="size-4 shrink-0 text-brand" />
          )}
          <span
            data-testid="task-assistant-session-title"
            title={activeSessionLabel}
            className="min-w-0 flex-1 truncate m3-title-small-emph text-foreground"
          >
            {activeSessionLabel}
          </span>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label={
              expanded ? "Restore Task Assistant size" : "Expand Task Assistant"
            }
            title={expanded ? "Restore size" : "Expand"}
            onClick={() => setExpanded((prev) => !prev)}
          >
            {expanded ? (
              <Minimize2 className="size-3.5" />
            ) : (
              <Maximize2 className="size-3.5" />
            )}
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="Minimize Task Assistant"
            title="Minimize (⌘J)"
            onClick={() => setSidecarOpen(false)}
          >
            <Minus className="size-3.5" />
          </Button>
        </header>

        <div className="flex min-h-0 flex-1 flex-col overflow-y-auto px-4 py-3.5">
          {messages.length === 0 && pendingPrompts.length === 0 ? (
            <div className="flex flex-1 flex-col items-center justify-center gap-2.5 text-center">
              <span className="flex size-11 items-center justify-center rounded-2xl bg-m3-tertiary-container/60 text-m3-on-tertiary-container">
                <Bot className="size-5" />
              </span>
              <MutedCaption as="p" className="max-w-[260px]">
                Draft new tickets, inspect the codebase, or discuss tasks on
                this board.
              </MutedCaption>
            </div>
          ) : (
            <div className="flex flex-col gap-3">
              <TranscriptUnitList
                units={units}
                inTurn={isInTurn}
                sessionId={activeSessionId ?? undefined}
                onResendUserMessage={handleResendUserMessage}
                onEditUserMessage={handleEditUserMessage}
                userActionsDisabled={!spacePath || isInTurn || rewinding}
              />
              {activeSessionId
                ? pendingPrompts.map((prompt) => (
                    <PermissionPrompt
                      key={prompt.requestId}
                      sessionId={activeSessionId}
                      requestId={prompt.requestId}
                    />
                  ))
                : null}
              <div ref={scrollEndRef} />
            </div>
          )}
        </div>

        {error || rewindError || attachmentError ? (
          <IpcErrorLine
            error={error ?? rewindError ?? attachmentError}
            className="mx-3 mb-1 shrink-0"
          />
        ) : null}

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
          agentState={
            status === "waiting"
              ? "blocked"
              : status === "running"
                ? "working"
                : "idle"
          }
          workingOrInTurn={isInTurn}
          spinnerStyle={spinnerStyle}
          quip={quip}
          testId="task-assistant-composer"
          sendAriaLabel="Send message"
          promptHistory={promptHistory}
          historyScopeKey={activeSessionId}
        />
      </aside>
    </SpaceCwdProvider>
  );
}
