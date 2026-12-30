import { afterEach, expect, it, vi } from "vitest";
import { ONBOARDING_STEPS } from "../lib/onboarding";

const key = "archimedes:onboarding:progress:v1";
const skills = ONBOARDING_STEPS.findIndex(({ id }) => id === "skills");

async function launch() {
  vi.resetModules();
  const { useOnboarding } = await import("./onboarding");
  useOnboarding.getState().armAutoOpen();
  return useOnboarding.getState;
}

afterEach(() => {
  localStorage.clear();
});

it("checkpoints only step ID and workflow choice and resumes after adding a provider", async () => {
  const state = await launch();
  state().autoStart({ hasSpaces: false, hasProviders: false });
  expect(state().open).toBe(true);
  state().setSkillsSession("temporary", "/private", true);
  state().setStep(skills);
  state().setApplyDefaultWorkflow(false);
  expect(JSON.parse(localStorage.getItem(key)!)).toEqual({
    stepId: "skills",
    applyDefaultWorkflow: false,
  });
  const next = await launch();
  // A temporary starter-kit Space may have been registered before a crash.
  next().autoStart({ hasSpaces: true, hasProviders: true });
  expect(next()).toMatchObject({
    open: true,
    step: skills,
    applyDefaultWorkflow: false,
  });
  next().start(0);
  expect(next()).toMatchObject({ step: 0, applyDefaultWorkflow: true });
});

it("pauses until relaunch and clears progress on dismissal", async () => {
  const state = await launch();
  state().start(skills);
  state().setSkillsSession("temporary", "/private", true);
  state().pause();
  state().autoStart({ hasSpaces: false, hasProviders: true });
  expect(state()).toMatchObject({
    open: false,
    completed: false,
    autoOpenArmed: false,
    skillsSessionId: null,
    skillsSessionCwd: null,
    skillsSpaceExistedBefore: false,
  });
  const next = await launch();
  next().autoStart({ hasSpaces: false, hasProviders: true });
  expect(next()).toMatchObject({ open: true, step: skills });
  next().dismiss();
  expect(localStorage.getItem(key)).toBeNull();
  const completed = await launch();
  completed().autoStart({ hasSpaces: false, hasProviders: false });
  expect(completed()).toMatchObject({ open: false, completed: true });
});

it.each([
  [true, false, null],
  [false, true, null],
  [false, true, "{"],
  [
    false,
    true,
    JSON.stringify({ stepId: "removed", applyDefaultWorkflow: true }),
  ],
] as const)(
  "keeps existing installs closed (spaces=%s providers=%s progress=%s)",
  async (hasSpaces, hasProviders, raw) => {
    if (raw) localStorage.setItem(key, raw);
    const state = await launch();
    state().autoStart({ hasSpaces, hasProviders });
    expect(state()).toMatchObject({ open: false, completed: true });
    expect(localStorage.getItem(key)).toBeNull();
  },
);
