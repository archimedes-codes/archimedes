import { useCallback, useEffect, useRef, type RefObject } from "react";
import type { Message } from "../lib/sessionTypes";

/** Extract chronological (oldest → newest) non-empty user prompts from a transcript. */
export function sentPromptsOf(
  messages: readonly Message[] | undefined,
): string[] {
  if (!messages || messages.length === 0) return [];
  const out: string[] = [];
  for (const m of messages) {
    if (m.kind === "user" && m.text.trim() !== "") {
      out.push(m.text);
    }
  }
  return out;
}

export interface UsePromptHistoryOptions {
  /** Resets navigation state when the user switches sessions/spaces. */
  scopeKey: string | null;
  /** Sent user prompts ordered oldest → newest. */
  history: readonly string[];
  draft: string;
  setDraft: (value: string) => void;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
}

/**
 * Terminal-style Up/Down arrow prompt history navigation for a composer textarea.
 *
 * - ArrowUp on the first line walks backward through sent prompts (newest first),
 *   stashing any unsent draft before entering history mode.
 * - ArrowDown on the last line walks forward and restores the stashed draft
 *   once past the newest sent prompt.
 * - Editing text (`resetHistory`) exits history mode while keeping the current draft.
 */
export function usePromptHistory({
  scopeKey,
  history,
  draft,
  setDraft,
  textareaRef,
}: UsePromptHistoryOptions) {
  // `-1` = live draft; `0` = newest sent prompt; `history.length - 1` = oldest.
  const indexRef = useRef(-1);
  const stashedDraftRef = useRef("");

  useEffect(() => {
    indexRef.current = -1;
    stashedDraftRef.current = "";
  }, [scopeKey]);

  const resetHistory = useCallback(() => {
    indexRef.current = -1;
    stashedDraftRef.current = "";
  }, []);

  const placeCaret = useCallback(
    (pos: number) => {
      requestAnimationFrame(() => {
        const el = textareaRef.current;
        if (!el) return;
        const clamped = Math.max(0, Math.min(pos, el.value.length));
        el.setSelectionRange(clamped, clamped);
      });
    },
    [textareaRef],
  );

  const handleHistoryKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLTextAreaElement>): boolean => {
      if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return false;
      if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return false;

      const el = e.currentTarget;
      const selStart = el.selectionStart ?? 0;
      const selEnd = el.selectionEnd ?? selStart;
      // Don't hijack arrow keys when the user has an active text selection.
      if (selStart !== selEnd) return false;

      if (e.key === "ArrowUp") {
        if (history.length === 0) return false;
        const onFirstLine = !draft.slice(0, selStart).includes("\n");
        if (!onFirstLine) return false;

        if (indexRef.current === -1) {
          stashedDraftRef.current = draft;
          indexRef.current = 0;
        } else if (indexRef.current < history.length - 1) {
          indexRef.current += 1;
        } else {
          e.preventDefault();
          return true;
        }
        const nextText = history[history.length - 1 - indexRef.current] ?? "";
        setDraft(nextText);
        // Single-line entries place caret at end; multi-line entries place at 0
        // so repeated ArrowUp keeps stepping backward cleanly.
        placeCaret(nextText.includes("\n") ? 0 : nextText.length);
        e.preventDefault();
        return true;
      }

      // ArrowDown
      if (indexRef.current < 0) return false;
      const onLastLine = !draft.slice(selEnd).includes("\n");
      if (!onLastLine) return false;

      if (indexRef.current > 0) {
        indexRef.current -= 1;
        const nextText = history[history.length - 1 - indexRef.current] ?? "";
        setDraft(nextText);
        placeCaret(nextText.length);
      } else {
        indexRef.current = -1;
        const restored = stashedDraftRef.current;
        stashedDraftRef.current = "";
        setDraft(restored);
        placeCaret(restored.length);
      }
      e.preventDefault();
      return true;
    },
    [draft, history, placeCaret, setDraft],
  );

  return { handleHistoryKeyDown, resetHistory };
}
