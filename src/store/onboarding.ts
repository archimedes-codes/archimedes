import { create } from "zustand";
import { ONBOARDING_STEPS } from "../lib/onboarding";

const COMPLETED_STORAGE_KEY = "archimedes:onboarding:completed:v1";
const INTRODUCED_SPACES_KEY = "archimedes:onboarding:space-intro:v1";

function readCompleted(): boolean {
  if (typeof window === "undefined" || !window.localStorage) return false;
  try {
    return window.localStorage.getItem(COMPLETED_STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

function writeCompleted(completed: boolean): void {
  if (typeof window === "undefined" || !window.localStorage) return;
  try {
    if (completed) {
      window.localStorage.setItem(COMPLETED_STORAGE_KEY, "1");
    } else {
      window.localStorage.removeItem(COMPLETED_STORAGE_KEY);
    }
  } catch {
    // Private mode / quota — keep in-memory state working.
  }
}

function readIntroducedSpaces(): string[] {
  if (typeof window === "undefined" || !window.localStorage) return [];
  try {
    const raw = window.localStorage.getItem(INTRODUCED_SPACES_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((v): v is string => typeof v === "string" && v !== "");
  } catch {
    return [];
  }
}

function writeIntroducedSpaces(paths: string[]): void {
  if (typeof window === "undefined" || !window.localStorage) return;
  try {
    window.localStorage.setItem(INTRODUCED_SPACES_KEY, JSON.stringify(paths));
  } catch {
    // Private mode / quota — keep in-memory state working.
  }
}

function clampStep(step: number): number {
  return Math.max(0, Math.min(ONBOARDING_STEPS.length - 1, Math.trunc(step)));
}

interface OnboardingState {
  /** Whether the onboarding wizard is currently visible. */
  open: boolean;
  /** Whether first-run auto-open is armed (set by `main.tsx` on real app boot). */
  autoOpenArmed: boolean;
  /** Zero-based step index into `ONBOARDING_STEPS`. */
  step: number;
  /** Whether onboarding has already completed (or been auto-marked for an existing install). */
  completed: boolean;
  /** Whether Step 5 should apply the Default workflow to the opened Space. */
  applyDefaultWorkflow: boolean;
  /** Active Step 4 skills-walkthrough session id, if started during this run. */
  skillsSessionId: string | null;
  /** Canonical `~/.agents` path opened for Step 4, if started during this run. */
  skillsSessionCwd: string | null;
  /** Whether `~/.agents` was already an open Space tab before Step 4 started. */
  skillsSpaceExistedBefore: boolean;
  /** Canonical Space paths that have already run the one-time Space intro skill. */
  introducedSpaces: string[];

  armAutoOpen: () => void;
  start: (initialStep?: number) => void;
  setStep: (step: number) => void;
  setApplyDefaultWorkflow: (apply: boolean) => void;
  setSkillsSession: (
    sessionId: string | null,
    cwd: string | null,
    existedBefore: boolean,
  ) => void;
  dismiss: () => void;
  markCompleted: () => void;
  hasIntroducedSpace: (spacePath: string) => boolean;
  markSpaceIntroduced: (spacePath: string) => void;
}

export const useOnboarding = create<OnboardingState>((set, get) => ({
  open: false,
  autoOpenArmed: false,
  step: 0,
  completed: readCompleted(),
  applyDefaultWorkflow: true,
  skillsSessionId: null,
  skillsSessionCwd: null,
  skillsSpaceExistedBefore: false,
  introducedSpaces: readIntroducedSpaces(),

  armAutoOpen: () => {
    set({ autoOpenArmed: true });
  },

  start: (initialStep = 0) => {
    set({
      open: true,
      step: clampStep(initialStep),
      applyDefaultWorkflow: true,
      skillsSessionId: null,
      skillsSessionCwd: null,
      skillsSpaceExistedBefore: false,
    });
  },

  setStep: (step) => {
    set({ step: clampStep(step) });
  },

  setApplyDefaultWorkflow: (apply) => {
    set({ applyDefaultWorkflow: apply });
  },

  setSkillsSession: (sessionId, cwd, existedBefore) => {
    set({
      skillsSessionId: sessionId,
      skillsSessionCwd: cwd,
      skillsSpaceExistedBefore: existedBefore,
    });
  },

  dismiss: () => {
    writeCompleted(true);
    set({
      open: false,
      completed: true,
      skillsSessionId: null,
      skillsSessionCwd: null,
      skillsSpaceExistedBefore: false,
    });
  },

  markCompleted: () => {
    writeCompleted(true);
    set({ completed: true });
  },

  hasIntroducedSpace: (spacePath) => {
    return get().introducedSpaces.includes(spacePath);
  },

  markSpaceIntroduced: (spacePath) => {
    const trimmed = spacePath.trim();
    if (!trimmed) return;
    const current = get().introducedSpaces;
    if (current.includes(trimmed)) return;
    const next = [...current, trimmed];
    writeIntroducedSpaces(next);
    set({ introducedSpaces: next });
  },
}));
