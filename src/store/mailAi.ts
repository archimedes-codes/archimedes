import { create } from "zustand";
import { describeIpcError } from "../lib/ipcError";
import { replyThreadHeaders } from "../lib/replyThreadHeaders";
import type { Message } from "../lib/sessionTypes";
import {
  loadHistory,
  mailCheckPhishing,
  mailListSessions,
  mailQuickDraftReply,
  mailResumeSession,
  mailStartSession,
  mailSummarizeThread,
  mailTranslateMessage,
  sendPrompt,
  type MailSessionRecord,
  type PhishingCheckResult,
  type QuickDraftResult,
  type ThreadSummaryResult,
  type TranslationResult,
} from "../lib/tauri";
import { mergeDedupeKey } from "../lib/transcript/identity";
import { rowToMessages } from "../lib/transcript/reducer";
import { useAppMode } from "./appMode";
import { useMail } from "./mail";
import { useSessions } from "./sessions";

const DEFAULT_QUICK_DRAFT_INSTRUCTION =
  "Write a concise, helpful reply to this email thread.";

/**
 * THE ONE PLACE the AI caches join an account to an object id.
 *
 * JMAP ids are SHORT OPAQUE STRINGS (`M7293`, `Q41`) that the server mints per
 * account, so two different Fastmail accounts routinely hand out the SAME id for
 * DIFFERENT objects. Every cache in this store is keyed by such an id, so a bare
 * `threadId` / `messageId` key is a cross-account leak: account A's summary,
 * translation or phishing verdict renders on account B's message. The separator is
 * NUL (`\u0000`) because no JMAP id, and no account id, can contain one — an
 * account id is a UUID and a JMAP id is `[A-Za-z0-9_-]+`, so no pair of inputs can
 * be arranged to make `("a", "b\u0000c")` and `("a\u0000b", "c")` collide.
 */
export const cacheKey = (accountId: string, id: string): string =>
  `${accountId}\u0000${id}`;

/**
 * Merge hydrated `loadHistory` rows for a resumed Mail Session with live
 * `useSessions.messages[sessionId]` updates without duplicating replayed rows.
 */
export function mergeMailTranscript(
  history: readonly Message[],
  live: readonly Message[],
): Message[] {
  if (history.length === 0) return live.slice();
  if (live.length === 0) return history.slice();

  const merged: Message[] = history.slice();
  const toolCallIndex = new Map<string, number>();
  const agentMsgIndex = new Map<string, number>();
  const maxHistoryAtByKey = new Map<string, number>();

  for (let i = 0; i < merged.length; i++) {
    const msg = merged[i]!;
    if (msg.kind === "tool-call") {
      toolCallIndex.set(msg.id, i);
    } else if (
      (msg.kind === "agent-text" || msg.kind === "agent-thought") &&
      msg.messageId !== "default"
    ) {
      agentMsgIndex.set(`${msg.kind}|${msg.messageId}`, i);
    }
    const key = mergeDedupeKey(msg);
    const prevAt = maxHistoryAtByKey.get(key);
    if (prevAt === undefined || msg.at > prevAt) {
      maxHistoryAtByKey.set(key, msg.at);
    }
  }

  for (const msg of live) {
    if (msg.kind === "tool-call") {
      const existing = toolCallIndex.get(msg.id);
      if (existing !== undefined) {
        merged[existing] = msg;
        continue;
      }
      toolCallIndex.set(msg.id, merged.length);
      merged.push(msg);
      continue;
    }

    if (
      (msg.kind === "agent-text" || msg.kind === "agent-thought") &&
      msg.messageId !== "default"
    ) {
      const idKey = `${msg.kind}|${msg.messageId}`;
      const existing = agentMsgIndex.get(idKey);
      if (existing !== undefined) {
        merged[existing] = msg;
        continue;
      }
      agentMsgIndex.set(idKey, merged.length);
      merged.push(msg);
      continue;
    }

    const key = mergeDedupeKey(msg);
    const maxAt = maxHistoryAtByKey.get(key);
    if (maxAt !== undefined && msg.at <= maxAt) {
      continue;
    }
    merged.push(msg);
  }

  return merged;
}

