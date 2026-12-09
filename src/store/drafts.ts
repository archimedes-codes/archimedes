import { useCallback, useRef, type Dispatch, type SetStateAction } from "react";
import { create } from "zustand";

export interface DraftsStore {
  byKey: Record<string, string>;
  setDraft: (key: string, value: SetStateAction<string>) => void;
  clearDraft: (key: string) => void;
}

export const useDrafts = create<DraftsStore>((set) => ({
  byKey: {},
  setDraft: (key, value) =>
    set((state) => {
      const prev = state.byKey[key] ?? "";
      const next = typeof value === "function" ? value(prev) : value;
      if (next === prev) return state;
      if (next === "") {
        if (!(key in state.byKey)) return state;
        const { [key]: _, ...rest } = state.byKey;
        return { byKey: rest };
      }
      return { byKey: { ...state.byKey, [key]: next } };
    }),
  clearDraft: (key) =>
    set((state) => {
      if (!(key in state.byKey)) return state;
      const { [key]: _, ...rest } = state.byKey;
      return { byKey: rest };
    }),
}));

/**
 * Drop-in replacement for `useState("")` that scopes the unsent composer draft
 * to `key` (e.g. `session:<id>`, `chat:<id>`, `scratchpad:<spacePath>`).
 * Switching away and back preserves whatever was left unsent.
 */
export function useScopedDraft(
  key: string | null,
): [string, Dispatch<SetStateAction<string>>] {
  const draft = useDrafts((s) => (key ? (s.byKey[key] ?? "") : ""));
  const setStoreDraft = useDrafts((s) => s.setDraft);
  const keyRef = useRef(key);
  keyRef.current = key;

  const setDraft = useCallback<Dispatch<SetStateAction<string>>>(
    (value) => {
      const target = keyRef.current;
      if (!target) return;
      setStoreDraft(target, value);
    },
    [setStoreDraft],
  );

  return [draft, setDraft];
}
