import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowUp, Bot, Plus, X } from "lucide-react";
import { useAutoGrowComposer } from "../../hooks/useAutoGrowComposer";
import { describeIpcError } from "../../lib/ipcError";
import type { Message } from "../../lib/sessionTypes";
import type { UserMessage } from "../../lib/transcriptRewind";
import { rewindTranscriptToUserMessage } from "../../store/transcriptRewind";
import type { TaskAssistantSessionRecord } from "../../lib/tauri";
import {
  usePermissions,
  type PermissionPromptData,
} from "../../store/permissions";
import { useSessions } from "../../store/sessions";
import {
  mergeTaskAssistantTranscript,
  useTaskAssistant,
} from "../../store/taskAssistant";
import { groupConsecutiveFileWrites } from "../../lib/toolGroups";
import { IpcErrorLine } from "../IpcErrorLine";
import { TranscriptUnitList } from "../chat/TranscriptUnitList";
import { MutedCaption } from "../MutedCaption";
import PermissionPrompt from "../PermissionPrompt";
import { SpaceCwdProvider } from "../SpaceCwd";
import { Button } from "../ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "../ui/select";

const EMPTY_MESSAGES: Message[] = [];
const EMPTY_SESSIONS: TaskAssistantSessionRecord[] = [];
const EMPTY_PROMPTS: PermissionPromptData[] = [];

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
  const startSession = useTaskAssistant((s) => s.startSession);
  const resumeSession = useTaskAssistant((s) => s.resumeSession);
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

  const [draft, setDraft] = useState("");
  const [rewinding, setRewinding] = useState(false);
  const [rewindError, setRewindError] = useState<string | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const scrollEndRef = useRef<HTMLDivElement>(null);
  useAutoGrowComposer(textareaRef, draft);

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

  useEffect(() => {
    scrollEndRef.current?.scrollIntoView?.({ block: "end" });
  }, [messages.length, pendingPrompts.length]);

  const submit = () => {
    const trimmed = draft.trim();
    if (!spacePath || !trimmed || isInTurn) return;
    setDraft("");
    void sendPrompt(spacePath, trimmed);
  };

  const handleEditUserMessage = useCallback(
    async (msg: UserMessage) => {
      if (!activeSessionId || !spacePath || isInTurn || rewinding) return;
      setRewinding(true);
      setRewindError(null);
      try {
        const res = await rewindTranscriptToUserMessage(activeSessionId, messages, msg);
        if (!res) return;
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
      setRewinding(true);
      setRewindError(null);
      try {
        const res = await rewindTranscriptToUserMessage(activeSessionId, messages, msg);
        if (!res) return;
        await sendPrompt(spacePath, res.editableText);
      } catch (e) {
        setRewindError(describeIpcError(e));
      } finally {
        setRewinding(false);
      }
    },
    [activeSessionId, spacePath, isInTurn, rewinding, messages, sendPrompt],
  );

  return (
    <SpaceCwdProvider cwd={spacePath}>
      <aside
        data-testid="task-assistant-sidecar"
        aria-label="Task Assistant"
        style={{ width: 400 }}
        className="m-1 flex shrink-0 flex-col overflow-hidden rounded-xl bg-chat"
      >
        <header className="flex shrink-0 items-center gap-1.5 border-b border-border px-3 py-2">
          <Bot className="size-4 shrink-0 text-brand" />
          <span className="text-ui-sm font-semibold text-foreground">
            Task Assistant
          </span>
          <Select
            value={activeSessionId ?? ""}
            disabled={!spacePath || sessions.length === 0}
            onValueChange={(value) => {
              if (spacePath && value) {
                void resumeSession(spacePath, value);
              }
            }}
          >
            <SelectTrigger
              variant="ghost"
              size="sm"
              aria-label="Task Assistant sessions"
              className="ml-auto max-w-36 text-ui-xs"
            >
              <SelectValue
                placeholder={
                  sessions.length === 0 ? "No sessions" : "Past sessions…"
                }
              />
            </SelectTrigger>
            <SelectContent position="popper" align="end">
              {sessions.map((sess) => (
                <SelectItem key={sess.sessionId} value={sess.sessionId}>
                  {sessionOptionLabel(sess)}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Button
            type="button"
            variant="ghost"
            size="xs"
            disabled={!spacePath}
            onClick={() => {
              if (spacePath) void startSession(spacePath);
            }}
          >
            <Plus className="size-3" />
            New Session
          </Button>
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label="Close Task Assistant"
            onClick={() => setSidecarOpen(false)}
          >
            <X className="size-3.5" />
          </Button>
        </header>

        <div className="flex min-h-0 flex-1 flex-col overflow-y-auto px-3 py-3">
          {messages.length === 0 && pendingPrompts.length === 0 ? (
            <div className="flex flex-1 flex-col items-center justify-center gap-1.5 text-center">
              <Bot className="size-6 text-foreground-subtlest" />
              <MutedCaption as="p">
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

        <div
          data-testid="task-assistant-composer"
          className="relative m-1 shrink-0 rounded-xl bg-composer p-3"
        >
          {error || rewindError ? (
            <IpcErrorLine error={error ?? rewindError} className="mb-2" />
          ) : null}
          <textarea
            ref={textareaRef}
            value={draft}
            disabled={!spacePath}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                submit();
              }
            }}
            placeholder="Ask Task Assistant…"
            rows={2}
            className="block max-h-32 w-full resize-none overflow-y-auto bg-transparent whitespace-pre-wrap [overflow-wrap:anywhere] text-ui-base text-foreground caret-foreground outline-none selection:bg-primary/25 placeholder:text-foreground-subtlest"
          />
          <div className="mt-1 flex items-center gap-2">
            <MutedCaption className="min-w-0 flex-1 truncate">
              {isInTurn ? "Working…" : "⌘J to toggle · Enter to send"}
            </MutedCaption>
            <Button
              type="button"
              size="icon-md"
              aria-label="Send message"
              disabled={!spacePath || isInTurn || draft.trim() === ""}
              onClick={submit}
              className="bg-primary text-primary-foreground"
            >
              <ArrowUp className="size-4" />
            </Button>
          </div>
        </div>
      </aside>
    </SpaceCwdProvider>
  );
}
