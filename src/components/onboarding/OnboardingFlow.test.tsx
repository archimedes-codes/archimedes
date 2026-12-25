import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { resetStores } from "@/test/resetStores";
import { useOnboarding } from "@/store/onboarding";
import { useSettings } from "@/store/settings";
import { useWorkflows } from "@/store/workflows";
import OnboardingFlow from "./OnboardingFlow";
import GeneralSection from "@/components/settings/GeneralSection";
import type { AppSettings } from "@/lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("@/lib/tauri");
  return {
    ...actual,
    getSettings: vi.fn(),
    saveSettings: vi.fn().mockResolvedValue(undefined),
    listModels: vi.fn().mockResolvedValue([
      {
        id: "claude-sonnet-4",
        provider: "anthropic",
        contextWindow: 200000,
        supportsThinking: true,
        thinkingLevels: ["low", "medium", "high"],
        supportsTools: true,
        selectable: true,
      },
    ]),
    listKnownProviders: vi.fn().mockResolvedValue([
      {
        id: "anthropic",
        name: "Anthropic",
        baseUrl: "https://api.anthropic.com",
        api: "anthropic-messages",
        keyUrl: "https://console.anthropic.com/settings/keys",
      },
    ]),
    getProviderBudget: vi.fn().mockResolvedValue([]),
    listSessions: vi.fn().mockResolvedValue([]),
    listSkills: vi.fn().mockResolvedValue([]),
    listAgentDefinitionsForSpace: vi.fn().mockResolvedValue([]),
    listSpaceListing: vi.fn().mockResolvedValue({ entries: [], truncated: false }),
    listCompletionEntries: vi
      .fn()
      .mockResolvedValue({ entries: [], truncated: false }),
    ensureAgentsDir: vi.fn().mockResolvedValue("/home/tester/.agents"),
    spaceForPath: vi.fn().mockImplementation(async (p: string) => ({
      canonicalPath: p,
      isSpace: false,
    })),
    startSession: vi.fn().mockImplementation(async (cwd: string) => ({
      sessionId: `sess-${cwd}`,
      cwd,
      capabilities: {},
      archived: false,
    })),
    sendPrompt: vi.fn().mockResolvedValue("end_turn"),
    deleteSpace: vi.fn().mockResolvedValue(undefined),
    externalOpen: vi.fn().mockResolvedValue(undefined),
    getBoard: vi.fn().mockResolvedValue([
      {
        stage: {
          slug: "backlog",
          label: "Backlog",
          sortOrder: 0,
          onEnterSkill: null,
          auto: false,
          promptPrefix: null,
          nextSlugs: null,
          nextOutcomes: null,
          positionX: null,
          positionY: null,
        },
        tasks: [],
      },
    ]),
    createStage: vi.fn().mockImplementation(async (_sp: string, slug: string) => ({
      slug,
      label: slug,
      sortOrder: 0,
      onEnterSkill: null,
      auto: false,
      promptPrefix: null,
      nextSlugs: null,
      nextOutcomes: null,
      positionX: null,
      positionY: null,
    })),
    renameStage: vi.fn().mockResolvedValue(undefined),
    setStageSkill: vi.fn().mockResolvedValue(undefined),
    setStageAuto: vi.fn().mockResolvedValue(undefined),
    setStagePromptPrefix: vi.fn().mockResolvedValue(undefined),
    setStagePosition: vi.fn().mockResolvedValue(undefined),
    setStageNext: vi.fn().mockResolvedValue(undefined),
    deleteStage: vi.fn().mockResolvedValue(undefined),
    reorderStages: vi.fn().mockResolvedValue(undefined),
    setBoardStrict: vi.fn().mockResolvedValue(undefined),
    setAutoGuards: vi.fn().mockResolvedValue(undefined),
  };
});

import {
  ensureAgentsDir,
  getSettings,
  saveSettings,
  sendPrompt,
  spaceForPath,
  startSession,
} from "@/lib/tauri";

