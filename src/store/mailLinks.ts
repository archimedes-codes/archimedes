import { create } from "zustand";
import { describeIpcError } from "../lib/ipcError";
import {
  mailCreateTaskInSpace,
  mailDeleteSpaceRule,
  mailLinkThreadToSpace,
  mailListSpaceLinks,
  mailListSpaceRules,
  mailOpenSpaceSession,
  mailSaveSpaceRule,
  mailSetSpaceLinkState,
  sendPrompt,
  type MailSpaceLink,
  type MailSpaceLinkState,
  type OpenSpaceSessionResult,
  type SpaceMailRule,
  type TaskRow,
} from "../lib/tauri";
import { useAppMode } from "./appMode";
import { useMail } from "./mail";
import { useSessions } from "./sessions";
import { useSettings } from "./settings";
import { useTasks } from "./tasks";

export interface MailLinksState {
  rules: SpaceMailRule[];
  linksByThread: Record<string, MailSpaceLink[]>;
  loading: boolean;
  error: string | null;

  loadLinksForThread: (
    accountId: string,
    threadId: string,
  ) => Promise<MailSpaceLink[]>;
  linkThreadToSpace: (
    accountId: string,
    threadId: string,
    spacePath: string,
    rememberSender?: boolean,
  ) => Promise<MailSpaceLink | null>;
  setLinkState: (
    accountId: string,
    threadId: string,
    linkId: string,
    state: MailSpaceLinkState,
    spacePath?: string | null,
  ) => Promise<MailSpaceLink | null>;
  loadRules: (spacePath?: string | null) => Promise<SpaceMailRule[]>;
  saveRule: (
    spacePath: string,
    patternType: string,
    pattern: string,
  ) => Promise<SpaceMailRule | null>;
  deleteRule: (ruleId: string) => Promise<boolean>;
  openSpaceSession: (
    accountId: string,
    threadId: string,
    spacePath: string,
  ) => Promise<OpenSpaceSessionResult | null>;
  createTaskInSpace: (
    accountId: string,
    threadId: string,
    spacePath: string,
    title: string,
    body?: string | null,
  ) => Promise<TaskRow | null>;
  openThreadFromDeepLink: (accountId: string, threadId: string) => Promise<void>;
  clearError: () => void;
}

function upsertById<T extends { id: string }>(list: T[], item: T): T[] {
  const idx = list.findIndex((existing) => existing.id === item.id);
  if (idx === -1) return [...list, item];
  const next = list.slice();
  next[idx] = item;
  return next;
}