export interface MailAiState {
  activeMailSessionId: string | null;
  mailSessions: MailSessionRecord[];
  resumedHistory: Record<string, Message[]>;
  /** Keyed by `cacheKey(accountId, threadId)` — see `cacheKey`. */
  summaryByThread: Record<string, ThreadSummaryResult>;
  /** Keyed by `cacheKey(accountId, messageId)` — see `cacheKey`. */
  translationByMessage: Record<string, TranslationResult>;
  /** Keyed by `cacheKey(accountId, messageId)` — see `cacheKey`. */
  phishingByMessage: Record<string, PhishingCheckResult>;
  /** Keyed by `cacheKey(accountId, "<verb>:<objectId>")`, so one account's
   *  in-flight request cannot render a spinner on another account's card. The
   *  two `"session"` keys are the Mail Session start/resume spinner, which names
   *  no account-scoped object and so stays bare. */
  aiLoading: Record<string, boolean>;
  aiError: string | null;

  loadMailSessions: (
    accountId?: string | null,
    threadId?: string | null,
  ) => Promise<void>;
  startMailSession: (
    accountId?: string | null,
    threadId?: string | null,
  ) => Promise<string | null>;
  resumeMailSession: (sessionId: string) => Promise<void>;
  sendMailPrompt: (
    text: string,
    opts?: { accountId?: string | null; threadId?: string | null },
  ) => Promise<void>;
  runSummarize: (
    accountId: string,
    threadId: string,
  ) => Promise<ThreadSummaryResult | null>;
  runTranslate: (
    accountId: string,
    messageId: string,
    targetLang: string,
  ) => Promise<TranslationResult | null>;
  runPhishingCheck: (
    accountId: string,
    messageId: string,
  ) => Promise<PhishingCheckResult | null>;
  runQuickDraft: (
    accountId: string,
    threadId: string,
    instruction?: string,
  ) => Promise<QuickDraftResult | null>;
  escalateToMailSession: (
    accountId: string,
    threadId: string,
    contextText: string,
  ) => Promise<void>;
  clearSummary: (accountId: string, threadId: string) => void;
  clearTranslation: (accountId: string, messageId: string) => void;
  clearPhishing: (accountId: string, messageId: string) => void;
  clearError: () => void;
}