const baseSettings: AppSettings = {
  theme: "dark",
  palette: null,
  paneLayout: {},
  defaultTrustNewSpaces: false,
  defaultModel: null,
  defaultThinkingLevel: null,
  enabledTools: [],
  providers: [],
  mcpServers: {},
  font: { sizePx: 14, uiFamily: null, codeFamily: null },
  defaultThinkingLevels: {},
  agentOverrides: {},
  spinnerStyle: null,
  emptyStateAnimation: null,
  filePolicy: { reads: "allow", writes: "allow", shell: "allow", rules: [] },
  web: {
    braveApiKey: "",
    tavilyApiKey: "",
    perplexityApiKey: "",
    keenableApiKey: "",
    searxngUrl: "",
    defaultProvider: "auto",
    proxy: "",
  },
  sessionNamingEnabled: true,
  sessionNamingModel: null,
  sessionNamingReasoning: null,
  attentionAlertsEnabled: true,
  attentionAlertDelaySecs: 15,
  attentionAlertSound: "pop",
  primaryMode: "spaces",
  chatEnabled: true,
  chat: { defaultModel: null, defaultThinkingLevel: null, allowFileEdits: false, allowShell: false, allowCodemode: false, allowSubagents: false, allowMcp: false, filePolicy: { reads: "sandboxed", writes: "sandboxed", shell: "ask" }, memoryEnabled: true },
  modeOrder: null,
  closeToTray: false,
  startAtLogin: false,
};

beforeEach(() => {
  window.localStorage.clear();
  resetStores();
  vi.clearAllMocks();
  vi.mocked(getSettings).mockResolvedValue(baseSettings);
  useSettings.setState({ settings: baseSettings, loaded: true });
});

