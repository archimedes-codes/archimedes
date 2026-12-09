import { create } from "zustand";

const OPEN_KEY = "side-pane-open";

function initialOpen(): boolean {
  try {
    return localStorage.getItem(OPEN_KEY) !== "false";
  } catch {
    return true;
  }
}

export interface SidePaneStore {
  open: boolean;
  setOpen: (open: boolean) => void;
  toggle: () => void;
}

export const useSidePane = create<SidePaneStore>((set, get) => ({
  open: initialOpen(),
  setOpen: (open) => {
    try {
      localStorage.setItem(OPEN_KEY, String(open));
    } catch {
      // best-effort persistence
    }
    set({ open });
  },
  toggle: () => {
    get().setOpen(!get().open);
  },
}));