export const useMailLinks = create<MailLinksState>((set, get) => ({
  rules: [],
  linksByThread: {},
  loading: false,
  error: null,

  loadLinksForThread: async (accountId, threadId) => {
    set({ error: null });
    try {
      const links = await mailListSpaceLinks(accountId, threadId);
      set((state) => ({
        linksByThread: {
          ...state.linksByThread,
          [threadId]: links,
        },
      }));
      return links;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return get().linksByThread[threadId] ?? [];
    }
  },

  linkThreadToSpace: async (
    accountId,
    threadId,
    spacePath,
    rememberSender = false,
  ) => {
    set({ error: null });
    try {
      const created = await mailLinkThreadToSpace(
        accountId,
        threadId,
        spacePath,
        rememberSender,
      );
      const links = await mailListSpaceLinks(accountId, threadId).catch(() =>
        upsertById(get().linksByThread[threadId] ?? [], created),
      );
      set((state) => ({
        linksByThread: {
          ...state.linksByThread,
          [threadId]: links,
        },
      }));
      if (rememberSender) {
        void get().loadRules();
      }
      return created;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return null;
    }
  },

  setLinkState: async (accountId, threadId, linkId, linkState, spacePath = null) => {
    set({ error: null });
    try {
      const updated = await mailSetSpaceLinkState(linkId, linkState, spacePath);
      const links = await mailListSpaceLinks(accountId, threadId).catch(
        () => get().linksByThread[threadId] ?? [updated],
      );
      set((state) => ({
        linksByThread: {
          ...state.linksByThread,
          [threadId]: links,
        },
      }));
      return updated;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return null;
    }
  },

  loadRules: async (spacePath = null) => {
    set({ loading: true, error: null });
    try {
      const rules = await mailListSpaceRules(spacePath);
      set({ rules, loading: false });
      return rules;
    } catch (err) {
      set({ error: describeIpcError(err), loading: false });
      return get().rules;
    }
  },

  saveRule: async (spacePath, patternType, pattern) => {
    set({ error: null });
    try {
      const saved = await mailSaveSpaceRule(spacePath, patternType, pattern);
      set((state) => ({
        rules: upsertById(state.rules, saved),
      }));
      return saved;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return null;
    }
  },

  deleteRule: async (ruleId) => {
    set({ error: null });
    try {
      const deleted = await mailDeleteSpaceRule(ruleId);
      if (deleted) {
        set((state) => ({
          rules: state.rules.filter((rule) => rule.id !== ruleId),
        }));
      }
      return deleted;
    } catch (err) {
      set({ error: describeIpcError(err) });
      return false;
    }
  },

  openSpaceSession: async (accountId, threadId, spacePath) => {
    set({ loading: true, error: null });
    try {
      const result = await mailOpenSpaceSession(accountId, threadId, spacePath);
      const { session, seedPrompt } = result;

      useSessions.getState().addSession(session);
      const appMode = useAppMode.getState();
      appMode.setMode("spaces");
      appMode.requestReturnToWorkspace();

      const sessions = useSessions.getState();
      sessions.addUserMessage(session.sessionId, seedPrompt);
      sessions.beginTurn(session.sessionId);

      // Unawaited: Rust `send_prompt` resolves only when the turn settles;
      // awaiting here would deadlock on interactive gates before the workspace
      // view renders (see `store/taskLaunch.ts`).
      void sendPrompt(session.sessionId, seedPrompt)
        .then((reason) => {
          useSessions.getState().turnCompleted(session.sessionId, reason);
        })
        .catch((err: unknown) => {
          const message = describeIpcError(err);
          useSessions.getState().turnCompleted(session.sessionId, "end_turn");
          useSessions
            .getState()
            .addSystemLine(
              session.sessionId,
              `Failed to send email handoff prompt: ${message}`,
            );
          set({ error: message });
        });

      void mailListSpaceLinks(accountId, threadId)
        .then((links) => {
          if (Array.isArray(links)) {
            set((state) => ({
              linksByThread: {
                ...state.linksByThread,
                [threadId]: links,
              },
            }));
          }
        })
        .catch(() => {
          // Best-effort link cache refresh after handoff.
        });

      set({ loading: false });
      return result;
    } catch (err) {
      set({ error: describeIpcError(err), loading: false });
      return null;
    }
  },

  createTaskInSpace: async (
    accountId,
    threadId,
    spacePath,
    title,
    body = null,
  ) => {
    set({ loading: true, error: null });
    try {
      const task = await mailCreateTaskInSpace(
        accountId,
        threadId,
        spacePath,
        title,
        body,
      );

      if (useTasks.getState().boardsBySpace[spacePath] !== undefined) {
        await useTasks.getState().refresh(spacePath);
      }

      void mailListSpaceLinks(accountId, threadId)
        .then((links) => {
          if (Array.isArray(links)) {
            set((state) => ({
              linksByThread: {
                ...state.linksByThread,
                [threadId]: links,
              },
            }));
          }
        })
        .catch(() => {
          // Best-effort link cache refresh after task creation.
        });

      set({ loading: false });
      return task;
    } catch (err) {
      set({ error: describeIpcError(err), loading: false });
      return null;
    }
  },

  openThreadFromDeepLink: async (accountId, threadId) => {
    // Mail Mode OFF means Mail cannot be entered at all — the switcher has no
    // segment, and the launch mode cannot select it. A linked-mail chip in a
    // Task would otherwise appear to work and then show nothing, so the handoff
    // is refused here rather than half-performed.
    //
    // The link itself is NOT deleted and the mail is NOT touched: re-enabling
    // Mail makes this same chip open the same thread. `TaskDetailProperties`
    // disables the chip when this setting is off, so a person is not left
    // clicking a control that silently does nothing — this guard is the
    // backstop for any other caller.
    // `=== false`, NOT `!== true`: the loading state (`settings === null`)
    // PROCEEDS. Refusing while the document is unread would break a legitimate
    // deep link for a person who has Mail enabled, which is worse than the window
    // it closes -- and this is the backstop for the chip in `TaskDetailDialog`,
    // which stays enabled during that same window on purpose.
    if (useSettings.getState().settings?.mailModeEnabled === false) return;
    useAppMode.getState().setMode("mail");
    if (!useMail.getState().loadedOnce) {
      await useMail.getState().loadInitial();
    }
    if (useMail.getState().activeAccountId !== accountId) {
      await useMail.getState().selectAccount(accountId);
    }
    await useMail.getState().selectThread(threadId);
  },

  clearError: () => set({ error: null }),
}));