describe("OnboardingFlow", () => {
  it("Step 1 adds a provider and updates settings immediately", async () => {
    useOnboarding.getState().start(0);
    render(<OnboardingFlow onFinish={vi.fn()} />);

    expect(screen.getByText("Connect an inference provider")).toBeTruthy();

    const addAnthropic = await screen.findByRole("button", {
      name: "Add Anthropic",
    });
    fireEvent.click(addAnthropic);

    expect(saveSettings).toHaveBeenCalledWith(
      expect.objectContaining({
        providers: expect.arrayContaining([
          expect.objectContaining({ id: "anthropic", name: "Anthropic" }),
        ]),
      }),
    );
  });

  it("Step 2 picks theme mode and palette live", async () => {
    useOnboarding.getState().start(1);
    render(<OnboardingFlow onFinish={vi.fn()} />);

    expect(screen.getByText("Pick your theme")).toBeTruthy();

    fireEvent.click(screen.getByRole("radio", { name: /Light/i }));
    expect(saveSettings).toHaveBeenCalledWith(
      expect.objectContaining({ theme: "light" }),
    );

    fireEvent.click(screen.getByRole("radio", { name: "Dracula" }));
    expect(saveSettings).toHaveBeenCalledWith(
      expect.objectContaining({ palette: "dracula" }),
    );
  });

  it("Step 3 explains Tasks & Workflows, previews the Default workflow, and saves it to the library", () => {
    useOnboarding.getState().start(2);
    render(<OnboardingFlow onFinish={vi.fn()} />);

    expect(
      screen.getByText("How Tasks and Workflows fit together"),
    ).toBeTruthy();
    expect(
      screen.getByTestId("default-workflow-stage-detail").textContent,
    ).toContain("create a worktree $trees-and-branches");

    fireEvent.click(screen.getByRole("option", { name: /Specify/i }));
    expect(
      screen.getByTestId("default-workflow-stage-detail").textContent,
    ).toContain("$specify");

    fireEvent.click(screen.getByRole("button", { name: /Save to library/i }));
    expect(
      useWorkflows.getState().presets.some((p) => p.name === "Default"),
    ).toBe(true);
  });

  it("Step 4 offers the canonical workflows starter kit and starts a walkthrough chat in ~/.agents with $archimedes-skills-setup", async () => {
    const withProvider: AppSettings = {
      ...baseSettings,
      providers: [
        {
          id: "anthropic",
          name: "Anthropic",
          baseUrl: "https://api.anthropic.com",
          apiKey: "sk-test",
          api: "anthropic-messages",
          keyUrl: null,
        },
      ],
    };
    vi.mocked(getSettings).mockResolvedValue(withProvider);
    useSettings.setState({ settings: withProvider, loaded: true });
    useOnboarding.getState().start(3);

    render(<OnboardingFlow onFinish={vi.fn()} />);

    // Visible copy explicitly includes workflows and links the canonical repo.
    expect(
      screen.getByRole("heading", {
        name: /skills, agents & workflows/i,
      }),
    ).toBeTruthy();
    const kitLink = screen.getByRole("link", {
      name: /github\.com\/archimedes-codes\/workflows/i,
    });
    expect(kitLink.getAttribute("href")).toBe(
      "https://github.com/archimedes-codes/workflows.git",
    );
    expect(screen.queryByText(/archimedes-codes\/skills/)).toBeNull();

    fireEvent.click(
      screen.getByRole("button", {
        name: /Start skills, agents & workflows walkthrough/i,
      }),
    );

    await waitFor(() => {
      expect(ensureAgentsDir).toHaveBeenCalledTimes(1);
      expect(startSession).toHaveBeenCalledWith("/home/tester/.agents");
      expect(sendPrompt).toHaveBeenCalledWith(
        "sess-/home/tester/.agents",
        expect.stringContaining("$archimedes-skills-setup"),
      );
    });
    expect(screen.getByTestId("onboarding-skills-chat")).toBeTruthy();
  });

  it("Step 5 opens the chosen Space, runs $space-onboarding once, and skips it on repeat open", async () => {
    const onFinish = vi.fn();
    useOnboarding.getState().start(4);
    render(<OnboardingFlow onFinish={onFinish} />);

    const input = screen.getByLabelText("Space folder path");
    fireEvent.change(input, { target: { value: "/projects/alpha" } });
    await waitFor(() =>
      expect(spaceForPath).toHaveBeenCalledWith("/projects/alpha"),
    );

    fireEvent.click(
      screen.getByRole("button", { name: /Open Space & get started/i }),
    );

    await waitFor(() => {
      expect(startSession).toHaveBeenCalledWith("/projects/alpha");
      expect(sendPrompt).toHaveBeenCalledWith(
        "sess-/projects/alpha",
        expect.stringContaining("$space-onboarding"),
      );
      expect(onFinish).toHaveBeenCalledTimes(1);
    });
    expect(useOnboarding.getState().open).toBe(false);
    expect(useOnboarding.getState().completed).toBe(true);
    expect(useOnboarding.getState().hasIntroducedSpace("/projects/alpha")).toBe(
      true,
    );

    // Re-trigger onboarding and open the SAME space again — the one-time intro
    // skill must NOT fire a second time.
    vi.mocked(sendPrompt).mockClear();
    useOnboarding.getState().start(4);
    const { rerender } = render(<OnboardingFlow onFinish={onFinish} />);
    rerender(<OnboardingFlow onFinish={onFinish} />);

    const inputs = screen.getAllByLabelText("Space folder path");
    fireEvent.change(inputs[inputs.length - 1]!, {
      target: { value: "/projects/alpha" },
    });
    await waitFor(() =>
      expect(
        screen.getAllByText(/already ran in this folder/i).length,
      ).toBeGreaterThan(0),
    );
    const openBtns = screen.getAllByRole("button", {
      name: /Open Space & get started/i,
    });
    fireEvent.click(openBtns[openBtns.length - 1]!);

    await waitFor(() => expect(onFinish).toHaveBeenCalledTimes(2));
    expect(sendPrompt).not.toHaveBeenCalled();
  });

  it("GeneralSection renders the Run onboarding button and calls onRunOnboarding", () => {
    const onRunOnboarding = vi.fn();
    render(
      <GeneralSection
        settings={baseSettings}
        models={[]}
        tools={["read", "edit"]}
        onSave={vi.fn()}
        onToggleTool={vi.fn()}
        onRunOnboarding={onRunOnboarding}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Run onboarding" }));
    expect(onRunOnboarding).toHaveBeenCalledTimes(1);
  });
});