export const useMailAi = create<MailAiState>((set, get) => {
  const setLoading = (key: string, value: boolean) => {
    set((state) => {
      if (value) {
        return { aiLoading: { ...state.aiLoading, [key]: true } };
      }
      const { [key]: _done, ...rest } = state.aiLoading;
      return { aiLoading: rest };
    });
  };

  return {
    activeMailSessionId: null,
    mailSessions: [],
    resumedHistory: {},
    summaryByThread: {},
    translationByMessage: {},
    phishingByMessage: {},
    aiLoading: {},
    aiError: null,

    loadMailSessions: async (accountId = null, threadId = null) => {
      try {
        const mailSessions = await mailListSessions(accountId, threadId);
        set({ mailSessions, aiError: null });
      } catch (err) {
        set({ aiError: describeIpcError(err) });
      }
    },

    startMailSession: async (accountId = null, threadId = null) => {
      set({ aiError: null });
      setLoading("session", true);
      try {
        const info = await mailStartSession(accountId, threadId);
        set({ activeMailSessionId: info.sessionId });
        const mailSessions = await mailListSessions(null, null).catch(
          () => get().mailSessions,
        );
        set({ mailSessions });
        return info.sessionId;
      } catch (err) {
        set({ aiError: describeIpcError(err) });
        return null;
      } finally {
        setLoading("session", false);
      }
    },

    resumeMailSession: async (sessionId) => {
      set({ aiError: null });
      setLoading("session", true);
      try {
        await mailResumeSession(sessionId);
        const page = await loadHistory(sessionId);
        const hydrated = page.rows.flatMap((row) => rowToMessages(row));
        set((state) => ({
          activeMailSessionId: sessionId,
          resumedHistory: {
            ...state.resumedHistory,
            [sessionId]: hydrated,
          },
        }));
      } catch (err) {
        set({ aiError: describeIpcError(err) });
      } finally {
        setLoading("session", false);
      }
    },

    sendMailPrompt: async (text, opts) => {
      const trimmed = text.trim();
      if (!trimmed) return;
      set({ aiError: null });

      let sessionId = get().activeMailSessionId;
      if (!sessionId) {
        sessionId = await get().startMailSession(
          opts?.accountId ?? null,
          opts?.threadId ?? null,
        );
        if (!sessionId) return;
      }

      const sessions = useSessions.getState();
      sessions.addUserMessage(sessionId, trimmed);
      sessions.beginTurn(sessionId);

      // Unawaited: Rust `send_prompt` resolves only when the turn settles, and
      // does not echo a `user_message_chunk` back to the frontend.
      void sendPrompt(sessionId, trimmed)
        .then((stopReason) => {
          useSessions.getState().turnCompleted(sessionId, stopReason);
        })
        .catch((err: unknown) => {
          useSessions.getState().turnCompleted(sessionId, "end_turn");
          set({ aiError: describeIpcError(err) });
        });
    },

    runSummarize: async (accountId, threadId) => {
      const key = cacheKey(accountId, `summarize:${threadId}`);
      set({ aiError: null });
      setLoading(key, true);
      try {
        const result = await mailSummarizeThread(accountId, threadId);
        set((state) => ({
          summaryByThread: {
            ...state.summaryByThread,
            [cacheKey(accountId, threadId)]: result,
          },
        }));
        return result;
      } catch (err) {
        set({ aiError: describeIpcError(err) });
        return null;
      } finally {
        setLoading(key, false);
      }
    },

    runTranslate: async (accountId, messageId, targetLang) => {
      const key = cacheKey(accountId, `translate:${messageId}`);
      set({ aiError: null });
      setLoading(key, true);
      try {
        const result = await mailTranslateMessage(
          accountId,
          messageId,
          targetLang,
        );
        set((state) => ({
          translationByMessage: {
            ...state.translationByMessage,
            [cacheKey(accountId, messageId)]: result,
          },
        }));
        return result;
      } catch (err) {
        set({ aiError: describeIpcError(err) });
        return null;
      } finally {
        setLoading(key, false);
      }
    },

    runPhishingCheck: async (accountId, messageId) => {
      const key = cacheKey(accountId, `phishing:${messageId}`);
      set({ aiError: null });
      setLoading(key, true);
      try {
        const result = await mailCheckPhishing(accountId, messageId);
        set((state) => ({
          phishingByMessage: {
            ...state.phishingByMessage,
            [cacheKey(accountId, messageId)]: result,
          },
        }));
        return result;
      } catch (err) {
        set({ aiError: describeIpcError(err) });
        return null;
      } finally {
        setLoading(key, false);
      }
    },

    runQuickDraft: async (accountId, threadId, instruction) => {
      const key = cacheKey(accountId, `quickDraft:${threadId}`);
      set({ aiError: null });
      setLoading(key, true);
      try {
        const result = await mailQuickDraftReply(
          accountId,
          threadId,
          instruction ?? DEFAULT_QUICK_DRAFT_INSTRUCTION,
        );
        const activeThread = useMail.getState().activeThread;
        const latest =
          activeThread &&
          activeThread.summary.id === threadId &&
          activeThread.messages.length > 0
            ? activeThread.messages[activeThread.messages.length - 1]
            : undefined;
        const to = latest
          ? latest.replyTo.length > 0
            ? latest.replyTo
            : latest.from
          : [];

        useMail.getState().openComposer({
          accountId,
          threadId,
          // The RFC 5322 threading pair, same helper as the reading pane's Reply
          // and the list's `r` shortcut. With no `latest` (the active thread
          // changed under us) there is nothing to thread off, so `inReplyTo`
          // stays null exactly as before rather than inventing a header.
          ...(latest ? replyThreadHeaders(latest) : { inReplyTo: null }),
          to,
          cc: [],
          subject: result.subject,
          textBody: result.textBody,
        });
        return result;
      } catch (err) {
        set({ aiError: describeIpcError(err) });
        return null;
      } finally {
        setLoading(key, false);
      }
    },

    escalateToMailSession: async (accountId, threadId, contextText) => {
      useAppMode.getState().setMailSidecarOpen(true);
      await get().sendMailPrompt(contextText, { accountId, threadId });
    },

    // Each clearer removes ONE account's entry. Dismissing account A's summary
    // card must not blank account B's identical-id card — which is exactly what a
    // bare-`threadId` delete did while two accounts held the same JMAP id.
    clearSummary: (accountId, threadId) =>
      set((state) => {
        const { [cacheKey(accountId, threadId)]: _gone, ...rest } =
          state.summaryByThread;
        return { summaryByThread: rest };
      }),

    clearTranslation: (accountId, messageId) =>
      set((state) => {
        const { [cacheKey(accountId, messageId)]: _gone, ...rest } =
          state.translationByMessage;
        return { translationByMessage: rest };
      }),

    clearPhishing: (accountId, messageId) =>
      set((state) => {
        const { [cacheKey(accountId, messageId)]: _gone, ...rest } =
          state.phishingByMessage;
        return { phishingByMessage: rest };
      }),

    clearError: () => set({ aiError: null }),
  };
});
