import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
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
    listProviderStatuses: vi.fn().mockResolvedValue({}),
    listSessions: vi.fn().mockResolvedValue([]),
    listSkills: vi.fn().mockResolvedValue([]),
    listAgentDefinitionsForSpace: vi.fn().mockResolvedValue([]),
    listSpaceListing: vi
      .fn()
      .mockResolvedValue({ entries: [], truncated: false }),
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
    createStage: vi
      .fn()
      .mockImplementation(async (_sp: string, slug: string) => ({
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
    replaceWorkflowGraph: vi.fn().mockResolvedValue(undefined),
    getWorkflowGraph: vi.fn().mockResolvedValue({ actions: [], edges: [] }),
    setAutoGuards: vi.fn().mockResolvedValue(undefined),
  };
});

import {
  getBoard,
  ensureAgentsDir,
  getSettings,
  listModels,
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
  chat: {
    defaultModel: null,
    defaultThinkingLevel: null,
    allowFileEdits: false,
    allowShell: false,
    allowCodemode: false,
    allowSubagents: false,
    allowMcp: false,
    filePolicy: { reads: "sandboxed", writes: "sandboxed", shell: "ask" },
    memoryEnabled: true,
  },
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

function configureModel() {
  const withProvider: AppSettings = {
    ...baseSettings,
    defaultModel: "anthropic/claude-sonnet-4",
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
}

describe("OnboardingFlow", () => {
  it("waits for a saved provider before forcing discovery", async () => {
    let release!: () => void;
    vi.mocked(saveSettings).mockReturnValueOnce(
      new Promise<void>((resolve) => {
        release = resolve;
      }),
    );
    useOnboarding.getState().start(0);
    render(<OnboardingFlow onFinish={vi.fn()} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Add Anthropic" }),
    );
    expect(listModels).not.toHaveBeenCalledWith("anthropic");
    release();
    await waitFor(() => expect(listModels).toHaveBeenCalledWith("anthropic"));
  });

  it("picks a discovered model and offers only its supported reasoning levels", async () => {
    useOnboarding.getState().start(0);
    render(<OnboardingFlow onFinish={vi.fn()} />);
    fireEvent.click(
      await screen.findByRole("button", { name: "Add Anthropic" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    const picker = screen.getByRole("button", { name: "Default model" });
    await waitFor(() => expect(picker.hasAttribute("disabled")).toBe(false));
    fireEvent.click(picker);
    fireEvent.click(
      await screen.findByRole("button", { name: /claude-sonnet-4/i }),
    );
    expect(saveSettings).toHaveBeenCalledWith(
      expect.objectContaining({ defaultModel: "anthropic/claude-sonnet-4" }),
    );
    const effort = screen.getByRole("combobox", { name: "Reasoning effort" });
    expect(effort.getAttribute("data-slot")).toBe("select-trigger");
    fireEvent.click(effort);
    const options = await screen.findAllByRole("option");
    expect(options.map((o) => o.textContent)).toEqual([
      "Model default",
      "low",
      "medium",
      "high",
    ]);
    fireEvent.click(screen.getByRole("option", { name: "high" }));
    expect(saveSettings).toHaveBeenCalledWith(
      expect.objectContaining({ defaultThinkingLevel: "high" }),
    );
  });

  it("keeps an existing board and honors opting out of project exploration", async () => {
    configureModel();
    vi.mocked(spaceForPath).mockResolvedValueOnce({
      canonicalPath: "/existing",
      isSpace: true,
    });
    useOnboarding.getState().start(6);
    const finish = vi.fn();
    render(<OnboardingFlow onFinish={finish} />);
    fireEvent.change(screen.getByLabelText("Space folder path"), {
      target: { value: "/existing" },
    });
    expect(await screen.findByText(/Keeping the existing/)).toBeTruthy();
    fireEvent.click(
      await screen.findByRole("checkbox", { name: /space-onboarding/ }),
    );
    fireEvent.click(
      screen.getByRole("button", { name: /Open Space & get started/ }),
    );
    await waitFor(() => expect(finish).toHaveBeenCalled());
    expect(getBoard).not.toHaveBeenCalled();
    expect(sendPrompt).not.toHaveBeenCalled();
  });

  it("separates model choice and lets experienced users skip the tour", async () => {
    configureModel();
    useOnboarding.getState().start(0);
    render(<OnboardingFlow onFinish={vi.fn()} />);
    expect(screen.queryByTestId("model-defaults-card")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(
      await screen.findByText(new RegExp((200000).toLocaleString())),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Skip tour" }));
    expect(screen.getByLabelText("Space folder path")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(
      screen.getByRole("heading", { name: /Choose your model/ }),
    ).toBeTruthy();
  });

  it("previews workspace concepts without creating a session, then pauses", async () => {
    const finish = vi.fn();
    useOnboarding.getState().start(2);
    render(<OnboardingFlow onFinish={finish} />);
    expect(screen.queryByText("Scratchpad")).toBeNull();
    for (const [name, icon] of [
      ["Workflows", "workflow"],
      ["Tasks", "list-todo"],
      ["New Session", "plus"],
    ] as const) {
      const action = within(
        screen.getByRole("group", { name: "Workspace preview" }),
      ).getByRole("button", { name });
      expect(action.querySelector(`.lucide-${icon}`)).toBeTruthy();
      fireEvent.click(action);
      expect(action.getAttribute("aria-pressed")).toBe("true");
    }
    expect(screen.getByText(/Save Session/)).toBeTruthy();
    expect(startSession).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Finish later" }));
    await waitFor(() => expect(finish).toHaveBeenCalled());
    expect(useOnboarding.getState().completed).toBe(false);
  });

  it("does not launch the starter kit without a selectable model", () => {
    useOnboarding.getState().start(4);
    render(<OnboardingFlow onFinish={vi.fn()} />);
    expect(
      screen
        .getByRole("button", { name: /Start skills/ })
        .hasAttribute("disabled"),
    ).toBe(true);
  });

  it("retries a workflow failure without starting a second session or sending an intro without a model", async () => {
    vi.mocked(getBoard).mockRejectedValueOnce(new Error("Board unavailable"));
    const finish = vi.fn();
    useOnboarding.getState().start(6);
    render(<OnboardingFlow onFinish={finish} />);
    fireEvent.change(screen.getByLabelText("Space folder path"), {
      target: { value: "/projects/retry" },
    });
    const open = screen.getByRole("button", {
      name: /Open Space & get started/,
    });
    await waitFor(() => expect(open.hasAttribute("disabled")).toBe(false));
    fireEvent.click(open);
    expect(await screen.findByText(/Board unavailable/)).toBeTruthy();
    expect(finish).not.toHaveBeenCalled();
    fireEvent.click(open);
    await waitFor(() => expect(finish).toHaveBeenCalled());
    expect(startSession).toHaveBeenCalledTimes(1);
    expect(sendPrompt).not.toHaveBeenCalled();
  });

  it("keeps an unsuccessful introduction retryable", async () => {
    configureModel();
    vi.mocked(sendPrompt).mockResolvedValueOnce("cancelled");
    useOnboarding.getState().start(6);
    render(<OnboardingFlow onFinish={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("Space folder path"), {
      target: { value: "/projects/cancel" },
    });
    const open = screen.getByRole("button", {
      name: /Open Space & get started/,
    });
    await waitFor(() => expect(open.hasAttribute("disabled")).toBe(false));
    fireEvent.click(open);
    await waitFor(() => expect(sendPrompt).toHaveBeenCalled());
    expect(
      useOnboarding.getState().hasIntroducedSpace("/projects/cancel"),
    ).toBe(false);
  });

  it("Step 1 adds a provider and updates settings immediately", async () => {
    useOnboarding.getState().start(0);
    render(<OnboardingFlow onFinish={vi.fn()} />);

    expect(screen.getByText("Connect your AI provider")).toBeTruthy();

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

  it("Appearance picks theme mode and palette live", async () => {
    useOnboarding.getState().start(5);
    render(<OnboardingFlow onFinish={vi.fn()} />);

    expect(screen.getByText("Pick your theme")).toBeTruthy();

    fireEvent.click(screen.getByRole("radio", { name: /Light/i }));
    expect(saveSettings).toHaveBeenCalledWith(
      expect.objectContaining({ theme: "light" }),
    );

    fireEvent.click(screen.getByRole("radio", { name: "Alucard" }));
    expect(saveSettings).toHaveBeenCalledWith(
      expect.objectContaining({ palette: "dracula" }),
    );
  });

  it("Workflow explorer explains Tasks & Workflows, previews the Default workflow, and saves it to the library", () => {
    useOnboarding.getState().start(3);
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

  it("Starter kit offers the canonical workflows starter kit and starts a walkthrough chat in ~/.agents with $archimedes-skills-setup", async () => {
    configureModel();
    useOnboarding.getState().start(4);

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
      await screen.findByRole("button", {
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

  it("First Space opens the chosen Space, runs $space-onboarding once, and skips it on repeat open", async () => {
    configureModel();
    const onFinish = vi.fn();
    useOnboarding.getState().start(6);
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
    useOnboarding.getState().start(6);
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
