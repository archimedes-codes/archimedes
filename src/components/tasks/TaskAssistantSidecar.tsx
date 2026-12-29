import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Bot,
  CircleQuestionMarkIcon,
  History,
  Maximize2,
  MessageSquareIcon,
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
import {
  attachFileBlocks,
  hasSendableAttachments,
  isFileAttachment,
  isImageAttachment,
} from "../../lib/fileAttachments";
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
import { WorkingIndicator } from "../chat/WorkingIndicator";
import { cn } from "../lib/utils";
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
  const setAssistantConfigOption = useTaskAssistant((s) => s.setConfigOption);
  const activeConfigOptions = useTaskAssistant((s) =>
    activeSessionId ? (s.configOptionsBySession[activeSessionId] ?? null) : null,
  );
  const handleSetConfigOption = useCallback(
    async (optionId: string, value: string) => {
      if (!spacePath) return;
      await setAssistantConfigOption(spacePath, optionId, value);
    },
    [spacePath, setAssistantConfigOption],
  );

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
  // THE FULL HISTORY, which the FAB menu does not carry. Its three-item quick-resume is
  // deliberately capped, so with four sessions in a Space the older conversations had
  // NO route back from the UI at all — the menu was the only list and it was a list of
  // three. `sessions` (already read for the active title) is the whole per-Space list,
  // so this panel is that list and nothing new is fetched.
  const [historyOpen, setHistoryOpen] = useState(false);
  // THE SUBMIT GUARD, and it is a REF and not a state for one reason: `ComposerRow`
  // calls `send()` from the textarea's `onKeyDown` and from its send button, and a
  // state flag would not have landed before the second Enter's handler read it — the
  // await inside this function is the window a double press has to be refused in. The
  // Send BUTTON is separately disabled by `composerLocked`; the keyboard path has no
  // such gate, so without this the image-bearing submit (`readAttachmentAsBase64` and
  // then mention expansion, both awaits) is reachable twice for one intended send.
  const submittingRef = useRef(false);
  const [rewinding, setRewinding] = useState(false);
  const [rewindError, setRewindError] = useState<string | null>(null);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const [picker, setPicker] = useState<MentionPickerState | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const activeSessionIdRef = useRef(activeSessionId);
  activeSessionIdRef.current = activeSessionId;
  // The Space on screen, read LIVE after an await. A handler's closure is the value
  // from the render that created it, so it cannot see a Space switch that happened
  // during the rewind OR during a send; this ref is re-synced every render (the same
  // pattern as `ChatStream`'s `activeSessionIdRef`). It sits here rather than beside
  // the rewind handlers because `submit`'s recheck reads it too, and a `const` is in
  // its temporal dead zone until its own declaration runs.
  const spacePathRef = useRef(spacePath);
  spacePathRef.current = spacePath;
  const scrollEndRef = useRef<HTMLDivElement>(null);
  useAutoGrowComposer(textareaRef, draft);

  const composerEnabled = Boolean(spacePath);
  // SELECTION IS A LOCK TOO. The FAB's two quick actions open this sidecar and fire
  // `resumeSession` / `startSession` UNAWAITED, and both retain the PREVIOUS active id
  // until their awaits land — so a send during that window reaches the session the user
  // just asked to leave, or starts a second one. `loadingBySpace` is the flag the store
  // already sets around exactly that window, so the guard folds it in rather than
  // inventing a second one.
  const selectingSession = useTaskAssistant(
    (s) => (spacePath ? Boolean(s.loadingBySpace[spacePath]) : false),
  );
  const composerLocked = Boolean(isInTurn || rewinding || selectingSession);
  const imageCapable = true;

  const {
    attachments,
    attachmentsRef,
    handlePaste,
    handleDrop,
    handleAttachClick,
    removeAttachment,
    restorePersistedImages,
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
  const hasImages = attachments.some(isImageAttachment) && imageCapable;
  const hasFileAttachments = attachments.some(isFileAttachment);
  const hasSendable = hasSendableAttachments(attachments, imageCapable);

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

  // ── THE STAGED-IMAGE CLEAR ON A TARGET CHANGE ─────────────────────────────────
  // The sidecar STAYS MOUNTED when the Space changes — `TasksBoard` renders
  // `<TaskAssistantSidecar spacePath={activeSpacePath} />` unconditionally — so this
  // component's hooks survive a Space switch, and `useChatAttachments` holds its
  // staged list and its object URLs across that switch. Without this the images
  // staged in Space A are still attached in Space B and ride along with the next
  // send; `useChatAttachments`' own paste path already refuses to stage across a
  // session switch, and this is the same rule for a target it does not own.
  //
  // The active assistant SESSION is part of the target for the same reason the
  // existing hook documents `clearAll` as "the session-switch staged clear": a
  // thumbnail belongs to the message being composed about one conversation.
  //
  // A `useEffect`, not a ref-compared render body: the comparison has to run AFTER
  // the render that changed `spacePath`, and a state update from inside a render body
  // is the re-render loop React's docs refuse. `clearAll` releases the object URLs,
  // so the skipped first run matters only for the mount itself — and on mount there is
  // nothing staged to release.
  const stagedTargetRef = useRef<{ space: string; session: string | null } | null>(
    null,
  );
  useEffect(() => {
    const previous = stagedTargetRef.current;
    stagedTargetRef.current = { space: spacePath ?? "", session: activeSessionId };
    if (previous === null) return;
    if (
      previous.space === (spacePath ?? "") &&
      previous.session === activeSessionId
    ) {
      return;
    }
    setAttachmentError(null);
    clearAll();
  }, [spacePath, activeSessionId, clearAll]);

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
    if (
      !spacePath ||
      isInTurn ||
      rewinding ||
      selectingSession ||
      submittingRef.current
    ) {
      return;
    }
    if (!hasImages && !hasFileAttachments && trimmed !== "" && draftIsMarkerOnly(trimmed)) {
      setAttachmentError(MARKER_ONLY_REFUSED_NOTHING_STAGED);
      return;
    }
    if (!hasImages && !hasFileAttachments && trimmed === "") return;
    submittingRef.current = true;

    setAttachmentError(null);
    if (!hasImages && !hasFileAttachments && !/[$@#]/.test(trimmed)) {
      try {
        setDraft("");
        setPicker(null);
        void sendPrompt(spacePath, trimmed);
      } finally {
        submittingRef.current = false;
      }
      return;
    }

    const imageAttachments = attachments.filter(isImageAttachment);
    const fileAttachments = attachments.filter(isFileAttachment);
    let readImages: { id: string; ref: ImageRef }[] = [];
    if (hasImages) {
      const stagedAtStart = attachmentsRef.current.map((a) => a.id).sort();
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
        const liveIds = new Set(attachmentsRef.current.map((a) => a.id));
        readImages = read
          .filter((i) => liveIds.has(i.id))
          .map(({ id, name, mimeType, sizeBytes, data }) => ({
            id,
            ref: { name, mimeType, sizeBytes, data },
          }));
      } catch {
        submittingRef.current = false;
        setAttachmentError("Failed to read an attached image");
        return;
      }
      const stagedNow = attachmentsRef.current.map((a) => a.id).sort();
      if (stagedNow.join(",") !== stagedAtStart.join(",")) {
        submittingRef.current = false;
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
      submittingRef.current = false;
      return;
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

    // ── RECHECK BEFORE THE WRITE, and the DRAFT is the third thing checked ────────
    //
    // The Space and the session are compared against refs re-synced every render, so a
    // Space switch or a session switch during either await cancels the send instead of
    // delivering the OLD text to the NEW target — `sendPrompt` resolves its session
    // from the LIVE per-Space selection, so an unguarded send lands wherever the user
    // has since gone. `handleResendUserMessage` above already guards this way; this is
    // the same rule on the path that runs on every message.
    //
    // THE DRAFT is checked last because clearing it is what erases a newer one: if the
    // user typed during the awaits, `draftRef.current` is no longer `trimmed`, and the
    // `setDraft("")` below would delete what they typed. The send is dropped and the
    // text stays on screen — a dropped send is recoverable by pressing Enter again, a
    // cleared draft is not recoverable at all.
    if (spacePathRef.current !== targetSpace) {
      submittingRef.current = false;
      return;
    }
    const liveSession =
      useTaskAssistant.getState().activeSessionBySpace[targetSpace] ?? null;
    if (liveSession !== activeSessionIdRef.current) {
      submittingRef.current = false;
      return;
    }
    if (draftRef.current.trim() !== trimmed) {
      submittingRef.current = false;
      return;
    }

    // `expandDraftMentions` may await a cold task-board read. Reconcile both
    // attachment kinds from the LIVE ref immediately before building the wire
    // payload, so a chip removed during that await cannot be sent.
    const liveIdsAtSend = new Set(attachmentsRef.current.map((a) => a.id));
    const finalFiles = reconciledFiles.filter((file) =>
      liveIdsAtSend.has(file.id),
    );
    const finalImages = readImages
      .filter((image) => liveIdsAtSend.has(image.id))
      .map((image) => image.ref);
    const finalText = attachFileBlocks(expandedText, finalFiles);
    setDraft("");
    setPicker(null);
    for (const att of attachments) removeAttachment(att.id);
    try {
      if (finalImages.length > 0) {
        void sendPrompt(targetSpace, finalText, { images: finalImages });
      } else {
        void sendPrompt(targetSpace, finalText);
      }
    } finally {
      submittingRef.current = false;
    }
  };

  // `spacePathRef` is declared with the other refs near the top of the component,
  // because `submit`'s recheck reads it and a `const` is in its temporal dead zone
  // until its declaration runs.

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
        // THE IMAGES COME BACK WITH THE DRAFT, and the precedent is not this file — it
        // is `ChatStream.tsx`, whose edit handler already carries this exact call under
        // the comment "Greptile #255 P1: edit drops attached images". The sidecar's
        // handler is the same handler over the same rewind result and was missing the
        // one line, so an Edit on a message with pictures left the composer with the
        // prose and no way to re-attach them — and an image-ONLY message was left with
        // nothing at all to send. `rewindTranscriptToUserMessage` returns them
        // (`transcriptRewind.ts`), so this is a read of a value already in hand.
        if (
          (res.images && res.images.length > 0) ||
          (res.attachedFiles && res.attachedFiles.length > 0)
        ) {
          restorePersistedImages(res.images ?? [], res.attachedFiles);
        }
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
        // MENTION EXPANSION, the same call `submit` makes. A resend passed
        // `res.resendText` straight through, so a resent `$skill` prompt went out with
        // the literal token and the Skill body never reached the wire — the rewind
        // helper deliberately strips the expansion, and re-applying it here is what
        // makes Resend mean the same thing as sending the text again.
        const expanded = res.resendText
          ? await expandDraftMentions({
              rawText: res.resendText,
              skills,
              agents,
              tasks,
              catalogIsCold: () =>
                useTasks.getState().boardsBySpace[targetSpacePath] === undefined,
              ensureTaskCatalog: async () => {
                if (useTasks.getState().boardsBySpace[targetSpacePath] !== undefined) {
                  return null;
                }
                try {
                  return flattenBoard(await getBoard(targetSpacePath));
                } catch {
                  return null;
                }
              },
            })
          : "";
        // THE IMAGES TOO, on the same reasoning as Edit: a resent message that carried
        // pictures is resent without them otherwise, and the wire text is the only half
        // of the turn that would survive.
        await sendPrompt(
          targetSpacePath,
          expanded === "" ? res.resendText : expanded,
          res.images && res.images.length > 0 ? { images: res.images } : undefined,
        );
      } catch (e) {
        setRewindError(describeIpcError(e));
      } finally {
        setRewinding(false);
      }
    },
    [
      activeSessionId,
      spacePath,
      isInTurn,
      rewinding,
      messages,
      sendPrompt,
      skills,
      agents,
      tasks,
    ],
  );

  const activeSession = useMemo(
    () => sessions.find((s) => s.sessionId === activeSessionId) ?? null,
    [sessions, activeSessionId],
  );
  const activeSessionLabel = activeSession
    ? sessionOptionLabel(activeSession)
    : "New session";

  /** Resume one conversation from the history panel. */
  const resumeFromHistory = (sessionId: string): void => {
    setHistoryOpen(false);
    void useTaskAssistant.getState().resumeSession(spacePath ?? "", sessionId);
  };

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
              historyOpen
                ? "Hide previous Task Assistant conversations"
                : "Show previous Task Assistant conversations"
            }
            title="Previous conversations"
            aria-expanded={historyOpen}
            data-testid="task-assistant-history-toggle"
            disabled={!spacePath || sessions.length === 0}
            onClick={() => setHistoryOpen((prev) => !prev)}
          >
            <History className="size-3.5" />
          </Button>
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

        {historyOpen && (
          // THE FULL LIST, and it is a list and not a menu: the FAB's quick-resume is
          // capped at three by design, so this is the other route to a fourth and
          // later conversation. Newest first is the order the FAB shows them in, which
          // is the order `loadSessions` returns them.
          <div
            data-testid="task-assistant-history"
            role="group"
            aria-label="Previous conversations"
            className="flex max-h-56 shrink-0 flex-col gap-1 overflow-y-auto border-b border-m3-outline-variant/60 px-3 py-2"
          >
            {sessions.map((sess) => (
              <button
                key={sess.sessionId}
                type="button"
                data-testid="task-assistant-history-item"
                onClick={() => resumeFromHistory(sess.sessionId)}
                data-session-id={sess.sessionId}
                data-active={
                  sess.sessionId === activeSessionId ? "true" : "false"
                }
                className="flex items-center gap-2 rounded-lg px-2 py-1.5 text-left text-ui-sm text-foreground transition-colors hover:bg-surface-hover"
              >
                <MessageSquareIcon className="size-3.5 shrink-0 opacity-70" />
                <span className="min-w-0 flex-1 truncate">
                  {sessionOptionLabel(sess)}
                </span>
              </button>
            ))}
          </div>
        )}

        <div className="relative flex min-h-0 flex-1 flex-col">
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
              <div
                className={cn(
                  "flex flex-col gap-3",
                  (isInTurn || status === "waiting" || status === "running") &&
                    "pb-12",
                )}
              >
                <TranscriptUnitList
                  units={units}
                  inTurn={isInTurn}
                  sessionId={activeSessionId ?? undefined}
                  onResendUserMessage={handleResendUserMessage}
                  onEditUserMessage={handleEditUserMessage}
                  userActionsDisabled={
                    !spacePath || isInTurn || rewinding || selectingSession
                  }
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

          <WorkingIndicator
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
            variant="floating"
          />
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
          hasImages={hasSendable}
          testId="task-assistant-composer"
          sendAriaLabel="Send message"
          promptHistory={promptHistory}
          historyScopeKey={activeSessionId}
          sessionId={activeSessionId}
          configOptionsOverride={activeConfigOptions}
          onSetConfigOption={spacePath ? handleSetConfigOption : undefined}
        />
      </aside>
    </SpaceCwdProvider>
  );
}
