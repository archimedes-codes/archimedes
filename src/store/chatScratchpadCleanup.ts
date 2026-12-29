import type { StoreApi } from "zustand";
import { scratchpadClearSession } from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import { useInteractive } from "./interactive";
import { useSessions } from "./sessions";
import type { SessionConfigOption, SessionInfo } from "../lib/tauri";
import { isCurrentTargetGeneration } from "./targetGeneration";
import type { ChatState } from "./chat";

export interface ChatScratchpadCleanupOptions {
  generation: number;
  attached: SessionInfo | null;
  pending: { generation: number; promise: Promise<SessionInfo | null> } | null;
  getScratchpadSession: () => SessionInfo | null;
  set: StoreApi<ChatState>["setState"];
  setError: (error: string | null) => void;
  configOptionsBySession: Map<string, SessionConfigOption[]>;
}

/** Delete a Chat Scratchpad, including one whose ensure is still pending. */
export async function clearChatScratchpad(
  options: ChatScratchpadCleanupOptions,
): Promise<void> {
  const {
    generation,
    attached,
    pending,
    getScratchpadSession,
    set,
    setError,
    configOptionsBySession,
  } = options;
  if (!attached && pending?.generation !== generation) {
    setError(null);
    return;
  }
  set({ scratchpadClearing: true, error: null });
  let info = attached;
  if (pending) {
    info = (await pending.promise) ?? getScratchpadSession();
    if (!info || !isCurrentTargetGeneration(generation)) {
      set({ scratchpadClearing: false, error: null });
      return;
    }
  }
  if (!info) return;
  const target = info;
  try {
    await scratchpadClearSession(target.sessionId);
    if (!isCurrentTargetGeneration(generation)) return;
    useInteractive.getState().applyTodoClear(target.sessionId);
    configOptionsBySession.delete(target.sessionId);
    set((state) => {
      if (state.scratchpadSession?.sessionId !== target.sessionId) return {};
      const { [target.sessionId]: _removed, ...resumedHistory } =
        state.resumedHistory;
      return {
        scratchpadSession: null,
        scratchpadConfigOptions: null,
        resumedHistory,
      };
    });
    useSessions.setState((state) => {
      const { [target.sessionId]: _messages, ...messages } = state.messages;
      const { [target.sessionId]: _turn, ...inTurn } = state.inTurn;
      return { messages, inTurn };
    });
  } catch (err) {
    if (isCurrentTargetGeneration(generation)) setError(describeIpcError(err));
  } finally {
    if (isCurrentTargetGeneration(generation)) {
      set({ scratchpadClearing: false });
    }
  }
}
