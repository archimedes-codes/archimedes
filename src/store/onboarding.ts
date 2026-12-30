import { create } from "zustand";
import { ONBOARDING_STEPS } from "../lib/onboarding";

const COMPLETED_STORAGE_KEY = "archimedes:onboarding:completed:v1";
const INTRODUCED_SPACES_KEY = "archimedes:onboarding:space-intro:v1";

const PROGRESS_KEY = "archimedes:onboarding:progress:v1";
const emptySession = {
  skillsSessionId: null,
  skillsSessionCwd: null,
  skillsSpaceExistedBefore: false,
};

type Progress = {
  step: number;
  applyDefaultWorkflow: boolean;
  pendingWorkflowSpace: string | null;
};

function readProgress(): Progress | null {
  try {
    const raw = window.localStorage.getItem(PROGRESS_KEY);
    if (!raw) return null;
    const saved = JSON.parse(raw);
    const step = ONBOARDING_STEPS.findIndex(({ id }) => id === saved?.stepId);
    if (step < 0 || typeof saved.applyDefaultWorkflow !== "boolean")
      return null;
    const pendingWorkflowSpace =
      typeof saved.pendingWorkflowSpace === "string" &&
      saved.pendingWorkflowSpace.length > 0
        ? saved.pendingWorkflowSpace
        : null;
    return {
      step,
      applyDefaultWorkflow: saved.applyDefaultWorkflow,
      pendingWorkflowSpace,
    };
  } catch {
    return null;
  }
}

function saveProgress({
  step,
  applyDefaultWorkflow,
  pendingWorkflowSpace,
}: Progress): void {
  try {
    const stepId = ONBOARDING_STEPS[step].id;
    window.localStorage.setItem(
      PROGRESS_KEY,
      JSON.stringify({
        stepId,
        applyDefaultWorkflow,
        ...(pendingWorkflowSpace ? { pendingWorkflowSpace } : {}),
      }),
    );
  } catch {
    // Storage is optional; the wizard still works in memory.
  }
}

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
      window.localStorage.removeItem(PROGRESS_KEY);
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
  /** Whether the Space step should apply the Default workflow to the opened Space. */
  applyDefaultWorkflow: boolean;
  /** Canonical Space path whose Default workflow application started but has not
   *  yet finished, so retries still complete it even after the Space is registered. */
  pendingWorkflowSpace: string | null;
  /** Active skills-walkthrough session id, if started during this run. */
  skillsSessionId: string | null;
  /** Canonical `~/.agents` path opened for the skills step, if started during this run. */
  skillsSessionCwd: string | null;
  /** Whether `~/.agents` was already an open Space tab before the skills step started. */
  skillsSpaceExistedBefore: boolean;
  /** Canonical Space paths that have already run the one-time Space intro skill. */
  introducedSpaces: string[];

  armAutoOpen: () => void;
  autoStart: (install: { hasSpaces: boolean; hasProviders: boolean }) => void;
  start: (initialStep?: number) => void;
  pause: () => void;
  setStep: (step: number) => void;
  setApplyDefaultWorkflow: (apply: boolean) => void;
  setPendingWorkflowSpace: (spacePath: string | null) => void;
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
  pendingWorkflowSpace: null,
  ...emptySession,
  introducedSpaces: readIntroducedSpaces(),

  armAutoOpen: () => {
    set({ autoOpenArmed: true });
  },

  autoStart: ({ hasSpaces, hasProviders }) => {
    const state = get();
    if (!state.autoOpenArmed || state.completed || state.open) return;
    const progress = readProgress();
    if ((hasSpaces || hasProviders) && !progress) {
      state.markCompleted();
    } else if (progress) {
      set({ open: true, ...progress, ...emptySession });
    } else {
      state.start(0);
    }
  },

  start: (initialStep = 0) => {
    const progress = {
      step: clampStep(initialStep),
      applyDefaultWorkflow: true,
      pendingWorkflowSpace: null,
    };
    if (!get().completed) saveProgress(progress);
    set({ open: true, ...progress, ...emptySession });
  },

  pause: () => {
    const state = get();
    if (!state.open) return;
    if (!state.completed) saveProgress(state);
    set({ open: false, autoOpenArmed: false, ...emptySession });
  },

  setStep: (step) => {
    set({ step: clampStep(step) });
    const state = get();
    if (state.open && !state.completed) saveProgress(state);
  },

  setApplyDefaultWorkflow: (apply) => {
    set({ applyDefaultWorkflow: apply });
    const state = get();
    if (state.open && !state.completed) saveProgress(state);
  },

  setPendingWorkflowSpace: (spacePath) => {
    set({ pendingWorkflowSpace: spacePath });
    const state = get();
    if (state.open && !state.completed) saveProgress(state);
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
      pendingWorkflowSpace: null,
      ...emptySession,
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
